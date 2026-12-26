//! Trusted serialized virtual timer queue, not guest authority or a carrier.
//! The owner advances time and takes a bounded batch, then dispatches receipts.
//! Use a one-element output for interleaving rearm with receipt consumption.
//! No allocations after construction; bounded linear scan per receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Denied {
    InvalidTime,
    Capacity,
    IdentityExhausted,
    ClockRegression,
    Budget,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Receipt {
    pub id: u64,
    pub deadline_ns: i64,
    pub observed_ns: i64,
}
#[derive(Clone, Copy, Debug)]
struct Event {
    id: u64,
    deadline: i64,
}
pub struct VirtualTimerHost {
    now: i64,
    issued: u64,
    capacity: usize,
    pending: Vec<Event>,
}
impl VirtualTimerHost {
    pub fn new(epoch: i64, capacity: usize) -> Result<Self, Denied> {
        if epoch < 0 {
            return Err(Denied::InvalidTime);
        }
        if !(1..=4096).contains(&capacity) {
            return Err(Denied::Capacity);
        }
        Ok(Self {
            now: epoch,
            issued: 0,
            capacity,
            pending: Vec::with_capacity(capacity),
        })
    }
    pub fn now_ns(&self) -> i64 {
        self.now
    }
    pub fn pending(&self) -> usize {
        self.pending.len()
    }
    pub fn arm_at(&mut self, deadline: i64) -> Result<u64, Denied> {
        if deadline < 0 {
            return Err(Denied::InvalidTime);
        }
        if self.pending.len() == self.capacity {
            return Err(Denied::Capacity);
        }
        let id = self
            .issued
            .checked_add(1)
            .filter(|&n| n < u64::MAX)
            .ok_or(Denied::IdentityExhausted)?;
        self.pending.push(Event { id, deadline });
        self.issued = id;
        Ok(id)
    }
    pub fn cancel(&mut self, id: u64) -> bool {
        if let Some(i) = self.pending.iter().position(|x| x.id == id) {
            self.pending.swap_remove(i);
            true
        } else {
            false
        }
    }
    /// A zero budget advances time without consuming any records. Invalid
    /// operations leave the clock, queue and output unchanged.
    pub fn advance_to(&mut self, target: i64, out: &mut [Receipt]) -> Result<usize, Denied> {
        if target < 0 {
            return Err(Denied::InvalidTime);
        }
        if target < self.now {
            return Err(Denied::ClockRegression);
        }
        if out.len() > 4096 {
            return Err(Denied::Budget);
        }
        self.now = target;
        let mut count = 0;
        for slot in out {
            let next = self
                .pending
                .iter()
                .enumerate()
                .filter(|(_, event)| event.deadline <= target)
                .min_by_key(|(_, event)| (event.deadline, event.id))
                .map(|(i, _)| i);
            let Some(i) = next else { break };
            let e = self.pending.swap_remove(i);
            *slot = Receipt {
                id: e.id,
                deadline_ns: e.deadline,
                observed_ns: target,
            };
            count += 1;
        }
        Ok(count)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::phase_locked_interval::{Interval, Publication};

    #[test]
    fn stable_trace_and_denial() {
        fn run() -> [Receipt; 3] {
            let mut c = VirtualTimerHost::new(0, 3).unwrap();
            let a = c.arm_at(5).unwrap();
            let b = c.arm_at(3).unwrap();
            let d = c.arm_at(3).unwrap();
            assert_eq!(c.arm_at(0), Err(Denied::Capacity));
            assert!(c.cancel(a));
            assert!(!c.cancel(a));
            let e = c.arm_at(3).unwrap();
            let mut result = [Receipt::default(); 3];
            assert_eq!(c.advance_to(2, &mut result), Ok(0));
            assert_eq!(c.advance_to(3, &mut []), Ok(0));
            assert_eq!(c.advance_to(3, &mut result[..1]), Ok(1));
            assert_eq!(c.advance_to(7, &mut result[1..]), Ok(2));
            assert_eq!(result.map(|r| r.id), [b, d, e]);
            assert_eq!(c.pending(), 0);
            assert_eq!(c.advance_to(6, &mut result), Err(Denied::ClockRegression));
            assert_eq!(c.now_ns(), 7);
            result
        }
        assert_eq!(run(), run());
        let mut c = VirtualTimerHost::new(0, 1).unwrap();
        c.issued = u64::MAX - 1;
        assert_eq!(c.arm_at(0), Err(Denied::IdentityExhausted));
        assert_eq!(c.pending(), 0);
    }
    #[test]
    fn actual_periodic_cursor_without_wall_time() {
        let mut c = VirtualTimerHost::new(0, 1).unwrap();
        let mut i = Interval::new(c.now_ns(), 10).unwrap();
        let a = i.begin(c.now_ns()).unwrap();
        c.arm_at(a.deadline_ns).unwrap();
        let mut r = [Receipt::default(); 1];
        assert_eq!(c.advance_to(9, &mut r), Ok(0));
        assert_eq!(c.advance_to(10, &mut r), Ok(1));
        assert_eq!(
            i.receive(a.ticket, r[0].observed_ns),
            Ok(Publication {
                index: 1,
                skipped: 0,
                release_ns: 10
            })
        );
        let b = i.begin(c.now_ns()).unwrap();
        c.arm_at(b.deadline_ns).unwrap();
        assert_eq!(c.advance_to(45, &mut r), Ok(1));
        assert_eq!(
            i.receive(b.ticket, r[0].observed_ns),
            Ok(Publication {
                index: 4,
                skipped: 2,
                release_ns: 40
            })
        );
        let a = i.begin(c.now_ns()).unwrap();
        let id = c.arm_at(a.deadline_ns).unwrap();
        assert!(c.cancel(id));
        assert!(i.cancel(a.ticket));
        assert_eq!(c.advance_to(60, &mut r), Ok(0));
        assert_eq!(i.last_index(), 4);
    }
    #[test]
    fn exhaustive_order_and_budget_oracle() {
        let mut cases = 0;
        for a in 0..=5 {
            for b in 0..=5 {
                for d in 0..=5 {
                    for mask in 0..8 {
                        for time in 0..=5 {
                            for budget in 0..=3 {
                                let mut c = VirtualTimerHost::new(0, 3).unwrap();
                                for (i, deadline) in [a, b, d].into_iter().enumerate() {
                                    let id = c.arm_at(deadline).unwrap();
                                    assert_eq!(id, (i + 1) as u64);
                                }
                                for i in 0..3 {
                                    if mask & (1 << i) != 0 {
                                        assert!(c.cancel(i + 1));
                                    }
                                }
                                let mut expected = Vec::new();
                                for deadline in 0..=time {
                                    for (i, value) in [a, b, d].into_iter().enumerate() {
                                        if value == deadline && mask & (1 << i) == 0 {
                                            expected.push(Receipt {
                                                id: (i + 1) as u64,
                                                deadline_ns: deadline,
                                                observed_ns: time,
                                            });
                                        }
                                    }
                                }
                                let mut out = [Receipt::default(); 3];
                                let n = c.advance_to(time, &mut out[..budget]).unwrap();
                                assert_eq!(n, expected.len().min(budget));
                                assert_eq!(&out[..n], &expected[..n]);
                                assert_eq!(
                                    c.pending(),
                                    3 - (mask as u32).count_ones() as usize - n
                                );
                                assert!(out[n..].iter().all(|v| *v == Receipt::default()));
                                cases += 1;
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(cases, 41472);
        println!("VIRTUAL_TIMER_ORDER_PASS cases={cases}");
    }
}

/// A receipt mismatch is distinct from an invalid virtual-clock request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayDenied {
    Clock(Denied),
    Mismatch,
}

impl VirtualTimerHost {
    /// Inspect the next due receipt without advancing time or consuming it.
    /// The caller owns the serialized clock boundary and target selection.
    pub fn next_due_at(&self, target: i64) -> Result<Option<Receipt>, Denied> {
        if target < 0 {
            return Err(Denied::InvalidTime);
        }
        if target < self.now {
            return Err(Denied::ClockRegression);
        }
        Ok(self
            .pending
            .iter()
            .filter(|event| event.deadline <= target)
            .min_by_key(|event| (event.deadline, event.id))
            .map(|event| Receipt {
                id: event.id,
                deadline_ns: event.deadline,
                observed_ns: target,
            }))
    }

    /// Consume exactly the next due receipt at an independently selected clock
    /// boundary. A mismatch leaves the clock and queue unchanged. No guest
    /// authority, replay-session authentication or physical dispatch is implied.
    pub fn replay_one(&mut self, target: i64, expected: Receipt) -> Result<Receipt, ReplayDenied> {
        let next = self.next_due_at(target).map_err(ReplayDenied::Clock)?;
        if next != Some(expected) {
            return Err(ReplayDenied::Mismatch);
        }
        let index = self
            .pending
            .iter()
            .position(|event| event.id == expected.id)
            .ok_or(ReplayDenied::Mismatch)?;
        let event = self.pending.swap_remove(index);
        self.now = target;
        Ok(Receipt {
            id: event.id,
            deadline_ns: event.deadline,
            observed_ns: target,
        })
    }
}

#[cfg(test)]
mod replay_tests {
    use super::*;

    #[test]
    fn replay_receipts_match_live_queue_and_denials_are_atomic() {
        let mut cases = 0;
        for a in 0..=2 {
            for b in 0..=2 {
                for c in 0..=2 {
                    for mask in 0..8 {
                        for target in 0..=2 {
                            let mut live = VirtualTimerHost::new(0, 3).unwrap();
                            let mut replay = VirtualTimerHost::new(0, 3).unwrap();
                            for deadline in [a, b, c] {
                                assert_eq!(live.arm_at(deadline), replay.arm_at(deadline));
                            }
                            for id in 1..=3 {
                                if mask & (1 << (id - 1)) != 0 {
                                    assert!(live.cancel(id));
                                    assert!(replay.cancel(id));
                                }
                            }
                            let mut out = [Receipt::default(); 3];
                            let count = live.advance_to(target, &mut out).unwrap();
                            for expected in &out[..count] {
                                assert_eq!(replay.next_due_at(target), Ok(Some(*expected)));
                                let before = (replay.now_ns(), replay.pending());
                                for wrong in [
                                    Receipt {
                                        id: 99,
                                        ..*expected
                                    },
                                    Receipt {
                                        deadline_ns: expected.deadline_ns + 1,
                                        ..*expected
                                    },
                                    Receipt {
                                        observed_ns: expected.observed_ns + 1,
                                        ..*expected
                                    },
                                ] {
                                    assert_eq!(
                                        replay.replay_one(target, wrong),
                                        Err(ReplayDenied::Mismatch)
                                    );
                                    assert_eq!((replay.now_ns(), replay.pending()), before);
                                    assert_eq!(replay.next_due_at(target), Ok(Some(*expected)));
                                }
                                assert_eq!(replay.replay_one(target, *expected), Ok(*expected));
                            }
                            let before = (replay.now_ns(), replay.pending());
                            assert_eq!(replay.next_due_at(target), Ok(None));
                            assert_eq!(
                                replay.replay_one(target, Receipt::default()),
                                Err(ReplayDenied::Mismatch)
                            );
                            assert_eq!((replay.now_ns(), replay.pending()), before);
                            assert_eq!(replay.advance_to(target, &mut []), Ok(0));
                            assert_eq!(replay.pending(), live.pending());
                            assert_eq!(replay.now_ns(), live.now_ns());
                            assert_eq!(
                                replay.replay_one(-1, Receipt::default()),
                                Err(ReplayDenied::Clock(Denied::InvalidTime))
                            );
                            if target > 0 {
                                assert_eq!(
                                    replay.replay_one(target - 1, Receipt::default()),
                                    Err(ReplayDenied::Clock(Denied::ClockRegression))
                                );
                            }
                            cases += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(cases, 648);
    }
}
