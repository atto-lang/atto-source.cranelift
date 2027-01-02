//! Host locality selection policy. No execution authority or CPU placement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Preference {
    None,
    Missing,
    Ready(usize),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LocalityStats {
    pub fifo: u64,
    pub preference_hits: u64,
    pub preference_misses: u64,
    pub forced_fifo: u64,
    /// Budget exhausted; preference lookup deliberately not performed.
    pub budget_fifo_unclassified: u64,
}

#[derive(Default)]
pub struct LocalityBudget {
    bypasses: u8,
    stats: LocalityStats,
}

pub const LOCALITY_BYPASS_LIMIT: u8 = 3;

impl LocalityBudget {
    pub fn stats(&self) -> LocalityStats {
        self.stats
    }

    /// Avoid a potentially linear lookup when FIFO is mandatory. Do not
    /// infer whether the preference would have matched. The closure is
    /// evaluated only with a nonempty queue and a remaining bypass budget.
    pub fn select_lazy(
        &mut self,
        len: usize,
        has_preference: bool,
        lookup: impl FnOnce() -> Preference,
    ) -> Option<usize> {
        if len == 0 || !has_preference {
            return self.select(len, Preference::None);
        }
        if self.bypasses >= LOCALITY_BYPASS_LIMIT {
            self.stats.budget_fifo_unclassified =
                self.stats.budget_fifo_unclassified.saturating_add(1);
            self.bypasses = 0;
            return Some(0);
        }
        self.select(len, lookup())
    }

    /// Input is a position in an exclusively owned ready queue, not a lease.
    /// Invalid indices fall back to FIFO. Counters saturate, never wrap.
    pub fn select(&mut self, len: usize, preference: Preference) -> Option<usize> {
        if len == 0 {
            self.bypasses = 0;
            return None;
        }
        let (pos, count) = match preference {
            Preference::None => (0, &mut self.stats.fifo),
            Preference::Ready(i) if i < len => {
                if i != 0 && self.bypasses >= LOCALITY_BYPASS_LIMIT {
                    (0, &mut self.stats.forced_fifo)
                } else {
                    (i, &mut self.stats.preference_hits)
                }
            }
            Preference::Missing | Preference::Ready(_) => (0, &mut self.stats.preference_misses),
        };
        *count = count.saturating_add(1);
        self.bypasses = if pos == 0 { 0 } else { self.bypasses + 1 };
        Some(pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_preference_and_classification() {
        let mut b = LocalityBudget::default();
        for _ in 0..LOCALITY_BYPASS_LIMIT {
            assert_eq!(b.select(2, Preference::Ready(1)), Some(1));
        }
        assert_eq!(b.select(2, Preference::Ready(1)), Some(0));
        assert_eq!(b.select(2, Preference::Ready(0)), Some(0));
        assert_eq!(b.select(2, Preference::Missing), Some(0));
        assert_eq!(b.select(2, Preference::Ready(2)), Some(0));
        assert_eq!(b.select(2, Preference::None), Some(0));
        assert_eq!(b.select(0, Preference::Ready(1)), None);
        assert_eq!(
            b.stats(),
            LocalityStats {
                fifo: 1,
                preference_hits: 4,
                preference_misses: 2,
                forced_fifo: 1,
                budget_fifo_unclassified: 0
            }
        );
    }

    #[test]
    fn lazy_path_does_not_evaluate_lookup_when_fifo_is_mandatory() {
        let mut b = LocalityBudget::default();
        for _ in 0..LOCALITY_BYPASS_LIMIT {
            assert_eq!(b.select_lazy(2, true, || Preference::Ready(1)), Some(1));
        }
        assert_eq!(
            b.select_lazy(2, true, || panic!("lookup must be skipped")),
            Some(0)
        );
        assert_eq!(b.select_lazy(0, true, || panic!("empty queue")), None);
        assert_eq!(b.select_lazy(2, false, || panic!("no preference")), Some(0));
        assert_eq!(b.stats().budget_fifo_unclassified, 1);
        assert_eq!(b.stats().forced_fifo, 0);
        assert_eq!(b.stats().preference_hits, 3);
        assert_eq!(b.stats().fifo, 1);
        b.bypasses = LOCALITY_BYPASS_LIMIT;
        b.stats.budget_fifo_unclassified = u64::MAX;
        assert_eq!(
            b.select_lazy(2, true, || panic!("lookup must be skipped")),
            Some(0)
        );
        assert_eq!(b.stats().budget_fifo_unclassified, u64::MAX);
    }

    #[test]
    fn saturation_and_empty_reset() {
        let mut b = LocalityBudget {
            bypasses: LOCALITY_BYPASS_LIMIT,
            stats: LocalityStats {
                preference_hits: u64::MAX,
                ..Default::default()
            },
        };
        assert_eq!(b.select(0, Preference::None), None);
        assert_eq!(b.select(2, Preference::Ready(1)), Some(1));
        assert_eq!(b.stats().preference_hits, u64::MAX);
    }
}
