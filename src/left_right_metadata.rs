//! Host-only reusable bounded metadata publication. No unsafe or external crates.
// A token retains its issuing identity, not a live reader lease.
// All control and payload operations use sequential consistency.
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst},
};

#[derive(Clone)]
pub struct Snapshot {
    owner: Arc<()>,
    revision: u64,
    table: Table,
}
impl Snapshot {
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn table(&self) -> Table {
        self.table
    }
    pub fn lookup(&self, key: u64) -> Option<u64> {
        lookup(&self.table, key)
    }
}
pub const N: usize = 4;
pub type Table = [(u64, u64); N];
// Canonical sorted nonzero keys followed only by empty zero pairs.
pub fn valid(table: &Table) -> bool {
    let mut prev = 0;
    let mut ended = false;
    for &(k, v) in table {
        if k == 0 {
            if v != 0 {
                return false;
            }
            ended = true;
        } else if ended || k <= prev {
            return false;
        } else {
            prev = k;
        }
    }
    true
}
pub fn lookup(table: &Table, key: u64) -> Option<u64> {
    if key == 0 {
        return None;
    }
    table.iter().find(|&&(k, _)| k == key).map(|&(_, v)| v)
}
#[derive(Debug, PartialEq, Eq)]
pub enum Publish {
    Published,
    Foreign,
    Stale,
    Exhausted,
    RepairPending,
    Busy,
    Invalid,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Idle,
    Waiting,
    Repaired,
    Busy,
}
/// Pending means more scan work remains (including a zero budget).
#[derive(Debug, PartialEq, Eq)]
pub enum BudgetStep {
    Idle,
    Waiting,
    Pending,
    Repaired,
    Busy,
}
/// Distinguish retryable admission contention from permanent slot denial.
/// A failed CAS is Busy even if a later retry would observe exhaustion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadError {
    InvalidSlot,
    Busy,
    Exhausted,
}
struct Guard<'a>(&'a AtomicBool);
impl Drop for Guard<'_> {
    fn drop(&mut self) {
        self.0.store(false, SeqCst);
    }
}

