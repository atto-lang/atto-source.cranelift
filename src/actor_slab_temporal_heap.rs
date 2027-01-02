//! Trusted host-only temporal adapter. No raw pointer/borrow escapes, all accesses
//! re-resolve under one mutex because slab growth may relocate backing storage.
use crate::actor_slab_heap::{ActorSlabHeap, Config, ScopedHandle32, SlabError};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Slab(SlabError),
    Closed,
    Authority,
    Draining,
    Conflict,
    Bounds,
    LoanCap,
    Poisoned,
}
impl From<SlabError> for Error {
    fn from(e: SlabError) -> Self {
        Self::Slab(e)
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Read,
    Write,
}
struct Slot {
    handle: ScopedHandle32,
    extent: usize,
    readers: usize,
    writer: bool,
    draining: bool,
}
struct State {
    slab: ActorSlabHeap,
    slots: Vec<Option<Slot>>,
    open: bool,
    active: usize,
    cap: usize,
}
impl State {
    fn index(&self, h: &ScopedHandle32) -> Result<usize, Error> {
        self.slab.resolve_scoped_handle(h)?;
        let i = ((h.word() & ((1u32 << self.slab.handle_slot_bits()) - 1)) - 1) as usize;
        let s = self
            .slots
            .get(i)
            .and_then(Option::as_ref)
            .ok_or(Error::Authority)?;
        if s.handle.word() != h.word() {
            return Err(Error::Authority);
        }
        Ok(i)
    }
    fn settle(&mut self, i: usize) -> Result<(), Error> {
        if let Some(s) = &self.slots[i]
            && s.draining
            && s.readers == 0
            && !s.writer
        {
            self.slab.free_scoped_handle(&s.handle)?;
            self.slots[i] = None;
        }
        if !self.open && self.slots.iter().all(Option::is_none) {
            self.slab.retire()
        }
        Ok(())
    }
    fn stop(&mut self) -> Result<(), Error> {
        self.open = false;
        for i in 0..self.slots.len() {
            if let Some(s) = &mut self.slots[i] {
                s.draining = true;
            }
            self.settle(i)?;
        }
        Ok(())
    }
}
/// Logical payload accounting, sampled atomically under the temporal heap lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryUsage {
    pub open: bool,
    pub live_payload_bytes: usize,
    pub retiring_payload_bytes: usize,
    pub charged_payload_bytes: usize,
    pub slab_backing_capacity_bytes: usize,
    pub active_loans: usize,
}
pub struct TemporalHeap {
    state: Arc<Mutex<State>>,
}
pub struct Lease {
    state: Arc<Mutex<State>>,
    index: usize,
    handle: ScopedHandle32,
    mode: Mode,
}
fn lock(s: &Mutex<State>) -> Result<MutexGuard<'_, State>, Error> {
    s.lock().map_err(|_| Error::Poisoned)
}
impl TemporalHeap {
    pub fn new(config: Config, slot_cap: usize, loan_cap: usize) -> Result<Self, Error> {
        Self::new_with_profile(config, slot_cap, loan_cap, None)
    }
    /// Explicit aggregate slab backing cap; temporal slot storage is separate.
    pub fn new_with_aggregate_peak_budget(
        config: Config,
        slot_cap: usize,
        loan_cap: usize,
        cap: usize,
    ) -> Result<Self, Error> {
        Self::new_with_profile(config, slot_cap, loan_cap, Some(cap))
    }
    fn new_with_profile(
        config: Config,
        slot_cap: usize,
        loan_cap: usize,
        peak: Option<usize>,
    ) -> Result<Self, Error> {
        if config.handle_capacity == 0
            || config.handle_capacity as usize > slot_cap
            || loan_cap == 0
        {
            return Err(Error::Slab(SlabError::InvalidConfig));
        }
        let mut slots = Vec::new();
        slots
            .try_reserve_exact(config.handle_capacity as usize)
            .map_err(|_| Error::Slab(SlabError::OutOfMemory))?;
        slots.resize_with(config.handle_capacity as usize, || None);
        let slab = match peak {
            Some(cap) => ActorSlabHeap::new_with_aggregate_peak_budget(config, cap)?,
            None => ActorSlabHeap::new(config)?,
        };
        Ok(Self {
            state: Arc::new(Mutex::new(State {
                slab,
                slots,
                open: true,
                active: 0,
                cap: loan_cap,
            })),
        })
    }
    pub fn allocate(&self, bytes: usize) -> Result<ScopedHandle32, Error> {
        let mut s = lock(&self.state)?;
        if !s.open {
            return Err(Error::Closed);
        }
        let h = s.slab.allocate_scoped_handle(bytes, 8)?;
        let i = ((h.word() & ((1u32 << s.slab.handle_slot_bits()) - 1)) - 1) as usize;
        assert!(s.slots[i].is_none(), "allocator returned occupied slot");
        s.slots[i] = Some(Slot {
            handle: h.clone(),
            extent: bytes,
            readers: 0,
            writer: false,
            draining: false,
        });
        Ok(h)
    }

