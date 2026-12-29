//! HOST_ONLY fixed-capacity exact physical receipts. A trusted join observer
//! settles only after physical access ends. Dropping a ticket is not settlement.
//! No OS reclamation, guest scheduler or bounded lock-latency claim.
#[cfg(feature = "loom")]
use loom::sync::Mutex;
use std::sync::Arc;
#[cfg(not(feature = "loom"))]
use std::sync::Mutex;

#[derive(Clone, Debug)]
pub struct Receipt {
    owner: Arc<()>,
    slot: usize,
    generation: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiptError {
    Capacity,
    Poisoned,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Free,
    Live,
    Cancelled,
    Quarantine,
}
struct Slot {
    generation: u64,
    phase: Phase,
}
struct State {
    slots: Vec<Slot>,
    sealed: bool,
    retired: bool,
    failed: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub capacity: usize,
    pub available: usize,
    pub live: usize,
    pub cancelled: usize,
    pub quarantine: usize,
    pub exhausted: usize,
    pub sealed: bool,
    pub retired: bool,
    pub failed: bool,
}
pub struct PhysicalReceiptRegistry {
    owner: Arc<()>,
    state: Mutex<State>,
}
impl PhysicalReceiptRegistry {
    pub fn new(capacity: usize) -> Result<Self, ReceiptError> {
        if !(1..=4096).contains(&capacity) {
            return Err(ReceiptError::Capacity);
        }
        Ok(Self {
            owner: Arc::new(()),
            state: Mutex::new(State {
                slots: (0..capacity)
                    .map(|_| Slot {
                        generation: 0,
                        phase: Phase::Free,
                    })
                    .collect(),
                sealed: false,
                retired: false,
                failed: false,
            }),
        })
    }
    pub fn enroll(&self) -> Result<Option<Receipt>, ReceiptError> {
        let mut s = self.state.lock().map_err(|_| ReceiptError::Poisoned)?;
        if s.sealed || s.retired || s.failed {
            return Ok(None);
        }
        let Some((slot, x)) = s
            .slots
            .iter_mut()
            .enumerate()
            .find(|(_, x)| x.phase == Phase::Free && x.generation != u64::MAX)
        else {
            return Ok(None);
        };
        x.generation += 1;
        x.phase = Phase::Live;
        Ok(Some(Receipt {
            owner: self.owner.clone(),
            slot,
            generation: x.generation,
        }))
    }
    fn exact<'a>(&self, s: &'a mut State, t: &Receipt) -> Option<&'a mut Slot> {
        if !Arc::ptr_eq(&self.owner, &t.owner) {
            return None;
        }
        s.slots
            .get_mut(t.slot)
            .filter(|x| x.generation == t.generation)
    }
    pub fn request_cancel(&self, t: &Receipt) -> Result<bool, ReceiptError> {
        let mut s = self.state.lock().map_err(|_| ReceiptError::Poisoned)?;
        if s.failed {
            return Ok(false);
        }
        let Some(x) = self.exact(&mut s, t) else {
            return Ok(false);
        };
        if x.phase != Phase::Live {
            return Ok(false);
        }
        x.phase = Phase::Cancelled;
        Ok(true)
    }
    /// Call after physical worker join or independently proven non-start.
    pub fn settle(&self, t: &Receipt) -> Result<bool, ReceiptError> {
        let mut s = self.state.lock().map_err(|_| ReceiptError::Poisoned)?;
        if s.failed {
            return Ok(false);
        }
        let Some(x) = self.exact(&mut s, t) else {
            return Ok(false);
        };
        if !matches!(x.phase, Phase::Live | Phase::Cancelled) {
            return Ok(false);
        }
        x.phase = Phase::Free;
        Ok(true)
    }
    /// An uncertain physical outcome retains the obligation permanently.
    pub fn quarantine(&self, t: &Receipt) -> Result<bool, ReceiptError> {
        let mut s = self.state.lock().map_err(|_| ReceiptError::Poisoned)?;
        let Some(x) = self.exact(&mut s, t) else {
            return Ok(false);
        };
        if !matches!(x.phase, Phase::Live | Phase::Cancelled) {
            return Ok(false);
        }
        x.phase = Phase::Quarantine;
        s.failed = true;
        Ok(true)
    }
    pub fn seal(&self) -> Result<(), ReceiptError> {
        self.state
            .lock()
            .map_err(|_| ReceiptError::Poisoned)?
            .sealed = true;
        Ok(())
    }
    pub fn try_retire(&self) -> Result<bool, ReceiptError> {
        let mut s = self.state.lock().map_err(|_| ReceiptError::Poisoned)?;
        if !s.sealed || s.failed || s.slots.iter().any(|x| x.phase != Phase::Free) {
            return Ok(false);
        }
        s.retired = true;
        Ok(true)
    }
    pub fn snapshot(&self) -> Result<Snapshot, ReceiptError> {
        let s = self.state.lock().map_err(|_| ReceiptError::Poisoned)?;
        let mut out = Snapshot {
            capacity: s.slots.len(),
            available: 0,
            live: 0,
            cancelled: 0,
            quarantine: 0,
            exhausted: 0,
            sealed: s.sealed,
            retired: s.retired,
            failed: s.failed,
        };
        for x in &s.slots {
            match x.phase {
                Phase::Free if x.generation == u64::MAX => out.exhausted += 1,
                Phase::Free => out.available += 1,
                Phase::Live => out.live += 1,
                Phase::Cancelled => out.cancelled += 1,
                Phase::Quarantine => out.quarantine += 1,
            }
        }
        Ok(out)
    }
}