/// Distinct trusted reader slots; callers must retain the store during access.
/// Copies own their payload and identity, not a reader lease. Repair may be
/// helped by another carrier. Progress depends on active readers retiring.
#[derive(Debug)]
pub struct Store<const S: usize> {
    owner: Arc<()>,
    tickets: [AtomicU64; S],
    cells: [[AtomicU64; 1 + 2 * N]; 2],
    active: AtomicUsize,
    gate: AtomicBool,
    pending: AtomicBool,
    watching: AtomicBool,
    old: AtomicUsize,
    cursor: AtomicUsize,
    observed: AtomicU64,
}
impl<const S: usize> Store<S> {
    pub fn new(revision: u64, table: Table) -> Option<Self> {
        if S == 0 || !valid(&table) {
            return None;
        }
        Some(Self {
            owner: Arc::new(()),
            tickets: std::array::from_fn(|_| AtomicU64::new(0)),
            cells: std::array::from_fn(|_| {
                std::array::from_fn(|i| {
                    AtomicU64::new(if i == 0 {
                        revision
                    } else if i % 2 == 1 {
                        table[(i - 1) / 2].0
                    } else {
                        table[(i - 1) / 2].1
                    })
                })
            }),
            active: AtomicUsize::new(0),
            gate: AtomicBool::new(false),
            pending: AtomicBool::new(false),
            watching: AtomicBool::new(false),
            old: AtomicUsize::new(0),
            cursor: AtomicUsize::new(0),
            observed: AtomicU64::new(0),
        })
    }
    fn enter(&self) -> Option<Guard<'_>> {
        self.gate
            .compare_exchange(false, true, SeqCst, SeqCst)
            .ok()?;
        Some(Guard(&self.gate))
    }
    pub fn read(&self, id: usize) -> Option<Snapshot> {
        self.try_read_detailed(id).ok()
    }
    /// Read a detached value. An odd ticket is owned by the physical reader;
    /// a caller must never clear it on cancellation or migration.
    pub fn try_read_detailed(&self, id: usize) -> Result<Snapshot, ReadError> {
        let slot = self.tickets.get(id).ok_or(ReadError::InvalidSlot)?;
        let t = slot.load(SeqCst);
        if t & 1 != 0 {
            return Err(ReadError::Busy);
        }
        if t >= u64::MAX - 1 {
            return Err(ReadError::Exhausted);
        }
        slot.compare_exchange(t, t + 1, SeqCst, SeqCst)
            .map_err(|_| ReadError::Busy)?;
        let a = self.active.load(SeqCst);
        let r = self.cells[a][0].load(SeqCst);
        let table = std::array::from_fn(|i| {
            (
                self.cells[a][1 + 2 * i].load(SeqCst),
                self.cells[a][2 + 2 * i].load(SeqCst),
            )
        });
        slot.store(t + 2, SeqCst);
        Ok(Snapshot {
            owner: self.owner.clone(),
            revision: r,
            table,
        })
    }
    pub fn publish(&self, token: &Snapshot, table: Table) -> Publish {
        if !Arc::ptr_eq(&self.owner, &token.owner) {
            return Publish::Foreign;
        }
        if !valid(&table) {
            return Publish::Invalid;
        }
        let Some(_g) = self.enter() else {
            return Publish::Busy;
        };
        let a = self.active.load(SeqCst);
        let r = self.cells[a][0].load(SeqCst);
        if token.revision != r {
            return Publish::Stale;
        }
        if r == u64::MAX {
            return Publish::Exhausted;
        }
        if self.pending.load(SeqCst) {
            return Publish::RepairPending;
        }
        self.old.store(a, SeqCst);
        self.cursor.store(0, SeqCst);
        self.watching.store(false, SeqCst);
        self.cells[1 - a][0].store(r + 1, SeqCst);
        for (i, (k, v)) in table.into_iter().enumerate() {
            self.cells[1 - a][1 + 2 * i].store(k, SeqCst);
            self.cells[1 - a][2 + 2 * i].store(v, SeqCst);
        }
        self.pending.store(true, SeqCst);
        self.active.store(1 - a, SeqCst);
        Publish::Published
    }
    pub fn step(&self) -> Step {
        match self.step_budgeted(usize::MAX) {
            BudgetStep::Idle => Step::Idle,
            BudgetStep::Waiting => Step::Waiting,
            BudgetStep::Repaired => Step::Repaired,
            BudgetStep::Busy => Step::Busy,
            BudgetStep::Pending => unreachable!("unlimited scan"),
        }
    }
    /// Scan at most max_slots slots, then perform at most one fixed-size
    /// replica copy if all slots are certified. A zero budget does no work.
    /// Pending/Waiting preserve the cursor for a subsequent trusted helper.
    /// This is an operation-count bound, not a wall-clock or RT guarantee.
    pub fn step_budgeted(&self, max_slots: usize) -> BudgetStep {
        let Some(_g) = self.enter() else {
            return BudgetStep::Busy;
        };
        if !self.pending.load(SeqCst) {
            return BudgetStep::Idle;
        }
        if max_slots == 0 {
            return BudgetStep::Pending;
        }
        let mut i = self.cursor.load(SeqCst);
        let mut scanned = 0;
        while i < self.tickets.len() && scanned < max_slots {
            scanned += 1;
            if !self.watching.load(SeqCst) {
                self.observed.store(self.tickets[i].load(SeqCst), SeqCst);
                self.watching.store(true, SeqCst);
            }
            let t = self.observed.load(SeqCst);
            if t & 1 != 0 && self.tickets[i].load(SeqCst) == t {
                return BudgetStep::Waiting;
            }
            i += 1;
            self.cursor.store(i, SeqCst);
            self.watching.store(false, SeqCst);
        }
        if i < self.tickets.len() {
            return BudgetStep::Pending;
        }
        let old = self.old.load(SeqCst);
        for j in 0..1 + 2 * N {
            self.cells[old][j].store(self.cells[1 - old][j].load(SeqCst), SeqCst);
        }
        self.pending.store(false, SeqCst);
        BudgetStep::Repaired
    }
}

