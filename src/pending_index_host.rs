//! Trusted host pending index. Caller serializes membership and publication.
//! No allocation, synchronization, guest admission, or execution authority.

/// Up to 64 words of 64 actor slots; summary bit i is set iff word i is nonzero.
pub struct PendingIndex<const W: usize> {
    words: [u64; W],
    summary: u64,
    cursor: usize,
}

impl<const W: usize> Default for PendingIndex<W> {
    fn default() -> Self {
        assert!((1..=64).contains(&W));
        Self {
            words: [0; W],
            summary: 0,
            cursor: 0,
        }
    }
}

impl<const W: usize> PendingIndex<W> {
    pub fn insert(&mut self, id: usize) -> bool {
        if id >= W * 64 {
            return false;
        }
        let w = id / 64;
        let bit = 1u64 << (id % 64);
        if self.words[w] & bit != 0 {
            return false;
        }
        self.words[w] |= bit;
        self.summary |= 1u64 << w;
        true
    }

    pub fn remove(&mut self, id: usize) -> bool {
        if id >= W * 64 {
            return false;
        }
        let w = id / 64;
        let bit = 1u64 << (id % 64);
        if self.words[w] & bit == 0 {
            return false;
        }
        self.words[w] &= !bit;
        if self.words[w] == 0 {
            self.summary &= !(1u64 << w);
        }
        true
    }

    /// Read-only circular selection. A failed admission leaves the index unchanged.
    pub fn candidate(&self) -> Option<usize> {
        if self.summary == 0 {
            return None;
        }
        let w = self.cursor / 64;
        let upper = self.words[w] & (u64::MAX << (self.cursor % 64));
        if upper != 0 {
            return Some(w * 64 + upper.trailing_zeros() as usize);
        }
        let later = if w == 63 {
            0
        } else {
            self.summary & (u64::MAX << (w + 1))
        };
        let next = if later != 0 { later } else { self.summary };
        let j = next.trailing_zeros() as usize;
        Some(j * 64 + self.words[j].trailing_zeros() as usize)
    }

    /// Commit only after the caller successfully publishes the selected actor.
    /// Revalidate membership AND the current circular selection.
    pub fn commit(&mut self, id: usize) -> bool {
        if self.candidate() != Some(id) {
            return false;
        }
        assert!(self.remove(id));
        self.cursor = (id + 1) % (W * 64);
        true
    }

    /// Exact membership comparison, including unused high actor slots.
    pub fn membership_matches(&self, expected: &[u64; W]) -> bool {
        self.words == *expected && self.invariant()
    }

