//! Serialized host periodic cursor. The owner supplies monotonic samples and
//! arms/cancels the actual physical timer; tickets are local to this cursor.
//! Never reconstruct a cursor while old receipts can still reach it.
use crate::phase_locked_release::next_release;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Denied {
    InvalidPeriod,
    ClockRegression,
    Overflow,
    Busy,
    Stale,
    Early,
    Closed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arm {
    pub ticket: u64,
    pub deadline_ns: i64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Publication {
    pub index: i64,
    pub skipped: i64,
    pub release_ns: i64,
}

#[derive(Debug)]
pub struct Interval {
    epoch: i64,
    period: i64,
    observed: i64,
    last: i64,
    issued: u64,
    active: Option<Arm>,
    closed: bool,
}
impl Interval {
    pub fn new(epoch: i64, period: i64) -> Result<Self, Denied> {
        if epoch < 0 || period <= 0 {
            return Err(Denied::InvalidPeriod);
        }
        Ok(Self {
            epoch,
            period,
            observed: epoch,
            last: 0,
            issued: 0,
            active: None,
            closed: false,
        })
    }
    pub fn last_index(&self) -> i64 {
        self.last
    }
    pub fn active(&self) -> Option<Arm> {
        self.active
    }
    fn plan(&self, now: i64) -> Result<Publication, Denied> {
        if now < self.observed {
            return Err(Denied::ClockRegression);
        }
        let p = next_release(self.period, self.last, now - self.epoch).ok_or(Denied::Overflow)?;
        let release_ns = p
            .index
            .checked_mul(self.period)
            .and_then(|n| self.epoch.checked_add(n))
            .ok_or(Denied::Overflow)?;
        Ok(Publication {
            index: p.index,
            skipped: p.skipped,
            release_ns,
        })
    }
    pub fn begin(&mut self, now: i64) -> Result<Arm, Denied> {
        if self.closed {
            return Err(Denied::Closed);
        }
        if self.active.is_some() {
            return Err(Denied::Busy);
        }
        if now < self.observed {
            return Err(Denied::ClockRegression);
        }
        self.observed = now;
        let plan = self.plan(now)?;
        let ticket = self
            .issued
            .checked_add(1)
            .filter(|&n| n < u64::MAX)
            .ok_or(Denied::Overflow)?;
        let arm = Arm {
            ticket,
            deadline_ns: plan.release_ns,
        };
        self.issued = ticket;
        self.active = Some(arm);
        Ok(arm)
    }
    /// Early receipt leaves the same logical arm pending. The owner can rearm
    /// it with the same absolute deadline; obsolete physical arms are fenced
    /// by the owner independently. Failed publication leaves the active ticket
    /// and published index intact, but an authenticated monotonic sample is
    /// retained even when the receipt is early or arithmetic is exhausted.
    pub fn receive(&mut self, ticket: u64, now: i64) -> Result<Publication, Denied> {
        if self.closed {
            return Err(Denied::Closed);
        }
        let arm = self
            .active
            .filter(|a| a.ticket == ticket)
            .ok_or(Denied::Stale)?;
        if now < self.observed {
            return Err(Denied::ClockRegression);
        }
        self.observed = now;
        let plan = self.plan(now)?;
        if now < arm.deadline_ns || now < plan.release_ns {
            return Err(Denied::Early);
        }
        self.last = plan.index;
        self.active = None;
        Ok(plan)
    }
    pub fn cancel(&mut self, ticket: u64) -> bool {
        if self.active.is_some_and(|a| a.ticket == ticket) {
            self.active = None;
            true
        } else {
            false
        }
    }
    pub fn close(&mut self) -> Option<Arm> {
        self.closed = true;
        self.active.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn phase_and_receipt_identity() {
        let mut i = Interval::new(5, 10).unwrap();
        let a = i.begin(5).unwrap();
        assert_eq!(a.deadline_ns, 15);
        assert_eq!(i.begin(5), Err(Denied::Busy));
        assert_eq!(i.receive(a.ticket, 14), Err(Denied::Early));
        assert_eq!(i.active(), Some(a));
        assert_eq!(
            i.receive(a.ticket, 15),
            Ok(Publication {
                index: 1,
                skipped: 0,
                release_ns: 15
            })
        );
        let b = i.begin(39).unwrap();
        assert_eq!(b.deadline_ns, 35);
        assert_eq!(i.receive(a.ticket, 100), Err(Denied::Stale));
        assert!(!i.cancel(a.ticket));
        assert_eq!(
            i.receive(b.ticket, 45),
            Ok(Publication {
                index: 4,
                skipped: 2,
                release_ns: 45
            })
        );
        let c = i.begin(45).unwrap();
        assert_eq!(c.deadline_ns, 55);
        assert!(i.cancel(c.ticket));
        let d = i.begin(45).unwrap();
        assert_ne!(c.ticket, d.ticket);
        assert_eq!(i.receive(c.ticket, 55), Err(Denied::Stale));
        assert_eq!(i.receive(d.ticket, 44), Err(Denied::ClockRegression));
        assert_eq!(
            i.receive(d.ticket, 55),
            Ok(Publication {
                index: 5,
                skipped: 0,
                release_ns: 55
            })
        );
        let e = i.begin(55).unwrap();
        assert_eq!(i.close(), Some(e));
        assert_eq!(i.close(), None);
        assert_eq!(i.receive(e.ticket, 65), Err(Denied::Closed));
        assert_eq!(i.last_index(), 5);
    }
    #[test]
    fn authentic_early_sample_sets_floor_but_stale_receipt_does_not() {
        let mut i = Interval::new(5, 10).unwrap();
        let a = i.begin(5).unwrap();
        assert_eq!(i.receive(a.ticket, 14), Err(Denied::Early));
        assert_eq!(i.receive(a.ticket, 13), Err(Denied::ClockRegression));
        assert_eq!(i.receive(a.ticket + 1, i64::MAX), Err(Denied::Stale));
        assert_eq!(i.active(), Some(a));
        assert_eq!(
            i.receive(a.ticket, 15),
            Ok(Publication {
                index: 1,
                skipped: 0,
                release_ns: 15
            })
        );
        let b = i.begin(15).unwrap();
        assert_eq!(i.receive(b.ticket, 24), Err(Denied::Early));
        assert!(i.cancel(b.ticket));
        assert_eq!(i.begin(23), Err(Denied::ClockRegression));
        let c = i.begin(24).unwrap();
        assert_eq!(
            i.receive(c.ticket, 25),
            Ok(Publication {
                index: 2,
                skipped: 0,
                release_ns: 25
            })
        );
    }
    #[test]
    fn overflow_and_identity_exhaustion() {
        assert!(Interval::new(0, 0).is_err());
        let mut i = Interval::new(i64::MAX - 5, 6).unwrap();
        assert_eq!(i.begin(i64::MAX - 5), Err(Denied::Overflow));
        assert_eq!(i.active(), None);
        let mut i = Interval::new(0, 1).unwrap();
        i.issued = u64::MAX - 1;
        assert_eq!(i.begin(0), Err(Denied::Overflow));
        assert_eq!(i.active(), None);
    }
    #[test]
    fn independent_small_trace_oracle() {
        let mut cases = 0;
        for epoch in 0..=3 {
            for period in 1..=6 {
                for start in epoch..=epoch + 20 {
                    for now in start..=start + 20 {
                        let mut i = Interval::new(epoch, period).unwrap();
                        let arm = i.begin(start).unwrap();
                        if now < arm.deadline_ns {
                            assert_eq!(i.receive(arm.ticket, now), Err(Denied::Early));
                            assert_eq!(i.last_index(), 0);
                        } else {
                            let mut index = 1;
                            while epoch + (index + 1) * period <= now {
                                index += 1;
                            }
                            assert_eq!(
                                i.receive(arm.ticket, now),
                                Ok(Publication {
                                    index,
                                    skipped: index - 1,
                                    release_ns: epoch + index * period
                                })
                            );
                            assert_eq!(i.receive(arm.ticket, now), Err(Denied::Stale));
                        }
                        cases += 1;
                    }
                }
            }
        }
        assert_eq!(cases, 10584);
        println!("PERIODIC_CURSOR_PASS cases={cases}");
    }
}
