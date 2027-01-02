//! Host placement and heap lifecycle only. No guest execution or sandbox.
//! Host owns the broker. Recheck placement for every operation, including resume.
//! Actor IDs are opaque host handles. Never deserialize these from guest data.
use crate::actor_slab_heap::{Config, ScopedHandle32};
use crate::actor_slab_temporal_heap::{Error, LoanView, Mode, TemporalHeap};
use crate::receive_admission_v1::{
    Admission, Error as RunError, Invocation, Kind, Mode as RunMode, Turn, Wait,
};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dispatch {
    Shared,
    Isolated,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    Trusted,
    Untrusted,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Actor(u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Tenant(u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    Direct(Dispatch),
    Hosted(Tenant),
}

fn fresh() -> Result<u64, Error> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let mut current = NEXT.load(Ordering::Relaxed);
    loop {
        let next = current.checked_add(1).ok_or(Error::Closed)?;
        match NEXT.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(id) => return Ok(id),
            Err(actual) => current = actual,
        }
    }
}
struct Domain {
    remaining: usize,
    live: bool,
}
struct Entry {
    gate: Option<Box<Gate>>,
    placement: Placement,
    heap: TemporalHeap,
    cap: usize,
    live: bool,
}
pub struct Broker {
    remaining: usize,
    actors: BTreeMap<Actor, Entry>,
    tenants: BTreeMap<Tenant, Domain>,
}
impl Broker {
    /// Budget counts slab peak reservations. Host records and loan tables are separate.
    pub fn new(slab_budget: usize) -> Self {
        Self {
            remaining: slab_budget,
            actors: BTreeMap::new(),
            tenants: BTreeMap::new(),
        }
    }
    pub fn tenant(&mut self, budget: usize) -> Result<Tenant, Error> {
        let t = Tenant(fresh()?);
        self.tenants.insert(
            t,
            Domain {
                remaining: budget,
                live: true,
            },
        );
        Ok(t)
    }
    /// Host supplies authenticated trust. Until qualified confinement is wired,
    /// even hosted untrusted requests fail closed.
    pub fn spawn(
        &mut self,
        trust: Trust,
        placement: Placement,
        config: Config,
        slots: usize,
        loans: usize,
        cap: usize,
    ) -> Result<Actor, Error> {
        if trust != Trust::Trusted {
            return Err(Error::Authority);
        }
        let tenant = match placement {
            Placement::Direct(_) => None,
            Placement::Hosted(t) => Some(
                self.tenants
                    .get_mut(&t)
                    .filter(|d| d.live)
                    .ok_or(Error::Authority)?,
            ),
        };
        if cap == 0 || cap > self.remaining || tenant.as_ref().is_some_and(|d| cap > d.remaining) {
            return Err(Error::Bounds);
        }
        let id = Actor(fresh()?);
        let heap = TemporalHeap::new_with_aggregate_peak_budget(config, slots, loans, cap)?;
        if let Some(d) = tenant {
            d.remaining -= cap
        }
        self.remaining -= cap;
        self.actors.insert(
            id,
            Entry {
                gate: None,
                placement,
                heap,
                cap,
                live: true,
            },
        );
        Ok(id)
    }
    fn active(&self, a: Actor) -> Result<&Entry, Error> {
        let e = self
            .actors
            .get(&a)
            .filter(|e| e.live)
            .ok_or(Error::Closed)?;
        if let Placement::Hosted(t) = e.placement {
            self.tenants
                .get(&t)
                .filter(|d| d.live)
                .ok_or(Error::Authority)?;
        }
        Ok(e)
    }
    pub fn placement(&self, a: Actor) -> Result<Placement, Error> {
        Ok(self.active(a)?.placement)
    }
    pub fn allocate(&self, a: Actor, n: usize) -> Result<ScopedHandle32, Error> {
        self.active(a)?.heap.allocate(n)
    }
    pub fn with_loan<R>(
        &self,
        a: Actor,
        h: &ScopedHandle32,
        mode: Mode,
        body: impl for<'a> FnOnce(LoanView<'a>) -> R,
    ) -> Result<R, Error> {
        self.active(a)?.heap.with_loan(h, mode, body)
    }
    pub fn destroy(&self, a: Actor, h: &ScopedHandle32) -> Result<(), Error> {
        self.active(a)?.heap.destroy(h)
    }
    /// Exclusive access waits for scoped loans. Failed stops retain the charge.
    pub fn retire(&mut self, a: Actor) -> Result<(), Error> {
        let e = self.actors.get_mut(&a).ok_or(Error::Closed)?;
        e.live = false;
        if let Some(gate) = e.gate.as_mut() {
            gate.stop()?;
        }
        e.heap.stop()?;
        if let Placement::Hosted(t) = e.placement {
            self.tenants.get_mut(&t).ok_or(Error::Authority)?.remaining += e.cap;
        }
        self.remaining += e.cap;
        self.actors.remove(&a);
        Ok(())
    }
    pub fn revoke(&mut self, t: Tenant) -> Result<(), Error> {
        self.tenants.get_mut(&t).ok_or(Error::Authority)?.live = false;
        let ids: Vec<_> = self
            .actors
            .iter()
            .filter(|(_, e)| e.placement == Placement::Hosted(t))
            .map(|(&id, _)| id)
            .collect();
        let mut failure = None;
        for a in ids {
            if let Err(err) = self.retire(a) {
                failure = Some(err)
            }
        }
        if let Some(err) = failure {
            return Err(err);
        }
        self.tenants.remove(&t);
        Ok(())
    }
}

