//! Host-only logical task cooperation gate; no guest checkpoint lowering.
//! Separate hard tenant fuel and isolation remain mandatory. Only a trusted
//! compiler may authorize a bounded committed backedge; polling is not yielding.
#[derive(Debug)]
pub struct AmortizedCooperation {
    completed_batches: u64,
    remaining: u16,
    // Remaining phase at the most recent dispatch or poll boundary.
    dispatch_segment_start: u16,
}

impl Default for AmortizedCooperation {
    fn default() -> Self {
        Self {
            completed_batches: 0,
            remaining: Self::POLL_INTERVAL,
            dispatch_segment_start: Self::POLL_INTERVAL,
        }
    }
}

impl AmortizedCooperation {
    pub const POLL_INTERVAL: u16 = 128;
    pub const FAIRNESS_LIMIT: u64 = 512;

    pub fn begin_dispatch(&mut self) {
        // Reset scheduling fairness only, NEVER separate hard tenant fuel.
        self.completed_batches = 0;
        // The poll phase belongs to the logical task, not a carrier turn.
        self.dispatch_segment_start = self.remaining;
    }

    // One small decrement and branch per committed backedge. Aggregate u64
    // accounting happens only once per 128 ticks, including while overdue.
    pub fn completed_backedge_needs_poll(&mut self) -> bool {
        self.remaining -= 1;
        if self.remaining != 0 {
            return false;
        }
        self.completed_batches = self
            .completed_batches
            .saturating_add(u64::from(self.dispatch_segment_start));
        self.remaining = Self::POLL_INTERVAL;
        self.dispatch_segment_start = Self::POLL_INTERVAL;
        true
    }

    pub fn completed_backedges(&self) -> u64 {
        self.completed_batches
            .saturating_add(u64::from(self.dispatch_segment_start - self.remaining))
    }

    pub fn fairness_expired(&self) -> bool {
        self.completed_backedges() >= Self::FAIRNESS_LIMIT
    }
}

#[cfg(test)]
mod tests {
    use super::AmortizedCooperation;

    #[test]
    fn polls_only_once_per_128_even_after_fairness_exhaustion() {
        let mut quantum = AmortizedCooperation::default();
        let mut polls = 0;
        for tick in 1..=1_000_000 {
            let due = quantum.completed_backedge_needs_poll();
            assert_eq!(due, tick % 128 == 0, "unexpected poll at tick {tick}");
            assert_eq!(quantum.completed_backedges(), tick);
            assert_eq!(quantum.fairness_expired(), tick >= 512);
            if due {
                polls += 1;
            }
        }
        assert_eq!(polls, 7_812);
        assert_eq!(quantum.completed_backedges(), 1_000_000);
        quantum.begin_dispatch();
        assert_eq!(quantum.completed_backedges(), 0);
        for tick in 1..=128 {
            assert_eq!(
                quantum.completed_backedge_needs_poll(),
                (1_000_000 + tick) % 128 == 0
            );
            assert_eq!(quantum.completed_backedges(), tick);
        }
    }

    #[test]
    fn overflow_must_not_rearm_budget() {
        let mut q = AmortizedCooperation {
            completed_batches: u64::MAX,
            remaining: 1,
            dispatch_segment_start: 128,
        };
        assert!(q.completed_backedge_needs_poll());
        assert_eq!(q.completed_backedges(), u64::MAX);
        for _ in 0..127 {
            assert!(!q.completed_backedge_needs_poll());
        }
        assert!(q.completed_backedge_needs_poll());
        assert_eq!(q.completed_backedges(), u64::MAX);
        assert!(q.fairness_expired());
    }

    #[test]
    fn every_dispatch_partition_retains_task_poll_phase_and_exact_charge() {
        let mut cases = 0u64;
        let mut transitions = 0u64;
        for initial in 0..128u64 {
            for partition in 1..128u64 {
                let mut q = AmortizedCooperation::default();
                let mut total = 0u64;
                for _ in 0..initial {
                    total += 1;
                    assert_eq!(q.completed_backedge_needs_poll(), total.is_multiple_of(128));
                }
                for _ in 0..8 {
                    q.begin_dispatch();
                    assert_eq!(q.completed_backedges(), 0);
                    for local in 1..=partition {
                        total += 1;
                        transitions += 1;
                        assert_eq!(q.completed_backedge_needs_poll(), total.is_multiple_of(128));
                        assert_eq!(q.completed_backedges(), local);
                        assert_eq!(q.fairness_expired(), local >= 512);
                    }
                }
                q.begin_dispatch();
                for local in 1..=640u64 {
                    total += 1;
                    transitions += 1;
                    assert_eq!(q.completed_backedge_needs_poll(), total.is_multiple_of(128));
                    assert_eq!(q.completed_backedges(), local);
                    assert_eq!(q.fairness_expired(), local >= 512);
                }
                cases += 1;
            }
        }
        assert_eq!(cases, 16256);
        assert_eq!(transitions, 18726912);
        println!("HOST_COOPERATION_PARTITION_PASS cases={cases} transitions={transitions}");
    }

    #[test]
    fn saturation_then_redispatch_does_not_reset_poll_phase() {
        let mut q = AmortizedCooperation {
            completed_batches: u64::MAX,
            remaining: 17,
            dispatch_segment_start: 128,
        };
        assert!(!q.completed_backedge_needs_poll());
        assert_eq!(q.completed_backedges(), u64::MAX);
        q.begin_dispatch();
        assert_eq!(q.completed_backedges(), 0);
        for i in 1..=16u64 {
            assert_eq!(q.completed_backedge_needs_poll(), i == 16);
            assert_eq!(q.completed_backedges(), i);
        }
    }
}