#[cfg(test)]
mod budget_tests {
    use super::*;
    const OLD: Table = [(1, 41), (2, 42), (0, 0), (0, 0)];
    const NEW: Table = [(1, 42), (2, 43), (0, 0), (0, 0)];
    #[test]
    fn budget_and_wait_resume_exact_cursor() {
        let s = Store::<4>::new(0, OLD).unwrap();
        let token = s.read(3).unwrap();
        // Deterministic in-flight reader on old side, after announcement.
        s.tickets[1].store(1, SeqCst);
        let old = s.active.load(SeqCst);
        assert_eq!(s.publish(&token, NEW), Publish::Published);
        assert_eq!(s.step_budgeted(0), BudgetStep::Pending);
        assert_eq!(s.cursor.load(SeqCst), 0);
        assert!(!s.watching.load(SeqCst));
        assert_eq!(s.step_budgeted(1), BudgetStep::Pending);
        assert_eq!(s.cursor.load(SeqCst), 1);
        assert_eq!(s.step_budgeted(1), BudgetStep::Waiting);
        assert_eq!(s.cursor.load(SeqCst), 1);
        assert_eq!(s.cells[old][2].load(SeqCst), 41);
        assert_eq!(s.read(0).unwrap().table(), NEW);
        s.tickets[1].store(2, SeqCst);
        assert_eq!(s.step_budgeted(2), BudgetStep::Pending);
        assert_eq!(s.cursor.load(SeqCst), 3);
        assert_eq!(s.cells[old][2].load(SeqCst), 41);
        assert_eq!(s.step_budgeted(1), BudgetStep::Repaired);
        assert_eq!(s.cells[old][2].load(SeqCst), 42);
        assert_eq!(s.step_budgeted(0), BudgetStep::Idle);
    }
    #[test]
    fn reused_odd_ticket_is_not_old_reader() {
        let s = Store::<2>::new(0, OLD).unwrap();
        let token = s.read(1).unwrap();
        s.tickets[0].store(1, SeqCst);
        let old = s.active.load(SeqCst);
        assert_eq!(s.publish(&token, NEW), Publish::Published);
        assert_eq!(s.step_budgeted(1), BudgetStep::Waiting);
        // Old reader retires, another reader announces and selects new side.
        s.tickets[0].store(2, SeqCst);
        s.tickets[0].store(3, SeqCst);
        assert_ne!(s.active.load(SeqCst), old);
        assert_eq!(s.step_budgeted(1), BudgetStep::Pending);
        assert_eq!(s.cursor.load(SeqCst), 1);
        assert_eq!(s.step_budgeted(1), BudgetStep::Repaired);
        assert_eq!(s.cells[old][2].load(SeqCst), 42);
        s.tickets[0].store(4, SeqCst);
    }
    #[test]
    fn exhaustion_busy_and_legacy_wrapper() {
        let s = Store::<2>::new(0, OLD).unwrap();
        s.tickets[0].store(u64::MAX - 3, SeqCst);
        assert_eq!(s.read(0).unwrap().table(), OLD);
        assert_eq!(s.tickets[0].load(SeqCst), u64::MAX - 1);
        assert!(s.read(0).is_none());
        let token = s.read(1).unwrap();
        assert_eq!(s.publish(&token, NEW), Publish::Published);
        let g = s.enter().unwrap();
        assert_eq!(s.step_budgeted(1), BudgetStep::Busy);
        assert_eq!(s.cursor.load(SeqCst), 0);
        drop(g);
        assert_eq!(s.step(), Step::Repaired);
        assert_eq!(s.step(), Step::Idle);
    }
}