/// Host-only capability. Never accept ticket fields from a guest. A grant is
/// minted once per fresh actor and never valid in a different broker.
#[derive(Clone, Copy, Debug)]
pub struct Grant {
    actor: Actor,
    nonce: u64,
}
struct Gate {
    nonce: u64,
    ledger: Admission<16>,
    outstanding: [Option<(Invocation, Option<Turn>)>; 16],
}
impl Gate {
    fn stop(&mut self) -> Result<(), Error> {
        self.ledger.fence();
        for t in self.outstanding.iter().flatten() {
            self.ledger.cancel(t.0).map_err(|_| Error::Authority)?;
        }
        if !self.ledger.checkpoint_ready() {
            return Err(Error::Draining);
        }
        Ok(())
    }
}
impl Broker {
    /// Called by the trusted host after spawn. Dispatch and concurrency are independent.
    pub fn attach(
        &mut self,
        a: Actor,
        mode: RunMode,
        data: usize,
        methods: usize,
    ) -> Result<Grant, Error> {
        self.active(a)?;
        let e = self.actors.get_mut(&a).ok_or(Error::Closed)?;
        if e.gate.is_some() {
            return Err(Error::Authority);
        }
        let nonce = fresh()?;
        let ledger = Admission::new(a.0, nonce, mode, data, methods).map_err(|_| Error::Bounds)?;
        e.gate = Some(Box::new(Gate {
            nonce,
            ledger,
            outstanding: [None; 16],
        }));
        Ok(Grant { actor: a, nonce })
    }
    // Drain calls remain available after revocation. They cannot start guest work.
    fn drain_gate(&mut self, g: Grant) -> Result<&mut Gate, RunError> {
        self.actors
            .get_mut(&g.actor)
            .and_then(|e| e.gate.as_deref_mut())
            .filter(|gate| gate.nonce == g.nonce)
            .ok_or(RunError::Stale)
    }
    fn live_gate(&mut self, g: Grant) -> Result<&mut Gate, RunError> {
        self.active(g.actor).map_err(|_| RunError::Fenced)?;
        self.drain_gate(g)
    }
    pub fn enqueue(&mut self, g: Grant, k: Kind) -> Result<Invocation, RunError> {
        let gate = self.live_gate(g)?;
        let slot = gate
            .outstanding
            .iter_mut()
            .find(|s| s.is_none())
            .ok_or(RunError::Capacity)?;
        let t = gate.ledger.admit(k)?;
        *slot = Some((t, None));
        Ok(t)
    }
    pub fn begin(&mut self, g: Grant, t: Invocation) -> Result<Turn, RunError> {
        self.live_gate(g)?.ledger.begin(t)
    }
    pub fn park(&mut self, g: Grant, t: Turn) -> Result<Wait, RunError> {
        self.live_gate(g)?.ledger.prepare_wait(t)
    }
    pub fn wake(&mut self, g: Grant, w: Wait) -> Result<(), RunError> {
        self.live_gate(g)?.ledger.wake(w)
    }
    pub fn returned_parked(&mut self, g: Grant, t: Turn) -> Result<(), RunError> {
        self.drain_gate(g)?.ledger.confirm_park_returned(t)
    }
    pub fn returned(&mut self, g: Grant, t: Turn) -> Result<(), RunError> {
        self.drain_gate(g)?.ledger.finish_turn(t)
    }
    pub fn cancel(&mut self, g: Grant, t: Invocation) -> Result<(), RunError> {
        self.drain_gate(g)?.ledger.cancel(t)
    }
    pub fn cleanup(&mut self, g: Grant, t: Invocation) -> Result<Turn, RunError> {
        let gate = self.drain_gate(g)?;
        let slot = gate
            .outstanding
            .iter_mut()
            .flatten()
            .find(|s| s.0 == t)
            .ok_or(RunError::Stale)?;
        let turn = gate.ledger.begin_cleanup(t)?;
        slot.1 = Some(turn);
        Ok(turn)
    }
    /// Only the authenticated host may report physical return and cleanup success.
    pub fn cleaned(&mut self, g: Grant, id: Invocation, t: Turn, ok: bool) -> Result<(), RunError> {
        let gate = self.drain_gate(g)?;
        let slot = gate
            .outstanding
            .iter_mut()
            .find(|s| **s == Some((id, Some(t))))
            .ok_or(RunError::Stale)?;

        gate.ledger.finish_cleanup(t, ok)?;
        if ok {
            *slot = None;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const CAP: usize = 1 << 20;
    fn spawn(b: &mut Broker, p: Placement, trust: Trust) -> Result<Actor, Error> {
        let mut c = Config::new(65536, 65536);
        c.commit_granule = 4096;
        c.handle_capacity = 2;
        c.handle_generation_bits = 2;
        b.spawn(trust, p, c, 2, 2, CAP)
    }
    #[test]
    fn placement_and_retirement() {
        let mut b = Broker::new(4 * CAP);
        let shared = Placement::Direct(Dispatch::Shared);
        let isolated = Placement::Direct(Dispatch::Isolated);
        for p in [shared, isolated] {
            assert_eq!(spawn(&mut b, p, Trust::Untrusted), Err(Error::Authority));
        }
        let a = spawn(&mut b, shared, Trust::Trusted).unwrap();
        let x = spawn(&mut b, isolated, Trust::Trusted).unwrap();
        assert!(b.tenants.is_empty());
        let t = b.tenant(CAP).unwrap();
        let p = Placement::Hosted(t);
        assert_eq!(spawn(&mut b, p, Trust::Untrusted), Err(Error::Authority));
        let y = spawn(&mut b, p, Trust::Trusted).unwrap();
        assert_eq!(spawn(&mut b, p, Trust::Trusted), Err(Error::Bounds));
        let u = b.tenant(CAP).unwrap();
        let z = spawn(&mut b, Placement::Hosted(u), Trust::Trusted).unwrap();
        assert_eq!(spawn(&mut b, shared, Trust::Trusted), Err(Error::Bounds));
        let h = b.allocate(a, 8).unwrap();
        for other in [x, y, z] {
            let local = b.allocate(other, 8).unwrap();
            assert_eq!(local.word(), h.word());
            assert!(b.with_loan(other, &h, Mode::Read, |_| ()).is_err());
        }
        b.revoke(t).unwrap();
        assert!(b.allocate(y, 1).is_err());
        assert_eq!(spawn(&mut b, p, Trust::Trusted), Err(Error::Authority));
        for other in [a, x, z] {
            assert!(b.placement(other).is_ok())
        }
        b.retire(a).unwrap();
        assert!(b.retire(a).is_err());
        let next = spawn(&mut b, shared, Trust::Trusted).unwrap();
        b.allocate(next, 8).unwrap();
        assert!(b.with_loan(next, &h, Mode::Read, |_| ()).is_err());
        b.retire(next).unwrap();
        b.revoke(u).unwrap();
        b.retire(x).unwrap();
        assert_eq!(b.remaining, 4 * CAP);
    }

    #[test]
    fn revocation_drains_siblings_without_releasing_running_heap() {
        let mut b = Broker::new(3 * CAP);
        let t = b.tenant(2 * CAP).unwrap();
        let a = spawn(&mut b, Placement::Hosted(t), Trust::Trusted).unwrap();
        let sibling = spawn(&mut b, Placement::Hosted(t), Trust::Trusted).unwrap();
        let direct = spawn(
            &mut b,
            Placement::Direct(Dispatch::Isolated),
            Trust::Trusted,
        )
        .unwrap();
        let g = b.attach(a, RunMode::Concurrent, 3, 0).unwrap();
        let d = b.attach(direct, RunMode::Serial, 1, 0).unwrap();
        assert!(b.attach(a, RunMode::Concurrent, 1, 0).is_err());
        let first = b.enqueue(g, Kind::Data).unwrap();
        let second = b.enqueue(g, Kind::Data).unwrap();
        let queued = b.enqueue(g, Kind::Data).unwrap();
        assert!(b.begin(d, first).is_err());
        let turn = b.begin(g, first).unwrap();
        let parking = b.begin(g, second).unwrap();
        let w = b.park(g, parking).unwrap();
        b.wake(g, w).unwrap();
        assert!(b.wake(g, w).is_err());
        assert_eq!(b.revoke(t), Err(Error::Draining));
        assert!(!b.actors.contains_key(&sibling));
        assert_eq!(b.remaining, CAP);
        assert!(b.enqueue(g, Kind::Data).is_err());
        assert!(b.begin(g, queued).is_err());
        assert!(b.wake(g, w).is_err());
        assert!(b.cleanup(g, first).is_err());
        b.returned_parked(g, parking).unwrap();
        assert!(b.begin(g, second).is_err());
        b.returned(g, turn).unwrap();
        let cleanup = b.cleanup(g, first).unwrap();
        assert!(b.cleaned(g, second, cleanup, true).is_err());
        b.cleaned(g, first, cleanup, true).unwrap();
        assert!(b.cleaned(g, first, cleanup, true).is_err());
        for id in [second, queued] {
            let c = b.cleanup(g, id).unwrap();
            b.cleaned(g, id, c, true).unwrap();
        }
        b.revoke(t).unwrap();
        assert_eq!(b.remaining, 2 * CAP);
        assert!(b.enqueue(g, Kind::Data).is_err());
        assert!(b.enqueue(d, Kind::Data).is_ok());
    }
    #[test]
    fn serial_wait_retains_slot_and_failed_cleanup_retains_budget() {
        let mut b = Broker::new(CAP);
        let a = spawn(&mut b, Placement::Direct(Dispatch::Shared), Trust::Trusted).unwrap();
        let g = b.attach(a, RunMode::Serial, 1, 0).unwrap();
        let id = b.enqueue(g, Kind::Data).unwrap();
        let t = b.begin(g, id).unwrap();
        let w = b.park(g, t).unwrap();
        b.returned_parked(g, t).unwrap();
        assert!(b.enqueue(g, Kind::Data).is_err());
        b.wake(g, w).unwrap();
        let resumed = b.begin(g, id).unwrap();
        assert!(b.returned(g, t).is_err());
        b.returned(g, resumed).unwrap();
        let c = b.cleanup(g, id).unwrap();
        b.cleaned(g, id, c, false).unwrap();
        assert!(b.retire(a).is_err());
        assert_eq!(b.remaining, 0);
    }
}
