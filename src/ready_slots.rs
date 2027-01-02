//! Fixed-capacity index-linked ready queue; serialized owner lane only.
#![forbid(unsafe_code)]
pub const CAPACITY: usize = 64;

#[derive(Clone, Copy, Default)]
struct Link {
    prev: Option<usize>,
    next: Option<usize>,
}

pub struct ReadySlots {
    links: [Link; CAPACITY],
    occupied: u64,
    head: Option<usize>,
    tail: Option<usize>,
    len: usize,
    limit: usize,
}

impl ReadySlots {
    pub fn new(limit: usize) -> Self {
        assert!(limit <= CAPACITY);
        Self {
            links: [Link::default(); CAPACITY],
            occupied: 0,
            head: None,
            tail: None,
            len: 0,
            limit,
        }
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn head(&self) -> Option<usize> {
        self.head
    }
    pub fn contains(&self, idx: usize) -> bool {
        idx < self.limit && (self.occupied & (1u64 << idx)) != 0
    }
    pub fn push_back(&mut self, idx: usize) -> bool {
        if idx >= self.limit || self.contains(idx) {
            return false;
        }
        self.links[idx] = Link {
            prev: self.tail,
            next: None,
        };
        if let Some(tail) = self.tail {
            self.links[tail].next = Some(idx);
        } else {
            self.head = Some(idx);
        }
        self.tail = Some(idx);
        self.occupied |= 1u64 << idx;
        self.len += 1;
        true
    }
    pub fn remove(&mut self, idx: usize) -> bool {
        if !self.contains(idx) {
            return false;
        }
        let Link { prev, next } = self.links[idx];
        if let Some(p) = prev {
            self.links[p].next = next;
        } else {
            self.head = next;
        }
        if let Some(n) = next {
            self.links[n].prev = prev;
        } else {
            self.tail = prev;
        }
        self.links[idx] = Link::default();
        self.occupied &= !(1u64 << idx);
        self.len -= 1;
        true
    }
    /// Exact owner matches must be unique. Slot order is not FIFO order.
    pub fn find(&self, mut matches: impl FnMut(usize) -> bool) -> Option<usize> {
        let mut mask = self.occupied;
        while mask != 0 {
            let idx = mask.trailing_zeros() as usize;
            if matches(idx) {
                return Some(idx);
            }
            mask &= mask - 1;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn middle_removal_reuse_and_bounds() {
        let mut q = ReadySlots::new(64);
        assert!(!q.push_back(64));
        for i in [63, 1, 0] {
            assert!(q.push_back(i));
        }
        assert!(!q.push_back(63));
        assert_eq!(q.head(), Some(63));
        assert!(q.remove(1));
        assert!(!q.remove(1));
        assert!(q.push_back(1));
        for i in [63, 0, 1] {
            assert_eq!(q.head(), Some(i));
            assert!(q.remove(i));
        }
        assert!(q.is_empty());
        assert_eq!(q.find(|_| true), None);
        assert!(!ReadySlots::new(0).push_back(0));
    }
    #[test]
    fn exhaustive_short_traces_against_vecdeque() {
        fn visit(q: &mut ReadySlots, expected: &std::collections::VecDeque<usize>, depth: u8) {
            assert_eq!(q.len(), expected.len());
            assert_eq!(q.head(), expected.front().copied());
            for i in 0..5 {
                assert_eq!(q.contains(i), expected.contains(&i));
                assert_eq!(q.find(|x| x == i), expected.contains(&i).then_some(i));
            }
            if depth == 0 {
                return;
            }
            for i in 0..5 {
                for insert in [false, true] {
                    let mut next = expected.clone();
                    let mut copy = ReadySlots {
                        links: q.links,
                        occupied: q.occupied,
                        head: q.head,
                        tail: q.tail,
                        len: q.len,
                        limit: q.limit,
                    };
                    let want = if insert {
                        if next.contains(&i) {
                            false
                        } else {
                            next.push_back(i);
                            true
                        }
                    } else if let Some(p) = next.iter().position(|&x| x == i) {
                        next.remove(p);
                        true
                    } else {
                        false
                    };
                    let got = if insert {
                        copy.push_back(i)
                    } else {
                        copy.remove(i)
                    };
                    assert_eq!(got, want);
                    visit(&mut copy, &next, depth - 1);
                }
            }
        }
        visit(
            &mut ReadySlots::new(5),
            &std::collections::VecDeque::new(),
            5,
        );
    }
}