#[cfg(test)]
mod admission_tests {
    use super::*;
    use std::thread;
    fn value(n: u64) -> Table {
        [(1, n), (2, !n), (0, 0), (0, 0)]
    }
    #[test]
    fn detailed_denial_does_not_change_ticket() {
        let s = Store::<2>::new(0, value(0)).unwrap();
        assert!(matches!(
            s.try_read_detailed(2),
            Err(ReadError::InvalidSlot)
        ));
        s.tickets[0].store(1, SeqCst);
        assert!(matches!(s.try_read_detailed(0), Err(ReadError::Busy)));
        assert_eq!(s.tickets[0].load(SeqCst), 1);
        s.tickets[0].store(u64::MAX - 3, SeqCst);
        let saved = s.try_read_detailed(0).unwrap();
        assert!(matches!(s.try_read_detailed(0), Err(ReadError::Exhausted)));
        assert_eq!(s.tickets[0].load(SeqCst), u64::MAX - 1);
        assert!(s.read(0).is_none());
        assert_eq!(s.publish(&saved, value(1)), Publish::Published);
        assert_eq!(s.step(), Step::Repaired);
        assert_eq!(saved.table(), value(0));
        assert_eq!(s.read(1).unwrap().table(), value(1));
    }
    #[test]
    fn concurrent_same_slot_readers_and_budgeted_helper() {
        let s = Store::<3>::new(0, value(0)).unwrap();
        let done = AtomicBool::new(false);
        let ready = AtomicUsize::new(0);
        const COUNT: u64 = 10000;
        thread::scope(|scope| {
            for id in [0, 0, 1] {
                let (s, done, ready) = (&s, &done, &ready);
                scope.spawn(move || {
                    ready.fetch_add(1, SeqCst);
                    let mut last = 0;
                    while !done.load(SeqCst) {
                        match s.try_read_detailed(id) {
                            Ok(v) => {
                                assert!(v.revision() >= last);
                                last = v.revision();
                                assert_eq!(v.table(), value(last));
                            }
                            Err(ReadError::Busy) => thread::yield_now(),
                            Err(e) => panic!("unexpected read denial: {:?}", e),
                        }
                    }
                });
            }
            let (sr, dr, rr) = (&s, &done, &ready);
            scope.spawn(move || {
                rr.fetch_add(1, SeqCst);
                while !dr.load(SeqCst) {
                    sr.step_budgeted(1);
                    thread::yield_now();
                }
            });
            while ready.load(SeqCst) != 4 {
                thread::yield_now();
            }
            for n in 1..=COUNT {
                let token = s.try_read_detailed(2).unwrap();
                assert_eq!(token.revision(), n - 1);
                loop {
                    match s.publish(&token, value(n)) {
                        Publish::Published => break,
                        Publish::Busy | Publish::RepairPending => {
                            s.step_budgeted(1);
                            thread::yield_now();
                        }
                        e => panic!("unexpected publish denial: {:?}", e),
                    }
                }
            }
            done.store(true, SeqCst);
        });
        assert!(matches!(s.step(), Step::Idle | Step::Repaired));
        let end = s.try_read_detailed(2).unwrap();
        assert_eq!(end.revision(), COUNT);
        assert_eq!(end.table(), value(COUNT));
        println!("READ_ADMISSION_HELPER_PASS publications=10000");
    }
}

#[cfg(test)]
mod multiwriter_tests {
    use super::*;
    use std::sync::Barrier;
    use std::thread;

