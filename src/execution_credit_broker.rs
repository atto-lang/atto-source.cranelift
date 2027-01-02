//! Trusted host prototype: four serialized domain lanes share a CPU credit cap.
//! A receipt is not memory authority. The trusted caller must establish physical
//! quiescence and serialize CONTROL-pending updates. No guest or scheduler wiring.
#![forbid(unsafe_code)]
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Lane {
    Shared,
    Private,
    Untrusted,
    Control,
}
impl Lane {
    fn index(self) -> usize {
        match self {
            Self::Shared => 0,
            Self::Private => 1,
            Self::Untrusted => 2,
            Self::Control => 3,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidCapacity,
    Busy,
    Poisoned,
    Denied,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    Idle,
    Running,
    Cancelling,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Slot {
    phase: Phase,
    epoch: u64,
}
const EMPTY: Slot = Slot {
    phase: Phase::Idle,
    epoch: 0,
};
#[derive(Debug)]
struct State {
    used: u8,
    pending: bool,
    slots: [Slot; 4],
}

/// Private fields bind the lease to one broker instance, lane and generation.
/// Dropping a lease does not retire physical work.
#[must_use]
pub struct Lease {
    identity: Arc<()>,
    lane: Lane,
    epoch: u64,
}
pub struct Broker {
    identity: Arc<()>,
    cap: u8,
    state: Mutex<State>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub used: u8,
    pub cap: u8,
    pub control_pending: bool,
}

impl Broker {
    pub fn new(cap: u8) -> Result<Self, Error> {
        if !(1..=4).contains(&cap) {
            return Err(Error::InvalidCapacity);
        }
        Ok(Self {
            identity: Arc::new(()),
            cap,
            state: Mutex::new(State {
                used: 0,
                pending: false,
                slots: [EMPTY; 4],
            }),
        })
    }
    fn lock(&self) -> Result<MutexGuard<'_, State>, Error> {
        self.state.try_lock().map_err(|e| match e {
            TryLockError::WouldBlock => Error::Busy,
            TryLockError::Poisoned(_) => Error::Poisoned,
        })
    }
    pub fn snapshot(&self) -> Result<Snapshot, Error> {
        let s = self.lock()?;
        Ok(Snapshot {
            used: s.used,
            cap: self.cap,
            control_pending: s.pending,
        })
    }
    /// Only the trusted CONTROL queue owner may publish its pending state.
    pub fn set_control_pending(&self, pending: bool) -> Result<(), Error> {
        self.lock()?.pending = pending;
        Ok(())
    }
    pub fn try_acquire(&self, lane: Lane) -> Result<Lease, Error> {
        let mut s = self.lock()?;
        let i = lane.index();
        let slot = s.slots[i];
        if slot.phase != Phase::Idle
            || s.used >= self.cap
            || (lane != Lane::Control && s.pending && self.cap - s.used == 1)
        {
            return Err(Error::Denied);
        }
        let epoch = slot.epoch.checked_add(1).ok_or(Error::Denied)?;
        s.slots[i] = Slot {
            phase: Phase::Running,
            epoch,
        };
        s.used += 1;
        Ok(Lease {
            identity: Arc::clone(&self.identity),
            lane,
            epoch,
        })
    }
    fn authentic(&self, s: &State, lease: &Lease) -> bool {
        Arc::ptr_eq(&self.identity, &lease.identity)
            && s.slots[lease.lane.index()].epoch == lease.epoch
            && s.slots[lease.lane.index()].phase != Phase::Idle
    }
    pub fn cancel(&self, lease: &Lease) -> Result<(), Error> {
        let mut s = self.lock()?;
        if !self.authentic(&s, lease) || s.slots[lease.lane.index()].phase != Phase::Running {
            return Err(Error::Denied);
        }
        s.slots[lease.lane.index()].phase = Phase::Cancelling;
        Ok(())
    }
    /// Trusted host attestation only, never a guest-supplied boolean.
    /// The caller must already have established physical quiescence.
    pub fn retire(&self, lease: &Lease, physically_quiescent: bool) -> Result<(), Error> {
        let mut s = self.lock()?;
        if !physically_quiescent || !self.authentic(&s, lease) || s.used == 0 {
            return Err(Error::Denied);
        }
        s.slots[lease.lane.index()].phase = Phase::Idle;
        s.used -= 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LANES: [Lane; 4] = [Lane::Shared, Lane::Private, Lane::Untrusted, Lane::Control];

    #[test]
    fn cancellation_stale_foreign_and_reservation() {
        let a = Broker::new(1).unwrap();
        let b = Broker::new(1).unwrap();
        let old = a.try_acquire(Lane::Shared).unwrap();
        let foreign = b.try_acquire(Lane::Shared).unwrap();
        assert_eq!(a.cancel(&foreign), Err(Error::Denied));
        assert_eq!(a.retire(&foreign, true), Err(Error::Denied));
        a.cancel(&old).unwrap();
        assert_eq!(a.cancel(&old), Err(Error::Denied));
        assert_eq!(a.retire(&old, false), Err(Error::Denied));
        assert_eq!(a.snapshot().unwrap().used, 1);
        a.set_control_pending(true).unwrap();
        assert!(matches!(a.try_acquire(Lane::Control), Err(Error::Denied)));
        a.retire(&old, true).unwrap();
        assert_eq!(a.retire(&old, true), Err(Error::Denied));
        assert!(matches!(a.try_acquire(Lane::Private), Err(Error::Denied)));
        let control = a.try_acquire(Lane::Control).unwrap();
        a.retire(&control, true).unwrap();
        a.set_control_pending(false).unwrap();
        let current = a.try_acquire(Lane::Shared).unwrap();
        assert_eq!(a.retire(&old, true), Err(Error::Denied));
        assert_eq!(a.snapshot().unwrap().used, 1);
        a.retire(&current, true).unwrap();
        b.retire(&foreign, true).unwrap();
        assert_eq!(a.snapshot().unwrap().used, 0);
    }

    #[test]
    fn contention_and_poison_are_fail_closed() {
        assert!(matches!(Broker::new(0), Err(Error::InvalidCapacity)));
        assert!(matches!(Broker::new(5), Err(Error::InvalidCapacity)));
        let b = Broker::new(2).unwrap();
        let guard = b.state.lock().unwrap();
        assert!(matches!(b.try_acquire(Lane::Shared), Err(Error::Busy)));
        assert_eq!(b.set_control_pending(true), Err(Error::Busy));
        drop(guard);
        let _ = std::panic::catch_unwind(|| {
            let _guard = b.state.lock().unwrap();
            panic!("poison test");
        });
        assert!(matches!(b.try_acquire(Lane::Control), Err(Error::Poisoned)));
        assert_eq!(b.snapshot(), Err(Error::Poisoned));
    }

    #[test]
    fn exhausted_generation_cannot_wrap() {
        let b = Broker::new(1).unwrap();
        b.state.lock().unwrap().slots[0].epoch = u64::MAX - 1;
        let last = b.try_acquire(Lane::Shared).unwrap();
        assert_eq!(last.epoch, u64::MAX);
        b.retire(&last, true).unwrap();
        assert!(matches!(b.try_acquire(Lane::Shared), Err(Error::Denied)));
        assert_eq!(b.snapshot().unwrap().used, 0);
    }

    // Independent truth-table of legal phases, pending flag, and each capacity.
    #[test]
    fn exhaustive_admission_table() {
        let mut cases = 0;
        for cap in 1..=4 {
            for mask in 0u8..16 {
                let used = mask.count_ones() as u8;
                if used > cap {
                    continue;
                }
                for pending in [false, true] {
                    for lane in LANES {
                        let b = Broker::new(cap).unwrap();
                        {
                            let mut s = b.state.lock().unwrap();
                            s.pending = pending;
                            s.used = used;
                            for (i, slot) in s.slots.iter_mut().enumerate() {
                                if mask & (1 << i) != 0 {
                                    *slot = Slot {
                                        phase: Phase::Running,
                                        epoch: 1,
                                    };
                                }
                            }
                        }
                        let allow = mask & (1 << lane.index()) == 0
                            && used < cap
                            && (!pending || lane == Lane::Control || used + 1 < cap);
                        let lease = b.try_acquire(lane);
                        assert_eq!(lease.is_ok(), allow);
                        assert_eq!(b.snapshot().unwrap().used, used + u8::from(allow));
                        cases += 1;
                    }
                }
            }
        }
        assert_eq!(cases, 376);
    }

    #[test]
    fn competing_retirement_debits_exactly_once() {
        use std::sync::Barrier;
        for _ in 0..128 {
            let b = Broker::new(2).unwrap();
            let lease = b.try_acquire(Lane::Shared).unwrap();
            let peer = b.try_acquire(Lane::Private).unwrap();
            let start = Barrier::new(3);
            let (first, second, cancelled) = std::thread::scope(|scope| {
                let r1 = scope.spawn(|| {
                    start.wait();
                    retry(|| b.retire(&lease, true))
                });
                let r2 = scope.spawn(|| {
                    start.wait();
                    retry(|| b.retire(&lease, true))
                });
                let cancel = scope.spawn(|| {
                    start.wait();
                    retry(|| b.cancel(&lease))
                });
                (
                    r1.join().unwrap(),
                    r2.join().unwrap(),
                    cancel.join().unwrap(),
                )
            });
            assert!(matches!(
                (first, second),
                (Ok(()), Err(Error::Denied)) | (Err(Error::Denied), Ok(()))
            ));
            assert!(matches!(cancelled, Ok(()) | Err(Error::Denied)));
            assert_eq!(b.snapshot().unwrap().used, 1);
            assert_eq!(b.retire(&lease, true), Err(Error::Denied));
            b.retire(&peer, true).unwrap();
            assert_eq!(b.snapshot().unwrap().used, 0);
        }
    }

    fn retry<T>(mut f: impl FnMut() -> Result<T, Error>) -> Result<T, Error> {
        for _ in 0..100_000 {
            match f() {
                Err(Error::Busy) => std::thread::yield_now(),
                result => return result,
            }
        }
        panic!("contention did not settle");
    }

    #[test]
    fn concurrent_admission_and_retirement() {
        use std::sync::Barrier;
        for cap in 1..=4 {
            for _ in 0..32 {
                let b = Broker::new(cap).unwrap();
                let start = Barrier::new(4);
                let admitted = Barrier::new(4);
                let observed = Barrier::new(4);
                std::thread::scope(|scope| {
                    let mut handles = Vec::new();
                    for lane in LANES {
                        let (b, start, admitted, observed) = (&b, &start, &admitted, &observed);
                        handles.push(scope.spawn(move || {
                            start.wait();
                            let lease = retry(|| b.try_acquire(lane));
                            admitted.wait();
                            let used = retry(|| b.snapshot()).unwrap().used;
                            observed.wait();
                            assert_eq!(used, cap);
                            match lease {
                                Ok(l) => {
                                    retry(|| b.cancel(&l)).unwrap();
                                    retry(|| b.retire(&l, true)).unwrap();
                                    1u8
                                }
                                Err(Error::Denied) => 0,
                                Err(e) => panic!("unexpected: {e:?}"),
                            }
                        }));
                    }
                    assert_eq!(
                        handles.into_iter().map(|h| h.join().unwrap()).sum::<u8>(),
                        cap
                    );
                });
                assert_eq!(b.snapshot().unwrap().used, 0);
            }
        }
    }

    // Same operation alphabet/depth as the JS/Wasm host credit trace oracle.
    // Start near u64 exhaustion so both implementations have two acquisitions
    // per lane. This is a test-only initial state, never a guest authority.
    #[test]
    fn bounded_mixed_lane_traces_preserve_physical_credit_and_epoch_fencing() {
        const OPS: usize = 9;
        const DEPTH: usize = 5;
        let lanes = [Lane::Shared, Lane::Control];
        let foreign = Broker::new(1).unwrap();
        let foreign_lease = foreign.try_acquire(Lane::Shared).unwrap();
        let mut traces = 0usize;
        let mut transitions = 0usize;
        for capacity in [1u8, 2] {
            for code in 0..OPS.pow(DEPTH as u32) {
                let broker = Broker::new(capacity).unwrap();
                {
                    let mut s = broker.state.lock().unwrap();
                    for lane in lanes {
                        s.slots[lane.index()].epoch = u64::MAX - 2;
                    }
                }
                // Independent finite-state oracle: 0 idle, 1 running, 2 cancelling.
                let mut live = [0u8; 2];
                let mut epochs = [0u64; 2];
                let mut receipts: [Option<Lease>; 2] = [None, None];
                let mut stale: Option<Lease> = None;
                let mut pending = false;
                let mut digits = code;
                for step in 0..DEPTH {
                    let op = digits % OPS;
                    digits /= OPS;
                    let used = live.iter().filter(|&&phase| phase != 0).count() as u8;
                    let ctx = (capacity, code, step, op);
                    match op {
                        0 | 1 => {
                            let allowed = live[op] == 0
                                && epochs[op] < 2
                                && used < capacity
                                && !(op == 0 && pending && used + 1 == capacity);
                            match broker.try_acquire(lanes[op]) {
                                Ok(lease) => {
                                    assert!(allowed, "{ctx:?}");
                                    epochs[op] += 1;
                                    assert_eq!(lease.epoch, u64::MAX - 2 + epochs[op], "{ctx:?}");
                                    assert_eq!(lease.lane, lanes[op], "{ctx:?}");
                                    receipts[op] = Some(lease);
                                    live[op] = 1;
                                }
                                Err(Error::Denied) => assert!(!allowed, "{ctx:?}"),
                                Err(e) => panic!("unexpected {e:?} at {ctx:?}"),
                            }
                        }
                        2 => {
                            let receipt = receipts[0].as_ref().unwrap_or(&foreign_lease);
                            let allowed = live[0] == 1;
                            assert_eq!(
                                broker.cancel(receipt),
                                if allowed { Ok(()) } else { Err(Error::Denied) },
                                "{ctx:?}"
                            );
                            if allowed {
                                live[0] = 2;
                            }
                        }
                        3 => {
                            let receipt = receipts[0].as_ref().unwrap_or(&foreign_lease);
                            assert_eq!(
                                broker.retire(receipt, false),
                                Err(Error::Denied),
                                "{ctx:?}"
                            );
                        }
                        4 | 5 => {
                            let lane = op - 4;
                            let receipt = receipts[lane].as_ref().unwrap_or(&foreign_lease);
                            let allowed = live[lane] != 0;
                            assert_eq!(
                                broker.retire(receipt, true),
                                if allowed { Ok(()) } else { Err(Error::Denied) },
                                "{ctx:?}"
                            );
                            if allowed {
                                if stale.is_none() {
                                    stale = Some(Lease {
                                        identity: Arc::clone(&receipt.identity),
                                        lane: receipt.lane,
                                        epoch: receipt.epoch,
                                    });
                                }
                                live[lane] = 0;
                            }
                        }
                        6 | 7 => {
                            pending = op == 6;
                            assert_eq!(broker.set_control_pending(pending), Ok(()), "{ctx:?}");
                        }
                        _ => {
                            let receipt = stale.as_ref().unwrap_or(&foreign_lease);
                            assert_eq!(broker.cancel(receipt), Err(Error::Denied), "{ctx:?}");
                            assert_eq!(broker.retire(receipt, true), Err(Error::Denied), "{ctx:?}");
                        }
                    }
                    assert_eq!(
                        broker.snapshot().unwrap(),
                        Snapshot {
                            used: live.iter().filter(|&&phase| phase != 0).count() as u8,
                            cap: capacity,
                            control_pending: pending,
                        },
                        "{ctx:?}"
                    );
                    transitions += 1;
                }
                traces += 1;
            }
        }
        assert_eq!(traces, 118_098);
        assert_eq!(transitions, 590_490);
    }
}
