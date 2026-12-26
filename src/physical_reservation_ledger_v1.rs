//! Fixed-size physical reservation ledger candidate for trusted runtime owners.
//! Not wired to allocators or guest ABI. Refund is an explicit physical reclaim
//! acknowledgement, not Drop. The owner must prove actual reclamation first.
//! One mutex serializes both aggregate counters and identity state.
#[cfg(feature = "loom")]
use loom::sync::Mutex;
#[cfg(not(feature = "loom"))]
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedgerError {
    InvalidSize,
    Exhausted,
    InvalidReceipt,
    Poisoned,
}
#[derive(Debug, Clone, Copy)]
struct Entry {
    generation: u64,
    charge: u64,
    reserved: u64,
}
#[derive(Debug)]
struct State<const N: usize> {
    entries: [Entry; N],
    used: u64,
    physical_used: u64,
}

/// A receipt is scoped to one live ledger, non-Copy, and carries no pointer
/// to guest backing memory. Trusted host code must retain it until reclaim.
#[must_use]
#[derive(Debug)]
pub struct Reservation<'a, const N: usize> {
    ledger: &'a ReservationLedger<N>,
    slot: usize,
    generation: u64,
    charge: u64,
    reserved: u64,
}
#[derive(Debug)]
pub struct ReservationLedger<const N: usize> {
    cap: u64,
    physical_cap: u64,
    state: Mutex<State<N>>,
}
impl<const N: usize> ReservationLedger<N> {
    pub fn new(cap: u64) -> Self {
        Self::new_dual(cap, cap)
    }
    pub fn new_dual(cap: u64, physical_cap: u64) -> Self {
        Self {
            cap,
            physical_cap,
            state: Mutex::new(State {
                entries: [Entry {
                    generation: 1,
                    charge: 0,
                    reserved: 0,
                }; N],
                used: 0,
                physical_used: 0,
            }),
        }
    }
    pub fn used(&self) -> Result<u64, LedgerError> {
        Ok(self.usage()?.0)
    }
    /// Atomically observe charged bytes and backing reservations.
    pub fn usage(&self) -> Result<(u64, u64), LedgerError> {
        let state = self.state.lock().map_err(|_| LedgerError::Poisoned)?;
        Ok((state.used, state.physical_used))
    }
    pub fn reserve(&self, bytes: u64) -> Result<Reservation<'_, N>, LedgerError> {
        self.reserve_dual(bytes, bytes)
    }
    pub fn reserve_dual(
        &self,
        bytes: u64,
        reserved: u64,
    ) -> Result<Reservation<'_, N>, LedgerError> {
        if bytes == 0 || reserved < bytes {
            return Err(LedgerError::InvalidSize);
        }
        let mut state = self.state.lock().map_err(|_| LedgerError::Poisoned)?;
        if bytes > self.cap - state.used || reserved > self.physical_cap - state.physical_used {
            return Err(LedgerError::Exhausted);
        }
        let slot = state
            .entries
            .iter()
            .position(|e| e.charge == 0 && e.generation != u64::MAX)
            .ok_or(LedgerError::Exhausted)?;
        let generation = state.entries[slot].generation;
        state.entries[slot].charge = bytes;
        state.entries[slot].reserved = reserved;
        state.used += bytes;
        state.physical_used += reserved;
        Ok(Reservation {
            ledger: self,
            slot,
            generation,
            charge: bytes,
            reserved,
        })
    }
    /// Call only after physical reclamation, with the original receipt.
    /// Rejection returns the receipt to the caller; never implicitly refunds.
    pub fn acknowledge_reclaim<'a>(
        &self,
        receipt: Reservation<'a, N>,
    ) -> Result<(), (LedgerError, Reservation<'a, N>)> {
        if !std::ptr::eq(self, receipt.ledger) {
            return Err((LedgerError::InvalidReceipt, receipt));
        }
        let mut state = match self.state.lock() {
            Ok(s) => s,
            Err(_) => return Err((LedgerError::Poisoned, receipt)),
        };
        let entry = state.entries[receipt.slot];
        if entry.generation != receipt.generation
            || entry.charge == 0
            || entry.charge != receipt.charge
            || entry.reserved != receipt.reserved
        {
            return Err((LedgerError::InvalidReceipt, receipt));
        }
        state.entries[receipt.slot] = Entry {
            generation: entry.generation + 1,
            charge: 0,
            reserved: 0,
        };
        state.used -= entry.charge;
        state.physical_used -= entry.reserved;
        Ok(())
    }
}
#[cfg(all(test, not(feature = "loom")))]
mod tests {
    use super::*;
    #[test]
    fn peak_and_foreign_receipt() {
        let a = ReservationLedger::<2>::new(12);
        let b = ReservationLedger::<2>::new(12);
        let original = a.reserve(4).unwrap();
        assert_eq!(a.reserve(9).unwrap_err(), LedgerError::Exhausted);
        assert_eq!(a.used(), Ok(4));
        let copy = a.reserve(8).unwrap();
        assert_eq!(a.used(), Ok(12));
        let (err, original) = b.acknowledge_reclaim(original).unwrap_err();
        assert_eq!(err, LedgerError::InvalidReceipt);
        assert_eq!(b.used(), Ok(0));
        a.acknowledge_reclaim(original).unwrap();
        assert_eq!(a.used(), Ok(8));
        a.acknowledge_reclaim(copy).unwrap();
        assert_eq!(a.used(), Ok(0));
    }
    #[test]
    fn exhaustion_retires_slot() {
        let a = ReservationLedger::<1>::new(u64::MAX);
        a.state.lock().unwrap().entries[0].generation = u64::MAX - 1;
        let r = a.reserve(u64::MAX).unwrap();
        assert_eq!(a.reserve(1).unwrap_err(), LedgerError::Exhausted);
        a.acknowledge_reclaim(r).unwrap();
        assert_eq!(a.used(), Ok(0));
        assert_eq!(a.reserve(1).unwrap_err(), LedgerError::Exhausted);
    }
    #[test]
    fn concurrent_competing_reservations() {
        use std::sync::Barrier;
        for _ in 0..64 {
            let a = ReservationLedger::<2>::new(7);
            let start = Barrier::new(3);
            let held = Barrier::new(3);
            std::thread::scope(|s| {
                let worker = || {
                    start.wait();
                    let r = a.reserve(4);
                    held.wait();
                    match r {
                        Ok(r) => {
                            a.acknowledge_reclaim(r).unwrap();
                            true
                        }
                        Err(e) => {
                            assert_eq!(e, LedgerError::Exhausted);
                            false
                        }
                    }
                };
                let x = s.spawn(worker);
                let y = s.spawn(worker);
                start.wait();
                held.wait();
                assert_ne!(x.join().unwrap(), y.join().unwrap());
            });
            assert_eq!(a.used(), Ok(0));
        }
        println!("CONCURRENT_LEDGER_PASS rounds=64 competitors=2");
    }
}

#[cfg(all(test, feature = "loom"))]
mod final_generation_loom {
    use super::*;
    use loom::{sync::Arc, thread};

    #[test]
    fn final_slot_generation_reclaims_without_blocking_sibling() {
        loom::model(|| {
            let ledger = Arc::new(ReservationLedger::<2>::new(2));
            {
                let mut state = ledger.state.lock().unwrap();
                state.entries[0].generation = u64::MAX - 1;
                state.entries[1].generation = u64::MAX - 1;
            }
            let a = ledger.clone();
            let b = ledger.clone();
            let worker = |l: Arc<ReservationLedger<2>>| {
                thread::spawn(move || {
                    let receipt = l.reserve(1).unwrap();
                    thread::yield_now();
                    l.acknowledge_reclaim(receipt).unwrap();
                })
            };
            let x = worker(a);
            let y = worker(b);
            x.join().unwrap();
            y.join().unwrap();
            assert_eq!(ledger.used(), Ok(0));
            assert_eq!(ledger.reserve(1).unwrap_err(), LedgerError::Exhausted);
            let state = ledger.state.lock().unwrap();
            assert!(
                state
                    .entries
                    .iter()
                    .all(|e| e.generation == u64::MAX && e.charge == 0)
            );
        });
    }
}
