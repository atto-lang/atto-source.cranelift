//! HOST_ONLY exclusive multi-pool registry. No scheduler or guest authority.
//! Owned work keeps the state alive; abandoned work quarantines the slot and
//! retains logical debt. No callback executes under the registry mutex.
#[cfg(feature = "loom")]
use loom::sync::{Mutex, MutexGuard};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
#[cfg(not(feature = "loom"))]
use std::sync::{Mutex, MutexGuard};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Bounds,
    Closed,
    Full,
    Foreign,
    Obligation,
    Stage,
    Poisoned,
    Allocation,
    Exhausted,
}
#[derive(Clone, Debug)]
pub struct PoolToken {
    identity: Arc<()>,
    index: usize,
}
#[derive(Clone, Debug)]
pub struct Handler {
    identity: Arc<()>,
    id: u64,
}
#[derive(Clone, Debug)]
pub struct PhysicalTicket {
    identity: Arc<()>,
    index: usize,
    serial: u64,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum PhysicalPhase {
    Free,
    Live,
    Cancelled,
    Quarantine,
}
struct PhysicalSlot {
    serial: u64,
    phase: PhysicalPhase,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhysicalSnapshot {
    pub capacity: usize,
    pub available: usize,
    pub exhausted: usize,
    pub live: usize,
    pub cancelled: usize,
    pub quarantine: usize,
    pub failed: bool,
}
#[derive(Debug, PartialEq, Eq)]
pub struct PoolSnapshot {
    pub capacity: usize,
    pub available: usize,
    pub leased: usize,
    pub quarantined: usize,
    pub storage_bytes: usize,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub closed: bool,
    pub retired: bool,
    pub reserved_bytes: usize,
    pub pools: Vec<PoolSnapshot>,
    pub handlers: usize,
    pub work: usize,
    pub io_bytes: usize,
}
struct Pool {
    capacity: usize,
    extent: usize,
    free: Vec<Vec<u8>>,
    leased: usize,
    quarantined: usize,
    released: bool,
}
struct State {
    pools: Vec<Pool>,
    handlers: Vec<u64>,
    serial: u64,
    reserved: usize,
    work: usize,
    io_bytes: usize,
    closed: bool,
    retired: bool,
    physical: Vec<PhysicalSlot>,
    physical_failed: bool,
}
struct Inner {
    identity: Arc<()>,
    max_pools: usize,
    max_storage: usize,
    obligations: usize,
    io_limit: usize,
    state: Mutex<State>,
}
impl Inner {
    fn lock(&self) -> Result<MutexGuard<'_, State>, Error> {
        self.state.lock().map_err(|_| Error::Poisoned)
    }
}
pub struct Registry {
    inner: Arc<Inner>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Ready,
    Callback,
    Settled,
}
#[must_use]
pub struct Work {
    inner: Arc<Inner>,
    pool: usize,
    buffer: Option<Vec<u8>>,
    phase: Phase,
    cancelled: bool,
    outcome: Option<std::thread::Result<()>>,
}
impl Registry {
    pub fn new(
        max_pools: usize,
        max_storage: usize,
        obligations: usize,
        io_limit: usize,
    ) -> Result<Self, Error> {
        Self::new_with_physical_capacity(max_pools, max_storage, obligations, io_limit, 0)
    }
    pub fn new_with_physical_capacity(
        max_pools: usize,
        max_storage: usize,
        obligations: usize,
        io_limit: usize,
        physical_capacity: usize,
    ) -> Result<Self, Error> {
        if !(1..=4096).contains(&max_pools)
            || max_storage == 0
            || !(1..=4096).contains(&obligations)
            || physical_capacity > 4096
        {
            return Err(Error::Bounds);
        }
        let mut physical = Vec::new();
        physical
            .try_reserve_exact(physical_capacity)
            .map_err(|_| Error::Allocation)?;
        physical.resize_with(physical_capacity, || PhysicalSlot {
            serial: 0,
            phase: PhysicalPhase::Free,
        });
        let mut pools = Vec::new();
        pools
            .try_reserve_exact(max_pools)
            .map_err(|_| Error::Allocation)?;
        let mut handlers = Vec::new();
        handlers
            .try_reserve_exact(obligations)
            .map_err(|_| Error::Allocation)?;
        Ok(Self {
            inner: Arc::new(Inner {
                identity: Arc::new(()),
                max_pools,
                max_storage,
                obligations,
                io_limit,
                state: Mutex::new(State {
                    pools,
                    handlers,
                    serial: 0,
                    reserved: 0,
                    work: 0,
                    io_bytes: 0,
                    closed: false,
                    retired: false,
                    physical,
                    physical_failed: false,
                }),
            }),
        })
    }
    pub fn register(&self, slots: usize, extent: usize) -> Result<PoolToken, Error> {
        let mut s = self.inner.lock()?;
        if s.closed {
            return Err(Error::Closed);
        }
        if s.pools.len() == self.inner.max_pools {
            return Err(Error::Full);
        }
        if !(1..=4096).contains(&slots)
            || extent == 0
            || extent > (self.inner.max_storage - s.reserved) / slots
        {
            return Err(Error::Bounds);
        }
        let mut free = Vec::new();
        free.try_reserve_exact(slots)
            .map_err(|_| Error::Allocation)?;
        for _ in 0..slots {
            let mut b = Vec::new();
            b.try_reserve_exact(extent).map_err(|_| Error::Allocation)?;
            b.resize(extent, 0);
            free.push(b);
        }
        let index = s.pools.len();
        s.pools.push(Pool {
            capacity: slots,
            extent,
            free,
            leased: 0,
            quarantined: 0,
            released: false,
        });
        s.reserved += slots * extent;
        Ok(PoolToken {
            identity: self.inner.identity.clone(),
            index,
        })
    }
    pub fn begin_handler(&self) -> Result<Handler, Error> {
        let mut s = self.inner.lock()?;
        if s.closed {
            return Err(Error::Closed);
        }
        if s.handlers.len() + s.work == self.inner.obligations {
            return Err(Error::Full);
        }
        let id = s.serial.checked_add(1).ok_or(Error::Exhausted)?;
        s.serial = id;
        s.handlers.push(id);
        Ok(Handler {
            identity: self.inner.identity.clone(),
            id,
        })
    }
    pub fn finish_handler(&self, h: &Handler) -> Result<(), Error> {
        if !Arc::ptr_eq(&h.identity, &self.inner.identity) {
            return Err(Error::Foreign);
        }
        let mut s = self.inner.lock()?;
        let i = s
            .handlers
            .iter()
            .position(|id| *id == h.id)
            .ok_or(Error::Obligation)?;
        s.handlers.swap_remove(i);
        Ok(())
    }
    pub fn launch(&self, p: &PoolToken, h: &Handler) -> Result<Work, Error> {
        let mut s = self.inner.lock()?;
        if s.closed {
            return Err(Error::Closed);
        }
        if !Arc::ptr_eq(&p.identity, &self.inner.identity)
            || !Arc::ptr_eq(&h.identity, &self.inner.identity)
        {
            return Err(Error::Foreign);
        }
        if !s.handlers.contains(&h.id) {
            return Err(Error::Obligation);
        }
        if s.handlers.len() + s.work == self.inner.obligations {
            return Err(Error::Full);
        }
        let pool = s.pools.get(p.index).ok_or(Error::Foreign)?;
        let extent = pool.extent;
        if extent > self.inner.io_limit - s.io_bytes {
            return Err(Error::Full);
        }
        let pool = &mut s.pools[p.index];
        let buffer = pool.free.pop().ok_or(Error::Full)?;
        pool.leased += 1;
        s.work += 1;
        s.io_bytes += extent;
        Ok(Work {
            inner: self.inner.clone(),
            pool: p.index,
            buffer: Some(buffer),
            phase: Phase::Ready,
            cancelled: false,
            outcome: None,
        })
    }
    /// Trusted host operation: enroll before publishing an external driver.
    /// Only a join/non-start observer may settle. No implicit Drop refund.
    pub fn enroll_physical(&self) -> Result<Option<PhysicalTicket>, Error> {
        let mut s = self.inner.lock()?;
        if s.closed || s.physical_failed {
            return Ok(None);
        }
        let Some((index, slot)) = s
            .physical
            .iter_mut()
            .enumerate()
            .find(|(_, x)| x.phase == PhysicalPhase::Free && x.serial != u64::MAX)
        else {
            return Ok(None);
        };
        slot.serial += 1;
        slot.phase = PhysicalPhase::Live;
        Ok(Some(PhysicalTicket {
            identity: self.inner.identity.clone(),
            index,
            serial: slot.serial,
        }))
    }
    fn exact_physical<'a>(
        &self,
        s: &'a mut State,
        t: &PhysicalTicket,
    ) -> Option<&'a mut PhysicalSlot> {
        if !Arc::ptr_eq(&self.inner.identity, &t.identity) {
            return None;
        }
        s.physical
            .get_mut(t.index)
            .filter(|slot| slot.serial == t.serial)
    }
    pub fn cancel_physical(&self, t: &PhysicalTicket) -> Result<bool, Error> {
        let mut s = self.inner.lock()?;
        if s.physical_failed {
            return Ok(false);
        }
        let Some(slot) = self.exact_physical(&mut s, t) else {
            return Ok(false);
        };
        if slot.phase != PhysicalPhase::Live {
            return Ok(false);
        }
        slot.phase = PhysicalPhase::Cancelled;
        Ok(true)
    }
    pub fn settle_physical(&self, t: &PhysicalTicket) -> Result<bool, Error> {
        let mut s = self.inner.lock()?;
        if s.physical_failed {
            return Ok(false);
        }
        let Some(slot) = self.exact_physical(&mut s, t) else {
            return Ok(false);
        };
        if !matches!(slot.phase, PhysicalPhase::Live | PhysicalPhase::Cancelled) {
            return Ok(false);
        }
        slot.phase = PhysicalPhase::Free;
        Ok(true)
    }
    pub fn quarantine_physical(&self, t: &PhysicalTicket) -> Result<bool, Error> {
        let mut s = self.inner.lock()?;
        let Some(slot) = self.exact_physical(&mut s, t) else {
            return Ok(false);
        };
        if !matches!(slot.phase, PhysicalPhase::Live | PhysicalPhase::Cancelled) {
            return Ok(false);
        }
        slot.phase = PhysicalPhase::Quarantine;
        s.physical_failed = true;
        Ok(true)
    }
    pub fn physical_snapshot(&self) -> Result<PhysicalSnapshot, Error> {
        let s = self.inner.lock()?;
        let mut out = PhysicalSnapshot {
            capacity: s.physical.len(),
            available: 0,
            exhausted: 0,
            live: 0,
            cancelled: 0,
            quarantine: 0,
            failed: s.physical_failed,
        };
        for slot in &s.physical {
            match slot.phase {
                PhysicalPhase::Free if slot.serial == u64::MAX => out.exhausted += 1,
                PhysicalPhase::Free => out.available += 1,
                PhysicalPhase::Live => out.live += 1,
                PhysicalPhase::Cancelled => out.cancelled += 1,
                PhysicalPhase::Quarantine => out.quarantine += 1,
            }
        }
        Ok(out)
    }
    pub fn close(&self) -> Result<bool, Error> {
        let mut s = self.inner.lock()?;
        let changed = !s.closed;
        s.closed = true;
        Ok(changed)
    }
    pub fn try_retire(&self) -> Result<bool, Error> {
        let mut s = self.inner.lock()?;
        if !s.closed {
            return Ok(false);
        }
        if s.retired {
            return Ok(true);
        }
        let mut clean = true;
        for p in &mut s.pools {
            if p.leased == 0 && p.quarantined == 0 {
                p.free.clear();
                p.released = true
            } else {
                clean = false
            }
        }
        if !clean
            || s.work != 0
            || s.io_bytes != 0
            || !s.handlers.is_empty()
            || s.physical_failed
            || s.physical.iter().any(|x| x.phase != PhysicalPhase::Free)
        {
            return Ok(false);
        }
        s.retired = true;
        Ok(true)
    }
    pub fn snapshot(&self) -> Result<Snapshot, Error> {
        let s = self.inner.lock()?;
        Ok(Snapshot {
            closed: s.closed,
            retired: s.retired,
            reserved_bytes: s.reserved,
            handlers: s.handlers.len(),
            work: s.work,
            io_bytes: s.io_bytes,
            pools: s
                .pools
                .iter()
                .map(|p| PoolSnapshot {
                    capacity: p.capacity,
                    available: if p.released { p.capacity } else { p.free.len() },
                    leased: p.leased,
                    quarantined: p.quarantined,
                    storage_bytes: if p.released {
                        0
                    } else {
                        (p.capacity - p.quarantined) * p.extent
                    },
                })
                .collect(),
        })
    }
}
impl Work {
    // Intent only; the physical operation and callback must still settle.
    pub fn request_cancel(&mut self) -> Result<bool, Error> {
        if self.phase != Phase::Ready {
            return Err(Error::Stage);
        }
        let changed = !self.cancelled;
        self.cancelled = true;
        Ok(changed)
    }
    pub fn run(&mut self, operation: impl FnOnce(&mut [u8])) -> Result<(), Error> {
        if self.phase != Phase::Ready {
            return Err(Error::Stage);
        }
        let buffer = self.buffer.as_mut().ok_or(Error::Stage)?;
        self.outcome = Some(catch_unwind(AssertUnwindSafe(|| operation(buffer))));
        self.phase = Phase::Callback;
        Ok(())
    }
    pub fn settle(
        &mut self,
        callback: impl FnOnce(&mut [u8], &std::thread::Result<()>),
    ) -> Result<std::thread::Result<()>, Error> {
        if self.phase != Phase::Callback {
            return Err(Error::Stage);
        }
        // If settlement itself fails, the phase is terminal and Drop retains debt.
        self.phase = Phase::Settled;
        let buffer = self.buffer.as_mut().ok_or(Error::Stage)?;
        let outcome = self.outcome.as_ref().ok_or(Error::Stage)?;
        let result = catch_unwind(AssertUnwindSafe(|| callback(buffer, outcome)));
        // A captured worker panic may own user-defined Drop code. Keep
        // physical storage and logical credit until that destruction returns.
        // Never run the destructor under the registry mutex. If it unwinds,
        // the Settled phase prevents retry and Drop quarantines the lease.
        drop(self.outcome.take());
        buffer.fill(0);
        let mut s = self.inner.lock()?;
        let p = &mut s.pools[self.pool];
        let extent = p.extent;
        p.free.push(self.buffer.take().ok_or(Error::Stage)?);
        p.leased -= 1;
        s.work -= 1;
        s.io_bytes -= extent;
        drop(s);
        Ok(result)
    }
}
impl Drop for Work {
    fn drop(&mut self) {
        if let Some(buffer) = self.buffer.take() {
            // Actual storage is dropped before quarantine is visible. Never
            // refund a logical obligation for an abandoned operation.
            drop(buffer);
            if let Ok(mut s) = self.inner.lock() {
                let p = &mut s.pools[self.pool];
                p.leased -= 1;
                p.quarantined += 1;
            }
        }
    }
}