    /// Trusted host byte-storage promotion, not a guest move or typed destructor.
    /// The source Option is consumed only after an unpublished slab copy exists.
    /// Caller owns the source exclusively; bytes must not contain borrowed references.
    pub fn promote_bytes<const N: usize>(
        &self,
        source: &mut Option<[u8; N]>,
    ) -> Result<ScopedHandle32, Error> {
        self.promote_bytes_impl::<N, false>(source)
    }
    // The true specialization is invoked only by the in-module fault test.
    fn promote_bytes_impl<const N: usize, const INJECT_POST_COPY: bool>(
        &self,
        source: &mut Option<[u8; N]>,
    ) -> Result<ScopedHandle32, Error> {
        let input = source.as_ref().ok_or(Error::Authority)?;
        let mut s = lock(&self.state)?;
        if !s.open {
            return Err(Error::Closed);
        }
        let h = s.slab.allocate_scoped_handle(N, 8)?;
        let i = ((h.word() & ((1u32 << s.slab.handle_slot_bits()) - 1)) - 1) as usize;
        assert!(s.slots[i].is_none(), "allocator returned occupied slot");
        let copied = s
            .slab
            .resolve_scoped_handle(&h)
            .and_then(|r| s.slab.bytes_mut(r, N))
            .map(|dst| dst.copy_from_slice(input));
        let copied = copied.and(if INJECT_POST_COPY {
            Err(SlabError::InvalidRef)
        } else {
            Ok(())
        });
        if let Err(e) = copied {
            // An unexpected allocator contradiction must never publish a handle.
            // Preserve source; close admission if rollback itself fails.
            if s.slab.free_scoped_handle(&h).is_err() {
                let _ = s.stop();
                return Err(Error::Poisoned);
            }
            return Err(e.into());
        }
        s.slots[i] = Some(Slot {
            handle: h.clone(),
            extent: N,
            readers: 0,
            writer: false,
            draining: false,
        });
        *source = None;
        Ok(h)
    }
    pub fn acquire(&self, h: &ScopedHandle32, mode: Mode) -> Result<Lease, Error> {
        let mut s = lock(&self.state)?;
        if !s.open {
            return Err(Error::Closed);
        }
        let i = s.index(h)?;
        if s.active >= s.cap {
            return Err(Error::LoanCap);
        }
        let slot = s.slots[i].as_mut().ok_or(Error::Authority)?;
        if slot.draining {
            return Err(Error::Draining);
        }
        if slot.writer || (mode == Mode::Write && slot.readers != 0) {
            return Err(Error::Conflict);
        }
        if mode == Mode::Write {
            slot.writer = true
        } else {
            slot.readers += 1
        }
        s.active += 1;
        Ok(Lease {
            state: self.state.clone(),
            index: i,
            handle: h.clone(),
            mode,
        })
    }
    /// Host-only lexical scope. The body cannot move or forget the owned lease.
    /// Unwinding drops the lease; aborting panics/process termination do not run Drop.
    pub fn with_loan<R>(
        &self,
        h: &ScopedHandle32,
        mode: Mode,
        body: impl for<'a> FnOnce(LoanView<'a>) -> R,
    ) -> Result<R, Error> {
        let mut lease = self.acquire(h, mode)?;
        Ok(body(LoanView { lease: &mut lease }))
    }
    pub fn destroy(&self, h: &ScopedHandle32) -> Result<(), Error> {
        let mut s = lock(&self.state)?;
        if !s.open {
            return Err(Error::Closed);
        }
        let i = s.index(h)?;
        let slot = s.slots[i].as_mut().ok_or(Error::Authority)?;
        if slot.draining {
            return Err(Error::Draining);
        }
        slot.draining = true;
        s.settle(i)
    }
    pub fn stop(&self) -> Result<(), Error> {
        lock(&self.state)?.stop()
    }
    pub fn slab_backing_capacity_bytes(&self) -> Result<usize, Error> {
        lock(&self.state)?
            .slab
            .aggregate_backing_capacity_bytes()
            .ok_or(Error::Slab(SlabError::BudgetExceeded))
    }
    /// Includes draining slots until their final loan settles and slab free succeeds.
    /// Logical payload bytes are not RSS or allocator backing capacity.
    pub fn memory_usage(&self) -> Result<MemoryUsage, Error> {
        let s = lock(&self.state)?;
        let (mut live, mut retiring) = (0usize, 0usize);
        for slot in s.slots.iter().flatten() {
            let counter = if slot.draining {
                &mut retiring
            } else {
                &mut live
            };
            *counter = counter
                .checked_add(slot.extent)
                .ok_or(Error::Slab(SlabError::BudgetExceeded))?;
        }
        let charged = live
            .checked_add(retiring)
            .ok_or(Error::Slab(SlabError::BudgetExceeded))?;
        let backing = s
            .slab
            .aggregate_backing_capacity_bytes()
            .ok_or(Error::Slab(SlabError::BudgetExceeded))?;
        Ok(MemoryUsage {
            open: s.open,
            live_payload_bytes: live,
            retiring_payload_bytes: retiring,
            charged_payload_bytes: charged,
            slab_backing_capacity_bytes: backing,
            active_loans: s.active,
        })
    }
    pub fn counts(&self) -> Result<(bool, usize, usize), Error> {
        let s = lock(&self.state)?;
        Ok((s.open, s.slab.stats().live_objects, s.active))
    }
}
impl Drop for TemporalHeap {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
impl Lease {
    pub fn read(&self, offset: usize) -> Result<u8, Error> {
        let s = lock(&self.state)?;
        let slot = s.slots[self.index].as_ref().ok_or(Error::Authority)?;
        if offset >= slot.extent {
            return Err(Error::Bounds);
        }
        let r = s.slab.resolve_scoped_handle(&self.handle)?;
        Ok(s.slab.bytes(r, slot.extent)?[offset])
    }
    pub fn write(&mut self, offset: usize, value: u8) -> Result<(), Error> {
        if self.mode != Mode::Write {
            return Err(Error::Authority);
        }
        let mut s = lock(&self.state)?;
        let extent = s.slots[self.index].as_ref().ok_or(Error::Authority)?.extent;
        if offset >= extent {
            return Err(Error::Bounds);
        }
        let r = s.slab.resolve_scoped_handle(&self.handle)?;
        s.slab.bytes_mut(r, extent)?[offset] = value;
        Ok(())
    }
}
/// Restricted lexical view, deliberately not an owned Lease or raw pointer.
pub struct LoanView<'a> {
    lease: &'a mut Lease,
}
impl LoanView<'_> {
    pub fn read(&self, offset: usize) -> Result<u8, Error> {
        self.lease.read(offset)
    }
    pub fn write(&mut self, offset: usize, value: u8) -> Result<(), Error> {
        self.lease.write(offset, value)
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Ok(mut s) = lock(&self.state) {
            let slot = s.slots[self.index].as_mut().expect("pinned slot");
            if self.mode == Mode::Write {
                slot.writer = false
            } else {
                slot.readers -= 1
            }
            s.active -= 1;
            if s.settle(self.index).is_err() {
                s.open = false;
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    fn heap() -> TemporalHeap {
        let mut c = Config::new(65536, 65536);
        c.commit_granule = 4096;
        c.handle_capacity = 2;
        c.handle_generation_bits = 2;
        TemporalHeap::new(c, 2, 2).unwrap()
    }
    #[test]
    fn authority_and_relocation() {
        let a = heap();
        let b = heap();
        let x = a.allocate(1).unwrap();
        let y = b.allocate(1).unwrap();
        assert_eq!(x.word(), y.word());
        assert!(a.acquire(&y, Mode::Read).is_err());
        let mut w = a.acquire(&x, Mode::Write).unwrap();
        w.write(0, 42).unwrap();
        assert_eq!(w.write(1, 1), Err(Error::Bounds));
        assert!(a.acquire(&x, Mode::Read).is_err());
        let z = a.allocate(8192).unwrap();
        assert_eq!(w.read(0).unwrap(), 42);
        drop(w);
        let r = a.acquire(&x, Mode::Read).unwrap();
        a.destroy(&x).unwrap();
        assert!(a.acquire(&x, Mode::Read).is_err());
        assert_eq!(r.read(0).unwrap(), 42);
        drop(r);
        a.destroy(&z).unwrap();
        let n = a.allocate(1).unwrap();
        assert!(a.acquire(&x, Mode::Read).is_err());
        let r = a.acquire(&n, Mode::Read).unwrap();
        assert_eq!(r.read(0).unwrap(), 0);
        drop(a);
        assert_eq!(r.read(0).unwrap(), 0);
    }
    #[test]
    fn lexical_cleanup_normal_and_unwind() {
        use std::panic::{AssertUnwindSafe, catch_unwind};
        for i in 0..128u8 {
            let h = heap();
            let a = h.allocate(4).unwrap();
            let b = h.allocate(4).unwrap();
            assert_eq!(
                h.with_loan(&a, Mode::Write, |mut v| {
                    v.write(0, i).unwrap();
                    7
                })
                .unwrap(),
                7
            );
            assert_eq!(h.counts().unwrap(), (true, 2, 0));
            assert_eq!(h.with_loan(&a, Mode::Read, |v| v.read(0)).unwrap(), Ok(i));
            let result = catch_unwind(AssertUnwindSafe(|| {
                h.with_loan(&a, Mode::Write, |v| {
                    assert!(
                        h.with_loan(&a, Mode::Read, |_| panic!("conflict admitted"))
                            .is_err()
                    );
                    assert_eq!(h.counts().unwrap(), (true, 2, 1));
                    h.with_loan(&b, Mode::Read, |w| {
                        h.stop().unwrap();
                        assert_eq!(h.counts().unwrap(), (false, 2, 2));
                        assert_eq!(v.read(0).unwrap(), i);
                        assert_eq!(w.read(0).unwrap(), 0);
                        std::panic::panic_any(i);
                    })
                    .unwrap();
                })
                .unwrap();
            }));
            assert_eq!(result.unwrap_err().downcast::<u8>().map(|x| *x).unwrap(), i);
            assert_eq!(h.counts().unwrap(), (false, 0, 0));
        }
        println!("TEMPORAL_LEXICAL_CLEANUP_PASS nested_stop_unwind=128");
    }
    #[test]
    fn aggregate_peak_retains_pinned_owner_until_last_release() {
        // The exact metadata size is target-dependent. Probe an unconstrained
        // run for a deterministic final capacity, then give it just enough
        // room for initial allocation and a first small root.
        let mut c = Config::new(65536, 65536);
        c.commit_granule = 4096;
        c.handle_capacity = 4;
        let probe = TemporalHeap::new_with_aggregate_peak_budget(c, 4, 4, 65536).unwrap();
        let initial = probe.slab_backing_capacity_bytes().unwrap();
        let _root = probe.allocate(16).unwrap();
        let current = probe.slab_backing_capacity_bytes().unwrap();
        probe.stop().unwrap();
        let h = TemporalHeap::new_with_aggregate_peak_budget(c, 4, 4, initial + current).unwrap();
        let x = h.allocate(16).unwrap();
        let mut w = h.acquire(&x, Mode::Write).unwrap();
        w.write(0, 77).unwrap();
        drop(w);
        let first = h.acquire(&x, Mode::Read).unwrap();
        let second = h.acquire(&x, Mode::Read).unwrap();
        for _ in 0..16 {
            assert!(matches!(
                h.allocate(8192),
                Err(Error::Slab(SlabError::BudgetExceeded))
            ));
            assert_eq!(h.slab_backing_capacity_bytes().unwrap(), current);
            assert_eq!(h.counts().unwrap(), (true, 1, 2));
            assert_eq!(first.read(0).unwrap(), 77);
        }
        h.stop().unwrap();
        assert!(matches!(h.allocate(1), Err(Error::Closed)));
        assert_eq!(h.slab_backing_capacity_bytes().unwrap(), current);
        drop(first);
        assert_eq!(h.slab_backing_capacity_bytes().unwrap(), current);
        assert_eq!(second.read(0).unwrap(), 77);
        drop(second);
        assert_eq!(h.slab_backing_capacity_bytes().unwrap(), 0);
        assert_eq!(h.counts().unwrap(), (false, 0, 0));
    }
    #[test]
    fn nested_loan_admission_and_retirement_matrix() {
        use std::panic::{AssertUnwindSafe, catch_unwind};
        let (mut cases, mut denied, mut unwound) = (0, 0, 0);
        for cap in 1..=3 {
            for same in [false, true] {
                for outer in [Mode::Read, Mode::Write] {
                    for inner in [Mode::Read, Mode::Write] {
                        for action in 0..3 {
                            for unwind in [false, true] {
                                let mut c = Config::new(65536, 65536);
                                c.commit_granule = 4096;
                                c.handle_capacity = 2;
                                c.handle_generation_bits = 2;
                                let h = TemporalHeap::new(c, 2, cap).unwrap();
                                let a = h.allocate(4).unwrap();
                                let b = h.allocate(4).unwrap();
                                let target = if same { &a } else { &b };
                                let admit = cap >= 2
                                    && (!same || (outer == Mode::Read && inner == Mode::Read));
                                let outcome = catch_unwind(AssertUnwindSafe(|| {
                                    h.with_loan(&a, outer, |mut x| {
                                        if outer == Mode::Write {
                                            x.write(0, 19).unwrap();
                                        }
                                        let nested = h.with_loan(target, inner, |mut y| {
                                            assert!(admit);
                                            if inner == Mode::Write {
                                                y.write(0, 23).unwrap();
                                            }
                                            match action {
                                                1 => h.destroy(target).unwrap(),
                                                2 => h.stop().unwrap(),
                                                _ => {}
                                            }
                                            // STOP immediately reclaims the unpinned other
                                            // object when both active leases name a. Both
                                            // lease identities must still remain live.
                                            let pinned_objects =
                                                if action == 2 && same { 1 } else { 2 };
                                            assert_eq!(
                                                h.counts().unwrap(),
                                                (action != 2, pinned_objects, 2)
                                            );
                                            assert_eq!(
                                                x.read(0).unwrap(),
                                                if outer == Mode::Write { 19 } else { 0 }
                                            );
                                            assert_eq!(
                                                y.read(0).unwrap(),
                                                if inner == Mode::Write { 23 } else { 0 }
                                            );
                                            if unwind {
                                                std::panic::panic_any(123u32);
                                            }
                                            42
                                        });
                                        if !admit {
                                            assert_eq!(
                                                nested,
                                                Err(if cap == 1 {
                                                    Error::LoanCap
                                                } else {
                                                    Error::Conflict
                                                })
                                            );
                                            assert_eq!(h.counts().unwrap(), (true, 2, 1));
                                            0
                                        } else {
                                            nested.unwrap()
                                        }
                                    })
                                    .unwrap()
                                }));
                                if !admit {
                                    assert_eq!(outcome.unwrap(), 0);
                                    denied += 1;
                                } else if unwind {
                                    assert_eq!(
                                        *outcome.unwrap_err().downcast::<u32>().unwrap(),
                                        123
                                    );
                                    unwound += 1;
                                } else {
                                    assert_eq!(outcome.unwrap(), 42);
                                }
                                let live = if admit && action == 2 {
                                    0
                                } else if admit && action == 1 {
                                    1
                                } else {
                                    2
                                };
                                assert_eq!(h.counts().unwrap(), (!(admit && action == 2), live, 0));
                                if admit && action != 0 {
                                    assert!(h.acquire(target, Mode::Read).is_err());
                                }
                                if !(admit && (action == 2 || (action == 1 && same))) {
                                    assert_eq!(
                                        h.with_loan(&a, Mode::Read, |x| x.read(0))
                                            .unwrap()
                                            .unwrap(),
                                        if outer == Mode::Write { 19 } else { 0 }
                                    );
                                }
                                h.stop().unwrap();
                                assert_eq!(h.counts().unwrap(), (false, 0, 0));
                                cases += 1;
                            }
                        }
                    }
                }
            }
        }
        assert_eq!((cases, denied, unwound), (144, 84, 30));
        println!("TEMPORAL_NATIVE_MATRIX_PASS cases=144 denied=84 unwind=30");
    }

    #[test]
    fn promote_bytes_transaction() {
        let mut cases = 0;
        for v in 0..64u8 {
            let h = heap();
            let mut input = Some([v; 16]);
            let a = h.promote_bytes(&mut input).unwrap();
            assert!(input.is_none());
            assert!(matches!(h.promote_bytes(&mut input), Err(Error::Authority)));
            let peer = h.allocate(16).unwrap();
            let mut denied = Some([v ^ 255; 16]);
            assert!(matches!(
                h.promote_bytes(&mut denied),
                Err(Error::Slab(SlabError::HandleTableFull))
            ));
            assert_eq!(denied, Some([v ^ 255; 16]));
            assert_eq!(h.counts().unwrap(), (true, 2, 0));
            let r = h.acquire(&a, Mode::Read).unwrap();
            for i in 0..16 {
                assert_eq!(r.read(i).unwrap(), v);
            }
            h.destroy(&peer).unwrap();
            let b = h.promote_bytes(&mut denied).unwrap();
            assert!(denied.is_none());
            h.stop().unwrap();
            assert_eq!(h.counts().unwrap(), (false, 1, 1));
            assert!(h.acquire(&b, Mode::Read).is_err());
            assert_eq!(r.read(15).unwrap(), v);
            let mut closed = Some([v; 16]);
            assert!(matches!(h.promote_bytes(&mut closed), Err(Error::Closed)));
            assert_eq!(closed, Some([v; 16]));
            drop(r);
            assert_eq!(h.counts().unwrap(), (false, 0, 0));
            cases += 1;
        }
        let mut c = Config::new(65536, 65536);
        c.commit_granule = 4096;
        c.handle_capacity = 4;
        let probe = TemporalHeap::new_with_aggregate_peak_budget(c, 4, 4, 65536).unwrap();
        let initial = probe.slab_backing_capacity_bytes().unwrap();
        let _ = probe.allocate(16).unwrap();
        let current = probe.slab_backing_capacity_bytes().unwrap();
        probe.stop().unwrap();
        let h = TemporalHeap::new_with_aggregate_peak_budget(c, 4, 4, initial + current).unwrap();
        let mut input = Some([77u8; 16]);
        let a = h.promote_bytes(&mut input).unwrap();
        let r = h.acquire(&a, Mode::Read).unwrap();
        let mut big = Some([91u8; 8192]);
        for _ in 0..16 {
            assert!(matches!(
                h.promote_bytes(&mut big),
                Err(Error::Slab(SlabError::BudgetExceeded))
            ));
            assert_eq!(big, Some([91u8; 8192]));
            assert_eq!(h.slab_backing_capacity_bytes().unwrap(), current);
            assert_eq!(h.counts().unwrap(), (true, 1, 1));
            assert_eq!(r.read(0).unwrap(), 77);
        }
        let mut empty = Some([]);
        assert!(matches!(
            h.promote_bytes(&mut empty),
            Err(Error::Slab(SlabError::InvalidSize))
        ));
        assert_eq!(empty, Some([]));
        h.stop().unwrap();
        drop(r);
        assert_eq!(h.counts().unwrap(), (false, 0, 0));
        assert_eq!(cases, 64);
        println!(
            "PROMOTE_BYTES_PASS success_retry=64 full_denials=64 closed_denials=64 budget_denials=16 empty_denial=1"
        );
    }

    #[test]
    fn promotion_stop_and_competing_sources() {
        use std::sync::Barrier;
        for v in 0..64u8 {
            let h = heap();
            let peer = h.allocate(4).unwrap();
            let mut w = h.acquire(&peer, Mode::Write).unwrap();
            w.write(0, v).unwrap();
            drop(w);
            let pinned = h.acquire(&peer, Mode::Read).unwrap();
            let start = Barrier::new(3);
            let (a, b) = std::thread::scope(|s| {
                let a = s.spawn(|| {
                    let mut src = Some([v; 16]);
                    start.wait();
                    let result = h.promote_bytes(&mut src);
                    (result, src)
                });
                let b = s.spawn(|| {
                    let mut src = Some([v ^ 255; 16]);
                    start.wait();
                    let result = h.promote_bytes(&mut src);
                    (result, src)
                });
                start.wait();
                (a.join().unwrap(), b.join().unwrap())
            });
            let (winner, value) = match (a, b) {
                ((Ok(handle), None), (Err(Error::Slab(SlabError::HandleTableFull)), Some(src))) => {
                    assert_eq!(src, [v ^ 255; 16]);
                    (handle, v)
                }
                ((Err(Error::Slab(SlabError::HandleTableFull)), Some(src)), (Ok(handle), None)) => {
                    assert_eq!(src, [v; 16]);
                    (handle, v ^ 255)
                }
                _ => panic!("not exactly one publication"),
            };
            let r = h.acquire(&winner, Mode::Read).unwrap();
            for i in 0..16 {
                assert_eq!(r.read(i).unwrap(), value);
            }
            drop(r);
            h.destroy(&winner).unwrap();
            let start = Barrier::new(3);
            let (result, src) = std::thread::scope(|s| {
                let p = s.spawn(|| {
                    let mut src = Some([v; 16]);
                    start.wait();
                    let r = h.promote_bytes(&mut src);
                    (r, src)
                });
                let stop = s.spawn(|| {
                    start.wait();
                    h.stop().unwrap()
                });
                start.wait();
                let result = p.join().unwrap();
                stop.join().unwrap();
                result
            });
            match (result, src) {
                (Ok(handle), None) => assert!(h.acquire(&handle, Mode::Read).is_err()),
                (Err(Error::Closed), Some(src)) => assert_eq!(src, [v; 16]),
                _ => panic!("invalid STOP/promotion settlement"),
            }
            assert_eq!(h.counts().unwrap(), (false, 1, 1));
            assert_eq!(pinned.read(0).unwrap(), v);
            drop(pinned);
            assert_eq!(h.counts().unwrap(), (false, 0, 0));
        }
        println!("PROMOTION_RACE_PASS competing=64 stop=64");
    }
    #[test]
    fn promotion_injected_post_copy_rollback() {
        for v in 0..64u8 {
            let h = heap();
            let peer = h.allocate(16).unwrap();
            let mut w = h.acquire(&peer, Mode::Write).unwrap();
            w.write(0, v).unwrap();
            drop(w);
            let r = h.acquire(&peer, Mode::Read).unwrap();
            let mut src = Some([v ^ 255; 16]);
            assert!(matches!(
                h.promote_bytes_impl::<16, true>(&mut src),
                Err(Error::Slab(SlabError::InvalidRef))
            ));
            assert_eq!(src, Some([v ^ 255; 16]));
            assert_eq!(h.counts().unwrap(), (true, 1, 1));
            assert_eq!(r.read(0).unwrap(), v);
            let dst = h.promote_bytes(&mut src).unwrap();
            assert!(src.is_none());
            let read = h.acquire(&dst, Mode::Read).unwrap();
            for i in 0..16 {
                assert_eq!(read.read(i).unwrap(), v ^ 255);
            }
            drop(read);
            drop(r);
            h.stop().unwrap();
            assert_eq!(h.counts().unwrap(), (false, 0, 0));
        }
        println!("PROMOTION_ROLLBACK_PASS post_copy=64 retry=64");
    }
    #[test]
    fn concurrent_stop() {
        for _ in 0..100 {
            let h = heap();
            let x = h.allocate(1).unwrap();
            let _y = h.allocate(1).unwrap();
            let mut w = h.acquire(&x, Mode::Write).unwrap();
            w.write(0, 9).unwrap();
            drop(w);
            let pinned = Barrier::new(3);
            let stopped = Barrier::new(3);
            let first = Barrier::new(2);
            let last = Barrier::new(2);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    let r = h.acquire(&x, Mode::Read).unwrap();
                    pinned.wait();
                    stopped.wait();
                    assert_eq!(r.read(0).unwrap(), 9);
                    drop(r);
                    first.wait();
                });
                scope.spawn(|| {
                    let r = h.acquire(&x, Mode::Read).unwrap();
                    pinned.wait();
                    stopped.wait();
                    assert_eq!(r.read(0).unwrap(), 9);
                    last.wait();
                    drop(r);
                });
                pinned.wait();
                assert!(h.acquire(&x, Mode::Write).is_err());
                h.stop().unwrap();
                assert_eq!(h.counts().unwrap(), (false, 1, 2));
                stopped.wait();
                first.wait();
                assert_eq!(h.counts().unwrap(), (false, 1, 1));
                last.wait();
            });
            assert_eq!(h.counts().unwrap(), (false, 0, 0));
            assert!(h.acquire(&x, Mode::Read).is_err());
        }
        println!("RUST_TEMPORAL_PASS dual_reader_stop=100");
    }
    #[test]
    fn pinned_payload_charge_peer_release_order() {
        for n in 1..=64usize {
            for reverse in [false, true] {
                let mut c = Config::new(65536, 65536);
                c.commit_granule = 4096;
                c.handle_capacity = 3;
                let h = TemporalHeap::new(c, 3, 3).unwrap();
                let a = h.allocate(n).unwrap();
                let b = h.allocate(n + 1).unwrap();
                let _peer = h.allocate(n + 2).unwrap();
                let r1 = h.acquire(&a, Mode::Read).unwrap();
                let r2 = h.acquire(&a, Mode::Read).unwrap();
                let mut w = h.acquire(&b, Mode::Write).unwrap();
                w.write(0, 42).unwrap();
                let snapshot = || {
                    let m = h.memory_usage().unwrap();
                    (
                        m.open,
                        m.live_payload_bytes,
                        m.retiring_payload_bytes,
                        m.charged_payload_bytes,
                        m.active_loans,
                    )
                };
                assert_eq!(snapshot(), (true, 3 * n + 3, 0, 3 * n + 3, 3));
                h.destroy(&a).unwrap();
                assert_eq!(snapshot(), (true, 2 * n + 3, n, 3 * n + 3, 3));
                h.stop().unwrap();
                assert_eq!(snapshot(), (false, 0, 2 * n + 1, 2 * n + 1, 3));
                assert!(h.acquire(&b, Mode::Read).is_err());
                assert_eq!(snapshot(), (false, 0, 2 * n + 1, 2 * n + 1, 3));
                if reverse {
                    assert_eq!(w.read(0).unwrap(), 42);
                    drop(w);
                    assert_eq!(snapshot(), (false, 0, n, n, 2));
                    drop(r2);
                    assert_eq!(snapshot(), (false, 0, n, n, 1));
                    drop(r1);
                } else {
                    drop(r1);
                    assert_eq!(snapshot(), (false, 0, 2 * n + 1, 2 * n + 1, 2));
                    assert_eq!(r2.read(0).unwrap(), 0);
                    drop(r2);
                    assert_eq!(snapshot(), (false, 0, n + 1, n + 1, 1));
                    assert_eq!(w.read(0).unwrap(), 42);
                    drop(w);
                }
                assert_eq!(snapshot(), (false, 0, 0, 0, 0));
            }
        }
        println!("PINNED_PAYLOAD_CHARGE_PASS cases=128");
    }
}
