//! Host storage for the shared Atto counter. The caller owns the lifetime
//! and worker slots. Guest handle admission and import lowering are separate.
use std::sync::OnceLock;
use std::sync::atomic::{
    AtomicU32, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};

#[repr(align(128))]
struct Cell(AtomicU64);

pub struct Counter<T> {
    // Active width in low 16 bits, retained extent in high 16 bits.
    layout: AtomicU32,
    capacity: usize,
    // Segment k contains indices [2^k, 2^(k+1)), clipped at capacity.
    segments: [OnceLock<Vec<Cell>>; 12],
    first: Cell,
    kind: std::marker::PhantomData<T>,
}

impl<T> Counter<T> {
    /// Start with one inline cell. No heap storage until the first growth.
    pub fn new(capacity: usize) -> Option<Self> {
        if !(1..=4096).contains(&capacity) {
            return None;
        }
        Some(Self {
            layout: AtomicU32::new((1 << 16) | 1),
            capacity,
            segments: std::array::from_fn(|_| OnceLock::new()),
            first: Cell(AtomicU64::new(0)),
            kind: std::marker::PhantomData,
        })
    }

    #[must_use]
    pub fn set_parallelism(&self, width: i64) -> bool {
        if !(1..=self.capacity as i64).contains(&width) {
            return false;
        }
        // Publish the layout only after every reachable segment is ready.
        // A concurrent grower may install the same segment first. A failed
        // allocation leaves completed, unpublished segments for a retry.
        let mut start = self.retained_shards().next_power_of_two();
        while start < width as usize {
            let slot = &self.segments[start.ilog2() as usize];
            if slot.get().is_none() {
                let len = start.min(self.capacity - start);
                let mut cells = Vec::new();
                if cells.try_reserve_exact(len).is_err() {
                    return false;
                }
                cells.resize_with(len, || Cell(AtomicU64::new(0)));
                let _ = slot.set(cells);
            }
            start *= 2;
        }
        let width = width as u32;
        // Resizing only changes routing. No cell is replaced or deallocated.
        self.layout
            .try_update(Release, Relaxed, |old| {
                Some(((old >> 16).max(width) << 16) | width)
            })
            .is_ok()
    }

    pub fn retained_shards(&self) -> usize {
        (self.layout.load(Acquire) >> 16) as usize
    }

    fn cell(&self, index: usize) -> &AtomicU64 {
        if index == 0 {
            return &self.first.0;
        }
        let k = index.ilog2() as usize;
        let cells = self.segments[k].get().expect("published segment");
        &cells[index - (1 << k)].0
    }

    fn local(&self, worker: usize) -> &AtomicU64 {
        let active = (self.layout.load(Acquire) & 0xffff) as usize;
        self.cell(worker % active)
    }

    fn sample(&self, index: usize) -> Option<u64> {
        (index < self.retained_shards()).then(|| self.cell(index).load(Relaxed))
    }
}

impl Counter<i64> {
    // Signed and unsigned inputs share the same modulo-2^64 representation.
    pub fn add(&self, worker: usize, delta: i64) {
        self.local(worker).fetch_add(delta as u64, Relaxed);
    }

    pub fn load_shard(&self, index: usize) -> Option<i64> {
        self.sample(index).map(|word| word as i64)
    }
}

impl Counter<f64> {
    pub fn add(&self, worker: usize, delta: f64) {
        let cell = self.local(worker);
        let mut old = cell.load(Relaxed);
        loop {
            let new = (f64::from_bits(old) + delta).to_bits();
            match cell.compare_exchange_weak(old, new, Relaxed, Relaxed) {
                Ok(_) => return,
                Err(actual) => old = actual,
            }
        }
    }

    pub fn load_shard(&self, index: usize) -> Option<f64> {
        self.sample(index).map(f64::from_bits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_grow_once_and_clip_to_capacity() {
        for limit in [1, 5, 4096] {
            let c = Counter::<i64>::new(limit).unwrap();
            let allocated = || {
                c.segments
                    .iter()
                    .filter_map(OnceLock::get)
                    .map(Vec::len)
                    .sum::<usize>()
            };
            assert_eq!(allocated(), 0);
            for i in 0..limit {
                assert!(c.set_parallelism((i + 1) as i64));
                assert_eq!(c.load_shard(i + 1), None);
                assert_eq!(allocated() + 1, (i + 1).next_power_of_two().min(limit));
                c.add(i, i as i64 + 1);
            }
            assert!(c.set_parallelism(1));
            assert_eq!(allocated() + 1, limit);
            for i in 0..limit {
                assert_eq!(c.load_shard(i), Some(i as i64 + 1));
            }
            assert!(c.set_parallelism(limit as i64));
            assert_eq!(allocated() + 1, limit);
        }
    }

    #[test]
    fn rejected_widths_and_retired_cells() {
        assert!(Counter::<i64>::new(0).is_none());
        assert!(Counter::<i64>::new(4097).is_none());
        let c = Counter::<i64>::new(4).unwrap();
        assert_eq!(c.load_shard(1), None);
        assert!(c.set_parallelism(4));
        c.add(3, i64::MAX);
        c.add(3, 1);
        assert!(c.set_parallelism(1));
        for width in [-1, 0, 5, 1 << 32] {
            assert!(!c.set_parallelism(width));
        }
        c.add(3, -1);
        assert_eq!(c.load_shard(0), Some(-1));
        assert_eq!(c.load_shard(3), Some(i64::MIN));
        assert_eq!(c.load_shard(4), None);
    }

    #[test]
    fn concurrent_writers_readers_and_resizers() {
        let c = Counter::<i64>::new(8).unwrap();
        let f = Counter::<f64>::new(8).unwrap();
        let start = std::sync::Barrier::new(10);
        let sum = || {
            (0..c.retained_shards())
                .map(|i| c.load_shard(i).unwrap())
                .sum::<i64>()
        };
        std::thread::scope(|scope| {
            for slot in 0..8 {
                let (c, f, start) = (&c, &f, &start);
                scope.spawn(move || {
                    start.wait();
                    for _ in 0..10000 {
                        c.add(slot, 1);
                        f.add(slot, 0.25);
                    }
                });
            }
            for width in [4, 8] {
                let (c, f, start) = (&c, &f, &start);
                scope.spawn(move || {
                    start.wait();
                    for _ in 0..2000 {
                        assert!(c.set_parallelism(width) && f.set_parallelism(width));
                        assert!((0..=80000).contains(&sum()));
                        assert!(c.set_parallelism(1) && f.set_parallelism(1));
                    }
                });
            }
        });
        assert_eq!(c.retained_shards(), 8);
        assert_eq!(sum(), 80000);
        assert_eq!(
            (0..8).map(|i| f.load_shard(i).unwrap()).sum::<f64>(),
            20000.0
        );
    }
}