#[cfg(all(test, not(feature = "loom")))]
mod tests {
    use super::*;
    use std::sync::{Barrier, mpsc};
    use std::thread;
    use std::time::Duration;
    const WAIT: Duration = Duration::from_secs(5);
    fn make() -> Registry {
        Registry::new(3, 24, 8, 16).unwrap()
    }
    fn finish(w: &mut Work) {
        w.run(|b| b[0] = 42).unwrap();
        w.settle(|b, o| {
            assert!(o.is_ok());
            assert_eq!(b[0], 42)
        })
        .unwrap()
        .unwrap();
    }
    #[test]
    fn callback_retirement_and_identity() {
        let mut cases = 0;
        for mode in 0..16 {
            for _ in 0..4 {
                let r = make();
                let peer = make();
                let p = r.register(1, 8).unwrap();
                let q = r.register(1, 8).unwrap();
                r.register(1, 8).unwrap();
                let h = r.begin_handler().unwrap();
                let ph = peer.begin_handler().unwrap();
                let foreign = peer.register(1, 8).unwrap();
                assert!(matches!(r.launch(&foreign, &h), Err(Error::Foreign)));
                assert!(matches!(r.launch(&p, &ph), Err(Error::Foreign)));
                assert!(matches!(r.register(1, 1), Err(Error::Full)));
                let mut work = [r.launch(&p, &h).unwrap(), r.launch(&q, &h).unwrap()];
                assert!(!r.try_retire().unwrap());
                assert!(r.close().unwrap());
                assert!(!r.close().unwrap());
                assert!(matches!(r.begin_handler(), Err(Error::Closed)));
                assert!(matches!(r.launch(&p, &h), Err(Error::Closed)));
                assert!(matches!(r.register(1, 1), Err(Error::Closed)));
                assert!(work[(mode >> 3) & 1].request_cancel().unwrap());
                assert!(!work[(mode >> 3) & 1].request_cancel().unwrap());
                assert!(!r.try_retire().unwrap());
                assert_eq!(
                    r.snapshot()
                        .unwrap()
                        .pools
                        .iter()
                        .map(|p| p.storage_bytes)
                        .collect::<Vec<_>>(),
                    [8, 8, 0]
                );
                for i in if mode & 1 == 0 { [0, 1] } else { [1, 0] } {
                    let w = &mut work[i];
                    w.run(|b| b[0] = 17 + i as u8).unwrap();
                    let (entered, seen) = mpsc::channel();
                    let (release, hold) = mpsc::channel();
                    thread::scope(|scope| {
                        let task = scope.spawn(move || {
                            w.settle(|b, o| {
                                entered.send(()).unwrap();
                                hold.recv_timeout(WAIT).unwrap();
                                assert!(o.is_ok());
                                assert_eq!(b[0], 17 + i as u8);
                                if mode & (2 << i) != 0 {
                                    panic!("callback fault")
                                }
                            })
                        });
                        seen.recv_timeout(WAIT).unwrap();
                        assert!(!r.try_retire().unwrap());
                        let s = r.snapshot().unwrap();
                        assert_eq!(s.pools[i].leased, 1);
                        assert!(s.io_bytes >= 8);
                        release.send(()).unwrap();
                        let outcome = task.join().unwrap().unwrap();
                        assert_eq!(outcome.is_err(), mode & (2 << i) != 0);
                        if let Err(e) = outcome {
                            assert_eq!(e.downcast_ref::<&str>(), Some(&"callback fault"));
                        }
                    });
                    assert!(matches!(work[i].settle(|_, _| {}), Err(Error::Stage)));
                }
                assert!(!r.try_retire().unwrap());
                let s = r.snapshot().unwrap();
                assert_eq!(s.io_bytes, 0);
                assert!(s.pools.iter().all(|p| p.storage_bytes == 0));
                r.finish_handler(&h).unwrap();
                assert!(r.try_retire().unwrap() && r.try_retire().unwrap());
                assert!(!peer.snapshot().unwrap().retired);
                peer.finish_handler(&ph).unwrap();
                peer.close().unwrap();
                assert!(peer.try_retire().unwrap());
                cases += 1;
            }
        }
        assert_eq!(cases, 64);
        println!("RUST_MULTIPOOL_PASS cases=64 completions=128");
    }
    #[test]
    fn concurrent_close_and_admission() {
        for _ in 0..128 {
            let r = Registry::new(2, 16, 4, 8).unwrap();
            let p = r.register(1, 8).unwrap();
            let h = r.begin_handler().unwrap();
            let gate = Barrier::new(3);
            let (reg, mut work) = thread::scope(|s| {
                let a = s.spawn(|| {
                    gate.wait();
                    r.register(1, 8)
                });
                let b = s.spawn(|| {
                    gate.wait();
                    r.launch(&p, &h)
                });
                let c = s.spawn(|| {
                    gate.wait();
                    r.close()
                });
                let a = a.join().unwrap();
                let b = b.join().unwrap();
                assert!(c.join().unwrap().unwrap());
                (a, b)
            });
            assert!(reg.is_ok() || matches!(reg, Err(Error::Closed)));
            assert!(work.is_ok() || matches!(work, Err(Error::Closed)));
            assert_eq!(
                r.snapshot().unwrap().pools.len(),
                1 + usize::from(reg.is_ok())
            );
            assert!(!r.try_retire().unwrap());
            if let Ok(w) = &mut work {
                finish(w)
            }
            r.finish_handler(&h).unwrap();
            assert!(r.try_retire().unwrap());
        }
        println!("RUST_MULTIPOOL_RACE_PASS cases=128");
    }
    #[test]
    fn bounds_abandonment_lifetime_and_worker_unwind() {
        let r = make();
        assert!(matches!(r.register(2, 13), Err(Error::Bounds)));
        assert_eq!(r.snapshot().unwrap().reserved_bytes, 0);
        r.register(2, 12).unwrap();
        r.close().unwrap();
        assert!(r.try_retire().unwrap());
        let (mut work, stale) = {
            let r = make();
            let p = r.register(1, 8).unwrap();
            let h = r.begin_handler().unwrap();
            let w = r.launch(&p, &h).unwrap();
            r.finish_handler(&h).unwrap();
            r.close().unwrap();
            (w, p)
        };
        finish(&mut work);
        let r = make();
        let p = r.register(1, 8).unwrap();
        let h = r.begin_handler().unwrap();
        assert!(matches!(r.launch(&stale, &h), Err(Error::Foreign)));
        let mut w = r.launch(&p, &h).unwrap();
        w.run(|_| panic!("worker fault")).unwrap();
        w.settle(|_, o| {
            assert_eq!(
                o.as_ref().unwrap_err().downcast_ref::<&str>(),
                Some(&"worker fault")
            )
        })
        .unwrap()
        .unwrap();
        drop(r.launch(&p, &h).unwrap());
        r.finish_handler(&h).unwrap();
        r.close().unwrap();
        assert!(!r.try_retire().unwrap());
        let s = r.snapshot().unwrap();
        assert_eq!((s.work, s.io_bytes, s.pools[0].quarantined), (1, 8, 1));
        println!("RUST_MULTIPOOL_CONTROL_PASS lifetime=1 abandoned=1 worker_unwind=1");
    }