    fn value(counts: [u64; 3], generation: u64) -> Table {
        [
            (1, counts[0]),
            (2, counts[1]),
            (3, counts[2]),
            (4, !generation),
        ]
    }
    fn verify(snapshot: &Snapshot) {
        let t = snapshot.table();
        assert_eq!(t[0].1 + t[1].1 + t[2].1, snapshot.revision());
        assert_eq!(t[3].1, !snapshot.revision());
        assert!(valid(&t));
    }
    #[test]
    fn competing_writers_with_reader_and_helper() {
        const ROUNDS: u64 = 5000;
        let store = Store::<4>::new(0, value([0; 3], 0)).unwrap();
        let first = Barrier::new(3);
        let start = Barrier::new(5);
        let done = AtomicUsize::new(0);
        let stale = AtomicUsize::new(0);
        let reads = AtomicUsize::new(0);
        thread::scope(|scope| {
            for id in 0..3 {
                let (s, first, start, done, stale) = (&store, &first, &start, &done, &stale);
                scope.spawn(move || {
                    start.wait();
                    let mut token = s.read(id).unwrap();
                    assert_eq!(token.revision(), 0);
                    first.wait();
                    for _ in 0..ROUNDS {
                        loop {
                            verify(&token);
                            let mut table = token.table();
                            table[id].1 += 1;
                            table[3].1 = !(token.revision() + 1);
                            match s.publish(&token, table) {
                                Publish::Published => break,
                                Publish::Stale => {
                                    stale.fetch_add(1, SeqCst);
                                    token = s.read(id).unwrap();
                                }
                                Publish::Busy | Publish::RepairPending => {
                                    s.step_budgeted(1);
                                    thread::yield_now();
                                }
                                e => panic!("unexpected publication outcome: {:?}", e),
                            }
                        }
                        token = s.read(id).unwrap();
                    }
                    done.fetch_add(1, SeqCst);
                });
            }
            scope.spawn(|| {
                start.wait();
                let mut last = 0;
                loop {
                    let token = store.read(3).unwrap();
                    verify(&token);
                    assert!(token.revision() >= last);
                    last = token.revision();
                    reads.fetch_add(1, SeqCst);
                    if done.load(SeqCst) == 3 {
                        break;
                    }
                }
            });
            scope.spawn(|| {
                start.wait();
                while done.load(SeqCst) != 3 {
                    store.step_budgeted(1);
                    thread::yield_now();
                }
            });
        });
        let end = store.read(0).unwrap();
        assert_eq!(end.revision(), 3 * ROUNDS);
        assert_eq!(end.table(), value([ROUNDS; 3], 3 * ROUNDS));
        assert!(stale.load(SeqCst) >= 2);
        assert!(reads.load(SeqCst) > 0);
        assert!(matches!(store.step(), Step::Idle | Step::Repaired));
        println!("RUST_MULTIWRITER_PASS publications={}", 3 * ROUNDS);
    }

    #[test]
    fn two_writers_at_terminal_revision() {
        let s = Store::<2>::new(u64::MAX - 1, value([0; 3], 0)).unwrap();
        let token = s.read(0).unwrap();
        let start = Barrier::new(2);
        let wins = AtomicUsize::new(0);
        let losses = AtomicUsize::new(0);
        thread::scope(|scope| {
            for id in 0..2 {
                let (s, token, start, wins, losses) = (&s, &token, &start, &wins, &losses);
                scope.spawn(move || {
                    let mut table = token.table();
                    table[id].1 = 1;
                    start.wait();
                    loop {
                        match s.publish(token, table) {
                            Publish::Published => {
                                wins.fetch_add(1, SeqCst);
                                break;
                            }
                            Publish::Stale => {
                                losses.fetch_add(1, SeqCst);
                                break;
                            }
                            Publish::Busy => thread::yield_now(),
                            e => panic!("unexpected terminal outcome: {:?}", e),
                        }
                    }
                });
            }
        });
        assert_eq!(wins.load(SeqCst), 1);
        assert_eq!(losses.load(SeqCst), 1);
        let last = s.read(1).unwrap();
        assert_eq!(last.revision(), u64::MAX);
        assert_eq!(last.table()[0].1 + last.table()[1].1, 1);
        assert_eq!(s.publish(&last, token.table()), Publish::Exhausted);
        assert_eq!(s.step(), Step::Repaired);
        assert_eq!(s.publish(&last, token.table()), Publish::Exhausted);
        assert_eq!(s.read(0).unwrap().table(), last.table());
    }
}