#[cfg(all(test, not(feature = "loom")))]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use std::thread;

    #[test]
    fn identity_cancel_and_quarantine() {
        assert!(matches!(
            PhysicalReceiptRegistry::new(0),
            Err(ReceiptError::Capacity)
        ));
        let a = PhysicalReceiptRegistry::new(2).unwrap();
        let b = PhysicalReceiptRegistry::new(1).unwrap();
        let old = a.enroll().unwrap().unwrap();
        let peer = b.enroll().unwrap().unwrap();
        assert!(!a.settle(&peer).unwrap());
        assert!(!a.quarantine(&peer).unwrap());
        assert!(a.request_cancel(&old).unwrap());
        assert_eq!(a.snapshot().unwrap().cancelled, 1);
        assert!(a.settle(&old).unwrap());
        let next = a.enroll().unwrap().unwrap();
        assert!(!a.settle(&old).unwrap());
        assert!(!a.request_cancel(&old).unwrap());
        let other = a.enroll().unwrap().unwrap();
        assert!(a.enroll().unwrap().is_none());
        assert!(a.quarantine(&next).unwrap());
        assert!(!a.settle(&next).unwrap());
        assert!(!a.settle(&other).unwrap());
        a.seal().unwrap();
        assert!(!a.try_retire().unwrap());
        let s = a.snapshot().unwrap();
        assert_eq!(
            (s.quarantine, s.live, s.available, s.failed),
            (1, 1, 0, true)
        );
        assert!(b.settle(&peer).unwrap());
        b.seal().unwrap();
        assert!(b.try_retire().unwrap());
    }

    #[test]
    fn full_width_exhaustion_never_wraps() {
        let p = PhysicalReceiptRegistry::new(1).unwrap();
        p.state.lock().unwrap().slots[0].generation = u64::MAX - 1;
        let t = p.enroll().unwrap().unwrap();
        assert_eq!(t.generation, u64::MAX);
        assert!(p.settle(&t).unwrap());
        assert!(p.enroll().unwrap().is_none());
        assert_eq!(p.snapshot().unwrap().exhausted, 1);
        p.seal().unwrap();
        assert!(p.try_retire().unwrap());
        assert!(!p.settle(&t).unwrap());
    }

    #[test]
    fn admission_seal_races() {
        for _ in 0..256 {
            let p = PhysicalReceiptRegistry::new(1).unwrap();
            let gate = Barrier::new(2);
            thread::scope(|scope| {
                let a = scope.spawn(|| {
                    gate.wait();
                    p.enroll().unwrap()
                });
                gate.wait();
                p.seal().unwrap();
                let early = p.try_retire().unwrap();
                match a.join().unwrap() {
                    Some(t) => {
                        assert!(!early);
                        assert!(p.settle(&t).unwrap());
                    }
                    None => assert!(early),
                }
            });
            assert!(p.try_retire().unwrap());
            assert!(p.enroll().unwrap().is_none());
        }
        println!("PHYSICAL_RECEIPT_SEAL_RACES_PASS cases=256");
    }
}