    #[test]
    fn worker_payload_destruction_precedes_retirement() {
        struct Payload {
            registry: Registry,
            observed: mpsc::Sender<(bool, Snapshot)>,
        }
        impl Drop for Payload {
            fn drop(&mut self) {
                let retired = self.registry.try_retire().unwrap();
                self.observed
                    .send((retired, self.registry.snapshot().unwrap()))
                    .unwrap();
            }
        }
        let r = make();
        let p = r.register(1, 8).unwrap();
        let h = r.begin_handler().unwrap();
        let mut w = r.launch(&p, &h).unwrap();
        r.finish_handler(&h).unwrap();
        r.close().unwrap();
        let (send, recv) = mpsc::channel();
        let payload = Payload {
            registry: Registry {
                inner: r.inner.clone(),
            },
            observed: send,
        };
        w.run(|_| std::panic::panic_any(payload)).unwrap();
        w.settle(|_, outcome| assert!(outcome.is_err()))
            .unwrap()
            .unwrap();
        let (retired, s) = recv.recv_timeout(WAIT).unwrap();
        assert!(!retired && !s.retired);
        assert_eq!(
            (
                s.work,
                s.io_bytes,
                s.pools[0].leased,
                s.pools[0].storage_bytes
            ),
            (1, 8, 1, 8)
        );
        assert!(r.try_retire().unwrap());

        struct PanickingDrop;
        impl Drop for PanickingDrop {
            fn drop(&mut self) {
                panic!("payload destructor fault")
            }
        }
        let r = make();
        let p = r.register(1, 8).unwrap();
        let h = r.begin_handler().unwrap();
        let mut w = r.launch(&p, &h).unwrap();
        r.finish_handler(&h).unwrap();
        r.close().unwrap();
        w.run(|_| std::panic::panic_any(PanickingDrop)).unwrap();
        let failure = catch_unwind(AssertUnwindSafe(|| {
            w.settle(|_, outcome| assert!(outcome.is_err()))
        }));
        assert!(failure.is_err());
        assert!(!r.try_retire().unwrap());
        assert!(matches!(w.settle(|_, _| {}), Err(Error::Stage)));
        drop(w);
        let s = r.snapshot().unwrap();
        assert_eq!((s.work, s.io_bytes, s.pools[0].quarantined), (1, 8, 1));
        assert!(!r.try_retire().unwrap());
        println!("RUST_SETTLEMENT_TAIL_PASS reentrant=1 destructor_unwind=1");
    }
}