    pub fn invariant(&self) -> bool {
        let mut summary = 0u64;
        for (i, &word) in self.words.iter().enumerate() {
            if word != 0 {
                summary |= 1u64 << i;
            }
        }
        self.summary == summary && self.cursor < W * 64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_membership_checks_nonselected_bits() {
        let mut p = PendingIndex::<2>::default();
        assert!(p.insert(0) && p.insert(64));
        assert!(p.membership_matches(&[1, 1]));
        assert!(!p.membership_matches(&[1, 0]));
        assert!(!p.membership_matches(&[1, 3]));
    }

    #[test]
    fn word_boundaries_and_wrap() {
        let mut p = PendingIndex::<64>::default();
        for id in [0, 63, 64, 127, 4032, 4095] {
            assert!(p.insert(id));
            assert!(!p.insert(id));
        }
        assert!(!p.insert(4096));
        for id in [0, 63, 64, 127, 4032, 4095] {
            assert_eq!(p.candidate(), Some(id));
            assert_eq!(p.candidate(), Some(id));
            assert!(p.commit(id) && p.invariant());
        }
        assert_eq!(p.candidate(), None);
        assert!(p.insert(4095) && p.commit(4095));
        assert!(p.insert(0));
        assert_eq!(p.candidate(), Some(0));
        assert!(!p.commit(4095) && p.invariant());
    }

    #[test]
    fn removal_and_failed_commit() {
        let mut p = PendingIndex::<2>::default();
        assert!(p.insert(127) && p.commit(127));
        assert!(p.insert(64) && p.insert(63) && p.insert(1));
        assert!(!p.commit(64));
        assert_eq!(p.candidate(), Some(1));
        assert!(p.remove(1) && !p.remove(1));
        assert!(p.commit(63) && p.commit(64));
        assert!(p.invariant() && p.candidate().is_none());
    }

    #[test]
    fn sparse_membership_service_strictly_decreases_target_rank() {
        const N: usize = 64;
        let ids = [60usize, 61, 62, 63, 0, 1, 2, 3];
        let (mut cases, mut selections, mut decreases) = (0, 0, 0);
        for cursor in 0..N {
            for (t, &target) in ids.iter().enumerate() {
                for mask in 0..(1usize << ids.len()) {
                    if mask & (1 << t) == 0 {
                        continue;
                    }
                    let mut p = PendingIndex::<1>::default();
                    let previous = (cursor + N - 1) % N;
                    assert!(p.insert(previous) && p.commit(previous));
                    for (i, &id) in ids.iter().enumerate() {
                        if mask & (1 << i) != 0 {
                            assert!(p.insert(id));
                        }
                    }
                    let before = (target + N - cursor) % N + 1;
                    let selected = p.candidate().unwrap();
                    assert!(!p.commit((selected + 1) % N));
                    assert_eq!(p.candidate(), Some(selected));
                    assert!(p.commit(selected) && p.invariant());
                    if selected == target {
                        selections += 1;
                    } else {
                        let after = (target + N - ((selected + 1) % N)) % N + 1;
                        assert!(after < before);
                        decreases += 1;
                        assert!(p.insert(selected) && p.invariant());
                    }
                    cases += 1;
                }
            }
        }
        assert_eq!((cases, selections, decreases), (65_536, 16_320, 49_216));
    }

    #[test]
    fn continuously_pending_target_has_tight_service_bound_under_reinsertion() {
        const N: usize = 128;
        for cursor in 0..N {
            for target in 0..N {
                let mut p = PendingIndex::<2>::default();
                // Establish the requested cursor using the real commit API.
                let previous = (cursor + N - 1) % N;
                assert!(p.insert(previous) && p.commit(previous));
                for id in 0..N {
                    assert!(p.insert(id));
                }
                let bound = (target + N - cursor) % N + 1;
                for service in 1..=bound {
                    let selected = p.candidate().unwrap();
                    // A failed publication cannot advance the cursor.
                    assert_eq!(p.candidate(), Some(selected));
                    assert!(!p.commit((selected + 1) % N));
                    assert_eq!(p.candidate(), Some(selected));
                    assert!(p.commit(selected) && p.invariant());
                    assert_eq!(selected == target, service == bound);
                    // Every competitor can immediately become pending again.
                    if selected != target {
                        assert!(p.insert(selected));
                    }
                }
            }
        }
    }

    #[test]
    fn continuously_pending_target_survives_adversarial_membership_churn() {
        const N: usize = 128;
        for target in 0..N {
            let mut p = PendingIndex::<2>::default();
            assert!(p.insert(target));
            let mut seed = 0x3141_5926u32 ^ target as u32;
            let mut selected_target = false;
            for _ in 0..N {
                for _ in 0..N {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    let id = seed as usize % N;
                    if id != target {
                        if seed & 128 == 0 {
                            p.insert(id);
                        } else {
                            p.remove(id);
                        }
                    }
                }
                let selected = p.candidate().unwrap();
                assert!(p.commit(selected) && p.invariant());
                if selected == target {
                    selected_target = true;
                    break;
                }
            }
            assert!(
                selected_target,
                "continuously pending target starved: {target}"
            );
        }
    }

    #[test]
    fn circular_selection_matches_scan() {
        let mut p = PendingIndex::<64>::default();
        let mut oracle = [false; 4096];
        let mut cursor = 0;
        let mut seed = 0x1234_5678u32;
        for _ in 0..20_000 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let id = (seed as usize) % oracle.len();
            match (seed >> 16) % 3 {
                0 => {
                    assert_eq!(p.insert(id), !oracle[id]);
                    oracle[id] = true;
                }
                1 => {
                    assert_eq!(p.remove(id), oracle[id]);
                    oracle[id] = false;
                }
                _ => {
                    let expected = (0..oracle.len())
                        .map(|offset| (cursor + offset) % oracle.len())
                        .find(|&j| oracle[j]);
                    assert_eq!(p.candidate(), expected);
                    if let Some(j) = expected {
                        assert!(p.commit(j));
                        oracle[j] = false;
                        cursor = (j + 1) % oracle.len();
                    }
                }
            }
            assert!(p.invariant());
        }
    }
}
