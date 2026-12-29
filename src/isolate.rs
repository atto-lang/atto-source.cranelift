//! Tenant admission for the experimental native Cranelift host.
//! This is NOT machine-code sandboxing and does not admit untrusted guests.
//! Untrusted JIT requires independently proven isolation, quotas and interruption.
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Phase {
    Created,
    Running,
    Quiescing,
    Stopped,
}

#[derive(Clone)]
pub struct IsolateHandle {
    tenant: String,
    generation: u64,
    authority: Arc<()>,
}
/// Canonical opaque tenant-generation identity. Legacy IsolateHandle is
/// retained for source compatibility, not proof of untrusted native isolation.
pub type TenantVMHandle = IsolateHandle;

#[derive(Clone)]
pub struct ActorTicket {
    isolate: IsolateHandle,
    id: u64,
    epoch: u64,
    settled: Arc<AtomicBool>,
}
/// Read-only completion of the exact STOP request. An old receipt stays
/// bound to its original incarnation even after its numeric ID is reused.
pub struct ActorStopReceipt(Arc<AtomicBool>);

impl ActorStopReceipt {
    pub fn is_settled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SupervisorTerminalNotice {
    pub child_id: u64,
    pub child_epoch: u64,
}

struct SupervisorTerminalReservation {
    parent: (u64, u64),
    settled: Arc<AtomicBool>,
}

pub struct ResourcePin {
    isolate: IsolateHandle,
    actor: ActorTicket,
    id: u64,
    authority: Arc<()>,
}
pub struct Snapshot {
    pub phase: Phase,
    pub generation: u64,
    pub actors: usize,
    pub active_pins: usize,
    pub active_guest_calls: usize,
    pub scalar_state: i64,
}
/// Coherent trusted-host accounting, not a physical-retirement receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShutdownDebt {
    pub phase: Phase,
    pub generation: u64,
    pub actors: usize,
    pub stopping_actors: usize,
    pub pending_pins: usize,
    pub ready_pins: usize,
    pub claimed_pins: usize,
    pub active_guest_calls: usize,
    pub pending_terminals: usize,
    pub ready_terminals: usize,
}
impl ShutdownDebt {
    pub fn can_complete(&self) -> bool {
        self.phase == Phase::Quiescing
            && self.actors == 0
            && self.pending_pins == 0
            && self.ready_pins == 0
            && self.claimed_pins == 0
            && self.active_guest_calls == 0
            && self.pending_terminals == 0
            && self.ready_terminals == 0
    }
}
struct ActorState {
    epoch: u64,
    settled: Arc<AtomicBool>,
    pins: usize,
    stopping: bool,
}
#[derive(Clone, Copy)]
enum PinPhase {
    Pending,
    Ready(i64),
    Claimed,
}
struct PinState {
    actor_id: u64,
    actor_epoch: u64,
    authority: Arc<()>,
    phase: PinPhase,
}
struct Tenant {
    phase: Phase,
    generation: u64,
    authority: Arc<()>,
    max_actors: usize,
    max_pins: usize,
    next_actor_epoch: u64,
    next_pin: u64,
    actors: HashMap<u64, ActorState>,
    supervisor_terminals: HashMap<(u64, u64), SupervisorTerminalReservation>,
    pins: HashMap<u64, PinState>,
    scalar_state: i64,
    active_guest_calls: usize,
    guest_turn: Arc<Mutex<()>>,
}
struct Inner {
    max_tenants: usize,
    next_generation: u64,
    tenants: HashMap<String, Tenant>,
}
impl Inner {
    fn check(&self, h: &IsolateHandle) -> Result<&Tenant, &'static str> {
        let s = self.tenants.get(&h.tenant).ok_or("stale isolate")?;
        if s.generation != h.generation || !Arc::ptr_eq(&s.authority, &h.authority) {
            return Err("foreign or stale isolate");
        }
        Ok(s)
    }
    fn check_mut(&mut self, h: &IsolateHandle) -> Result<&mut Tenant, &'static str> {
        let s = self.tenants.get_mut(&h.tenant).ok_or("stale isolate")?;
        if s.generation != h.generation || !Arc::ptr_eq(&s.authority, &h.authority) {
            return Err("foreign or stale isolate");
        }
        Ok(s)
    }
}
fn check_actor<'a>(s: &'a Tenant, h: &ActorTicket) -> Result<&'a ActorState, &'static str> {
    if s.generation != h.isolate.generation || !Arc::ptr_eq(&s.authority, &h.isolate.authority) {
        return Err("foreign actor");
    }
    let actor = s.actors.get(&h.id).ok_or("stale actor")?;
    if actor.epoch != h.epoch || !Arc::ptr_eq(&actor.settled, &h.settled) {
        return Err("stale actor incarnation");
    }
    Ok(actor)
}
impl Tenant {
    fn shutdown_debt(&self) -> ShutdownDebt {
        let mut debt = ShutdownDebt {
            phase: self.phase,
            generation: self.generation,
            actors: self.actors.len(),
            stopping_actors: self.actors.values().filter(|a| a.stopping).count(),
            pending_pins: 0,
            ready_pins: 0,
            claimed_pins: 0,
            active_guest_calls: self.active_guest_calls,
            pending_terminals: 0,
            ready_terminals: 0,
        };
        for pin in self.pins.values() {
            match pin.phase {
                PinPhase::Pending => debt.pending_pins += 1,
                PinPhase::Ready(_) => debt.ready_pins += 1,
                PinPhase::Claimed => debt.claimed_pins += 1,
            }
        }
        for terminal in self.supervisor_terminals.values() {
            if terminal.settled.load(Ordering::Acquire) {
                debt.ready_terminals += 1;
            } else {
                debt.pending_terminals += 1;
            }
        }
        debt
    }

    fn check_pin(
        &mut self,
        actor: &ActorTicket,
        pin: &ResourcePin,
    ) -> Result<&mut PinState, &'static str> {
        check_actor(self, actor)?;
        if !Arc::ptr_eq(&pin.isolate.authority, &self.authority)
            || !Arc::ptr_eq(&pin.actor.settled, &actor.settled)
        {
            return Err("foreign pin");
        }
        let state = self.pins.get_mut(&pin.id).ok_or("stale pin")?;
        if state.actor_id != actor.id
            || state.actor_epoch != actor.epoch
            || !Arc::ptr_eq(&state.authority, &pin.authority)
        {
            return Err("foreign pin");
        }
        Ok(state)
    }

    fn release_pin(
        &mut self,
        actor: &ActorTicket,
        pin: &ResourcePin,
        claimed: bool,
    ) -> Result<(), &'static str> {
        let state = self.check_pin(actor, pin)?;
        if matches!(state.phase, PinPhase::Claimed) != claimed {
            return Err("pin belongs to a different physical owner");
        }
        self.pins.remove(&pin.id);
        let entry = self.actors.get_mut(&actor.id).expect("validated actor");
        entry.pins -= 1;
        if entry.stopping && entry.pins == 0 {
            self.finish_actor(actor.id);
        }
        Ok(())
    }

    fn check_supervisor_drained(&self, actor: &ActorTicket) -> Result<(), &'static str> {
        let owner = (actor.id, actor.epoch);
        if self
            .supervisor_terminals
            .values()
            .any(|entry| entry.parent == owner)
        {
            return Err("supervisor has outstanding child terminals");
        }
        Ok(())
    }

    fn finish_actor(&mut self, id: u64) {
        let actor = self.actors.remove(&id).expect("validated actor");
        actor.settled.store(true, Ordering::Release);
    }
}

pub struct OresVM {
    inner: Mutex<Inner>,
}
impl OresVM {
    pub fn new(max_tenants: usize) -> Result<Self, &'static str> {
        if max_tenants == 0 || max_tenants > 1024 {
            return Err("tenant budget");
        }
        Ok(Self {
            inner: Mutex::new(Inner {
                max_tenants,
                next_generation: 1,
                tenants: HashMap::new(),
            }),
        })
    }
    /// Canonical spelling for TRUSTED scalar-JIT tenant admission only.
    /// Does not change the native guest's security boundary.
    pub fn create_tenant_vm(
        &self,
        tenant: &str,
        max_actors: usize,
        max_pins: usize,
    ) -> Result<TenantVMHandle, &'static str> {
        self.create_isolate(tenant, max_actors, max_pins)
    }

    pub fn create_isolate(
        &self,
        tenant: &str,
        max_actors: usize,
        max_pins: usize,
    ) -> Result<IsolateHandle, &'static str> {
        // Match the shared tenant ID grammar. A dot-only ID is not a
        // namespace or filesystem component authority, even for this trusted
        // in-process scalar-JIT host.
        if tenant.is_empty()
            || tenant == "."
            || tenant == ".."
            || tenant.len() > 128
            || !tenant
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
            || max_actors == 0
            || max_actors > 65536
            || max_pins == 0
            || max_pins > 65536
        {
            return Err("invalid tenant config");
        }
        let mut g = self.inner.lock().map_err(|_| "poisoned host")?;
        if g.tenants.contains_key(tenant) {
            return Err("duplicate tenant");
        }
        if g.tenants.len() >= g.max_tenants {
            return Err("tenant limit");
        }
        let generation = g.next_generation;
        g.next_generation = g
            .next_generation
            .checked_add(1)
            .ok_or("generation exhausted")?;
        let authority = Arc::new(());
        g.tenants.insert(
            tenant.to_owned(),
            Tenant {
                phase: Phase::Created,
                generation,
                authority: authority.clone(),
                max_actors,
                max_pins,
                next_actor_epoch: 1,
                next_pin: 1,
                actors: HashMap::new(),
                supervisor_terminals: HashMap::new(),
                pins: HashMap::new(),
                scalar_state: 0,
                active_guest_calls: 0,
                guest_turn: Arc::new(Mutex::new(())),
            },
        );
        Ok(IsolateHandle {
            tenant: tenant.to_owned(),
            generation,
            authority,
        })
    }
    pub fn start(&self, h: &IsolateHandle) -> Result<(), &'static str> {
        let mut g = self.inner.lock().map_err(|_| "poisoned host")?;
        let s = g.check_mut(h)?;
        if s.phase != Phase::Created {
            return Err("invalid start phase");
        }
        s.phase = Phase::Running;
        Ok(())
    }
    pub fn register_actor(&self, h: &IsolateHandle, id: u64) -> Result<ActorTicket, &'static str> {
        let mut g = self.inner.lock().map_err(|_| "poisoned host")?;
        Self::register_in_tenant(g.check_mut(h)?, h, id)
    }

    /// Reserve terminal capacity at child admission. The reservation remains
    /// charged across physical retirement and numeric ID reuse until redeemed.
    pub fn register_supervised_actor(
        &self,
        h: &IsolateHandle,
        parent: &ActorTicket,
        id: u64,
    ) -> Result<ActorTicket, &'static str> {
        let mut g = self.inner.lock().map_err(|_| "poisoned host")?;
        let s = g.check_mut(h)?;
        if check_actor(s, parent)?.stopping || s.supervisor_terminals.len() >= s.max_actors {
            return Err("supervisor terminal admission denied");
        }
        s.supervisor_terminals
            .try_reserve(1)
            .map_err(|_| "supervisor terminal allocation failed")?;
        let child = Self::register_in_tenant(s, h, id)?;
        s.supervisor_terminals.insert(
            (child.id, child.epoch),
            SupervisorTerminalReservation {
                parent: (parent.id, parent.epoch),
                settled: Arc::clone(&child.settled),
            },
        );
        Ok(child)
    }

    /// Trusted CONTROL redemption. Physical retirement makes the reserved
    /// record ready under the VM gate. The exact live parent takes it once.
    pub fn take_supervisor_terminal(
        &self,
        h: &IsolateHandle,
        parent: &ActorTicket,
    ) -> Result<Option<SupervisorTerminalNotice>, &'static str> {
        let mut g = self.inner.lock().map_err(|_| "poisoned host")?;
        let s = g.check_mut(h)?;
        check_actor(s, parent)?;
        let owner = (parent.id, parent.epoch);
        let ready = s.supervisor_terminals.iter().find_map(|(&child, entry)| {
            (entry.parent == owner && entry.settled.load(Ordering::Acquire)).then_some(child)
        });
        Ok(ready.map(|(child_id, child_epoch)| {
            s.supervisor_terminals.remove(&(child_id, child_epoch));
            SupervisorTerminalNotice {
                child_id,
                child_epoch,
            }
        }))
    }

    fn register_in_tenant(
        s: &mut Tenant,
        h: &IsolateHandle,
        id: u64,
    ) -> Result<ActorTicket, &'static str> {
        if s.phase != Phase::Running
            || id == 0
            || s.actors.contains_key(&id)
            || s.actors.len() >= s.max_actors
        {
            return Err("actor admission denied");
        }
        let epoch = s.next_actor_epoch;
        s.next_actor_epoch = s
            .next_actor_epoch
            .checked_add(1)
            .ok_or("actor epochs exhausted")?;
        let settled = Arc::new(AtomicBool::new(false));
        s.actors.insert(
            id,
            ActorState {
                epoch,
                settled: Arc::clone(&settled),
                pins: 0,
                stopping: false,
            },
        );
        Ok(ActorTicket {
            isolate: h.clone(),
            id,
            epoch,
            settled,
        })
    }
    pub fn pin_operation(
        &self,
        h: &IsolateHandle,
        actor: &ActorTicket,
    ) -> Result<ResourcePin, &'static str> {
        let mut g = self.inner.lock().map_err(|_| "poisoned host")?;
        let s = g.check_mut(h)?;
        let entry = check_actor(s, actor)?;
        if s.phase != Phase::Running || entry.stopping || s.pins.len() >= s.max_pins {
            return Err("pin denied");
        }
        let id = s.next_pin;
        s.next_pin = s.next_pin.checked_add(1).ok_or("pin ids exhausted")?;
        let authority = Arc::new(());
        s.pins.insert(
            id,
            PinState {
                actor_id: actor.id,
                actor_epoch: actor.epoch,
                authority: authority.clone(),
                phase: PinPhase::Pending,
            },
        );
        s.actors.get_mut(&actor.id).expect("validated actor").pins += 1;
        Ok(ResourcePin {
            isolate: h.clone(),
            actor: actor.clone(),
            id,
            authority,
        })
    }
    // The trusted native adapter calls this ONLY after physical callback retirement.
    pub fn retire_operation(
        &self,
        h: &IsolateHandle,
        actor: &ActorTicket,
        pin: &ResourcePin,
    ) -> Result<(), &'static str> {
        let mut g = self.inner.lock().map_err(|_| "poisoned host")?;
        let s = g.check_mut(h)?;
        s.release_pin(actor, pin, false)
    }

    /// Publish one scalar wait outcome after the operation can hand off the
    /// pin. A physical owner that still needs access retains its own pin.
    /// If STOP revokes delivery, the host explicitly settles the unused
    /// pin. Publication grants no turn.
    pub fn publish_actor_completion(
        &self,
        h: &IsolateHandle,
        actor: &ActorTicket,
        pin: &ResourcePin,
        value: i64,
    ) -> Result<(), &'static str> {
        let mut g = self.inner.lock().map_err(|_| "poisoned host")?;
        let s = g.check_mut(h)?;
        if s.phase != Phase::Running || check_actor(s, actor)?.stopping {
            return Err("actor completion admission closed");
        }
        let state = s.check_pin(actor, pin)?;
        if !matches!(state.phase, PinPhase::Pending) {
            return Err("operation already published");
        }
        state.phase = PinPhase::Ready(value);
        Ok(())
    }

    /// Called by the trusted owner carrier. Claim races STOP under the VM
    /// gate. A claimed callback owns the pin until it returns or unwinds.
    pub fn invoke_actor_completion<T>(
        &self,
        h: &IsolateHandle,
        actor: &ActorTicket,
        pin: &ResourcePin,
        run: impl FnOnce(i64) -> T,
    ) -> Result<T, &'static str> {
        struct Claim<'a> {
            vm: &'a OresVM,
            tenant: &'a IsolateHandle,
            actor: &'a ActorTicket,
            pin: &'a ResourcePin,
        }
        impl Drop for Claim<'_> {
            fn drop(&mut self) {
                if let Ok(mut g) = self.vm.inner.lock()
                    && let Ok(s) = g.check_mut(self.tenant)
                {
                    let _ = s.release_pin(self.actor, self.pin, true);
                }
            }
        }

        let value = {
            let mut g = self.inner.lock().map_err(|_| "poisoned host")?;
            let s = g.check_mut(h)?;
            if s.phase != Phase::Running || check_actor(s, actor)?.stopping {
                return Err("actor completion admission closed");
            }
            let state = s.check_pin(actor, pin)?;
            let PinPhase::Ready(value) = state.phase else {
                return Err("operation is not ready");
            };
            state.phase = PinPhase::Claimed;
            value
        };
        let _claim = Claim {
            vm: self,
            tenant: h,
            actor,
            pin,
        };
        Ok(run(value))
    }
    // Trusted scalar bridge into REAL compiled Cranelift code. The host
    // loads/stores tenant scalar state; generated native code receives only
    // two scalar values, NOT an unrestricted host-VM pointer. This is not
    // a general tenant-owned native heap, AOT, or untrusted JIT sandbox.
    //
    // Pin before waiting for the tenant's serial turn. Quiescence closes
    // queued admission but lets already-running turns finish and commit.
    pub fn invoke_trusted_step<F>(
        &self,
        h: &IsolateHandle,
        delta: i64,
        step: F,
    ) -> Result<i64, String>
    where
        F: FnOnce(i64, i64) -> Result<i64, String>,
    {
        // Nested entry on the same carrier could deadlock the serial-turn
        // mutex. Reject before pinning; only the outer invocation may reset it.
        thread_local! {
            static IN_NATIVE_TURN: std::cell::Cell<bool> =
                const { std::cell::Cell::new(false) };
        }
        let nested = IN_NATIVE_TURN.with(|flag| {
            if flag.get() {
                true
            } else {
                flag.set(true);
                false
            }
        });
        if nested {
            return Err("nested tenant native entry forbidden".into());
        }
        struct EntryGuard;
        impl Drop for EntryGuard {
            fn drop(&mut self) {
                IN_NATIVE_TURN.with(|flag| flag.set(false));
            }
        }
        let _entry_guard = EntryGuard;

        struct Pin<'a> {
            vm: &'a OresVM,
            handle: IsolateHandle,
        }
        impl Drop for Pin<'_> {
            fn drop(&mut self) {
                if let Ok(mut guard) = self.vm.inner.lock()
                    && let Ok(s) = guard.check_mut(&self.handle)
                {
                    s.active_guest_calls -= 1;
                }
            }
        }
        let turn = {
            let mut guard = self.inner.lock().map_err(|_| "poisoned host".to_owned())?;
            let state = guard.check_mut(h).map_err(str::to_owned)?;
            if state.phase != Phase::Running {
                return Err("guest admission closed".into());
            }
            if state.active_guest_calls >= 64 {
                return Err("guest quota exceeded".into());
            }
            state.active_guest_calls += 1;
            Arc::clone(&state.guest_turn)
        };
        let _pin = Pin {
            vm: self,
            handle: h.clone(),
        };
        let _serial = turn.lock().map_err(|_| "poisoned tenant turn".to_owned())?;
        let old = {
            let guard = self.inner.lock().map_err(|_| "poisoned host".to_owned())?;
            let state = guard.check(h).map_err(str::to_owned)?;
            if state.phase != Phase::Running {
                return Err("guest cancelled during quiescence".into());
            }
            state.scalar_state
        };
        let next = step(old, delta)?;
        {
            let mut guard = self.inner.lock().map_err(|_| "poisoned host".to_owned())?;
            let state = guard.check_mut(h).map_err(str::to_owned)?;
            if state.phase != Phase::Running && state.phase != Phase::Quiescing {
                return Err("guest has no live tenant to commit to".into());
            }
            state.scalar_state = next;
        }
        Ok(next)
    }
    pub fn retire_actor(&self, h: &IsolateHandle, actor: &ActorTicket) -> Result<(), &'static str> {
        let mut g = self.inner.lock().map_err(|_| "poisoned host")?;
        let s = g.check_mut(h)?;
        if check_actor(s, actor)?.pins != 0 {
            return Err("actor has native pins");
        }
        s.check_supervisor_drained(actor)?;
        s.finish_actor(actor.id);
        Ok(())
    }
    /// Seal this actor's completion admission. Its identity and credits
    /// remain registered until all claimed and external owners settle.
    pub fn stop_actor(
        &self,
        h: &IsolateHandle,
        actor: &ActorTicket,
    ) -> Result<ActorStopReceipt, &'static str> {
        let mut g = self.inner.lock().map_err(|_| "poisoned host")?;
        let s = g.check_mut(h)?;
        check_actor(s, actor)?;
        s.check_supervisor_drained(actor)?;
        let entry = s.actors.get_mut(&actor.id).expect("validated actor");
        entry.stopping = true;
        if entry.pins == 0 {
            s.finish_actor(actor.id);
        }
        Ok(ActorStopReceipt(Arc::clone(&actor.settled)))
    }
    pub fn begin_shutdown(&self, h: &IsolateHandle) -> Result<(), &'static str> {
        let mut g = self.inner.lock().map_err(|_| "poisoned host")?;
        let s = g.check_mut(h)?;
        if s.phase != Phase::Created && s.phase != Phase::Running {
            return Err("shutdown phase");
        }
        s.phase = Phase::Quiescing;
        Ok(())
    }
    pub fn complete_shutdown(&self, h: &IsolateHandle) -> Result<(), &'static str> {
        let mut g = self.inner.lock().map_err(|_| "poisoned host")?;
        let s = g.check_mut(h)?;
        if !s.shutdown_debt().can_complete() {
            return Err("isolate still has active work");
        }
        s.phase = Phase::Stopped;
        Ok(())
    }
    pub fn destroy(&self, h: &IsolateHandle) -> Result<(), &'static str> {
        let mut g = self.inner.lock().map_err(|_| "poisoned host")?;
        if g.check(h)?.phase != Phase::Stopped {
            return Err("isolate not stopped");
        }
        g.tenants.remove(&h.tenant);
        Ok(())
    }
    pub fn snapshot_shutdown_debt(&self, h: &IsolateHandle) -> Result<ShutdownDebt, &'static str> {
        let g = self.inner.lock().map_err(|_| "poisoned host")?;
        Ok(g.check(h)?.shutdown_debt())
    }
    pub fn snapshot(&self, h: &IsolateHandle) -> Result<Snapshot, &'static str> {
        let g = self.inner.lock().map_err(|_| "poisoned host")?;
        let s = g.check(h)?;
        Ok(Snapshot {
            phase: s.phase,
            generation: s.generation,
            actors: s.actors.len(),
            active_pins: s.pins.len(),
            active_guest_calls: s.active_guest_calls,
            scalar_state: s.scalar_state,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_debt_retains_claim_and_terminal_until_settlement() {
        let vm = OresVM::new(1).unwrap();
        let h = vm.create_isolate("debt", 2, 2).unwrap();
        vm.start(&h).unwrap();
        let parent = vm.register_actor(&h, 1).unwrap();
        let child = vm.register_supervised_actor(&h, &parent, 2).unwrap();
        let pin = vm.pin_operation(&h, &child).unwrap();
        assert_eq!(vm.snapshot_shutdown_debt(&h).unwrap().pending_pins, 1);
        vm.publish_actor_completion(&h, &child, &pin, 41).unwrap();
        assert_eq!(vm.snapshot_shutdown_debt(&h).unwrap().ready_pins, 1);
        let result = vm
            .invoke_actor_completion(&h, &child, &pin, |v| {
                let receipt = vm.stop_actor(&h, &child).unwrap();
                assert!(!receipt.is_settled());
                vm.begin_shutdown(&h).unwrap();
                let debt = vm.snapshot_shutdown_debt(&h).unwrap();
                assert_eq!(
                    (
                        debt.actors,
                        debt.stopping_actors,
                        debt.claimed_pins,
                        debt.pending_terminals
                    ),
                    (2, 1, 1, 1)
                );
                assert!(!debt.can_complete());
                assert!(vm.complete_shutdown(&h).is_err());
                assert!(vm.retire_actor(&h, &parent).is_err());
                assert_eq!(vm.snapshot_shutdown_debt(&h).unwrap(), debt);
                v + 1
            })
            .unwrap();
        assert_eq!(result, 42);
        let debt = vm.snapshot_shutdown_debt(&h).unwrap();
        assert_eq!(
            (
                debt.actors,
                debt.claimed_pins,
                debt.pending_terminals,
                debt.ready_terminals
            ),
            (1, 0, 0, 1)
        );
        assert!(!debt.can_complete());
        assert!(vm.take_supervisor_terminal(&h, &parent).unwrap().is_some());
        vm.retire_actor(&h, &parent).unwrap();
        assert!(vm.snapshot_shutdown_debt(&h).unwrap().can_complete());
        vm.complete_shutdown(&h).unwrap();
        vm.destroy(&h).unwrap();
    }

    #[test]
    fn supervisor_reservations_are_bounded_across_actor_id_reuse() {
        let vm = OresVM::new(2).unwrap();
        let tenant = vm.create_isolate("terminal-accounting", 2, 1).unwrap();
        let foreign_tenant = vm.create_isolate("terminal-foreign", 1, 1).unwrap();
        vm.start(&tenant).unwrap();
        vm.start(&foreign_tenant).unwrap();
        let parent = vm.register_actor(&tenant, 1).unwrap();
        let foreign = vm.register_actor(&foreign_tenant, 1).unwrap();
        assert!(vm.register_supervised_actor(&tenant, &foreign, 2).is_err());
        assert!(vm.register_supervised_actor(&tenant, &parent, 1).is_err());
        for _ in 0..2 {
            let child = vm.register_supervised_actor(&tenant, &parent, 2).unwrap();
            vm.retire_actor(&tenant, &child).unwrap();
        }
        assert!(vm.register_supervised_actor(&tenant, &parent, 2).is_err());
        assert!(vm.take_supervisor_terminal(&tenant, &foreign).is_err());
        assert!(
            vm.take_supervisor_terminal(&tenant, &parent)
                .unwrap()
                .is_some()
        );
        let child = vm.register_supervised_actor(&tenant, &parent, 2).unwrap();
        vm.retire_actor(&tenant, &child).unwrap();
        let first = vm
            .take_supervisor_terminal(&tenant, &parent)
            .unwrap()
            .unwrap();
        let second = vm
            .take_supervisor_terminal(&tenant, &parent)
            .unwrap()
            .unwrap();
        assert_ne!(first, second);
        assert_eq!(vm.take_supervisor_terminal(&tenant, &parent).unwrap(), None);
        vm.retire_actor(&tenant, &parent).unwrap();
    }

    #[test]
    fn tenant_id_admission_matches_other_vm_isolate_backends() {
        let vm = OresVM::new(2).unwrap();
        // An invalid ID must not consume a generation or tenant capacity.
        for id in [
            "",
            ".",
            "..",
            "../escape",
            "tenant/other",
            "tenant\\other",
            "tenant:other",
            "tenant other",
            "bad\\0name",
            "ténant",
        ] {
            assert!(vm.create_isolate(id, 1, 1).is_err(), "accepted {id:?}");
        }
        assert!(vm.create_isolate(&"x".repeat(129), 1, 1).is_err());
        let max_id = "x".repeat(128);
        let boundary = vm.create_isolate(&max_id, 1, 1).unwrap();
        assert_eq!(boundary.generation, 1);
        vm.start(&boundary).unwrap();
        assert!(vm.create_isolate(&max_id, 1, 1).is_err());
        vm.begin_shutdown(&boundary).unwrap();
        vm.complete_shutdown(&boundary).unwrap();
        vm.destroy(&boundary).unwrap();
        assert!(vm.snapshot(&boundary).is_err());
        let fresh = vm.create_isolate(&max_id, 1, 1).unwrap();
        assert_ne!(fresh.generation, boundary.generation);
        vm.start(&fresh).unwrap();
        assert!(vm.snapshot(&boundary).is_err());
        vm.begin_shutdown(&fresh).unwrap();
        vm.complete_shutdown(&fresh).unwrap();
        vm.destroy(&fresh).unwrap();
    }

    #[test]
    fn failed_quota_or_phase_admission_cannot_change_neighbor_isolate() {
        let vm = OresVM::new(2).unwrap();
        let first = vm.create_isolate("tenant-1", 1, 1).unwrap();
        let second = vm.create_isolate("tenant-2", 1, 1).unwrap();
        assert!(vm.create_isolate("tenant-3", 1, 1).is_err());
        vm.start(&first).unwrap();
        vm.start(&second).unwrap();
        let a = vm.register_actor(&first, 1).unwrap();
        assert!(vm.register_actor(&first, 2).is_err());
        assert!(vm.pin_operation(&second, &a).is_err());
        let b = vm.register_actor(&second, 1).unwrap();
        let p = vm.pin_operation(&first, &a).unwrap();
        vm.begin_shutdown(&first).unwrap();
        assert!(vm.pin_operation(&first, &a).is_err());
        assert!(vm.complete_shutdown(&first).is_err());
        vm.retire_operation(&first, &a, &p).unwrap();
        vm.retire_actor(&first, &a).unwrap();
        vm.complete_shutdown(&first).unwrap();
        vm.destroy(&first).unwrap();
        assert_eq!(vm.snapshot(&second).unwrap().actors, 1);
        assert_eq!(vm.snapshot(&second).unwrap().phase, Phase::Running);
        vm.retire_actor(&second, &b).unwrap();
        vm.begin_shutdown(&second).unwrap();
        vm.complete_shutdown(&second).unwrap();
        vm.destroy(&second).unwrap();
    }
    #[test]
    fn tenant_actor_pins_and_reincarnation() {
        let vm = OresVM::new(2).unwrap();
        let a = vm.create_isolate("a", 1, 1).unwrap();
        let b = vm.create_isolate("b", 1, 1).unwrap();
        assert!(vm.create_isolate("c", 1, 1).is_err());
        assert!(vm.create_isolate("a", 1, 1).is_err());
        vm.start(&a).unwrap();
        vm.start(&b).unwrap();
        let actor_a = vm.register_actor(&a, 7).unwrap();
        let actor_b = vm.register_actor(&b, 7).unwrap();
        let pin = vm.pin_operation(&a, &actor_a).unwrap();
        assert!(vm.retire_actor(&a, &actor_a).is_err());
        assert!(vm.retire_operation(&b, &actor_b, &pin).is_err());
        assert!(vm.pin_operation(&a, &actor_a).is_err());
        vm.begin_shutdown(&a).unwrap();
        assert!(vm.pin_operation(&a, &actor_a).is_err());
        assert!(vm.complete_shutdown(&a).is_err());
        vm.retire_operation(&a, &actor_a, &pin).unwrap();
        assert!(vm.retire_operation(&a, &actor_a, &pin).is_err());
        vm.retire_actor(&a, &actor_a).unwrap();
        vm.complete_shutdown(&a).unwrap();
        vm.destroy(&a).unwrap();
        assert!(vm.snapshot(&a).is_err());
        let new_a = vm.create_isolate("a", 1, 1).unwrap();
        assert_ne!(new_a.generation, a.generation);
        vm.start(&new_a).unwrap();
        assert!(vm.retire_actor(&new_a, &actor_a).is_err());
        vm.begin_shutdown(&new_a).unwrap();
        vm.complete_shutdown(&new_a).unwrap();
        vm.destroy(&new_a).unwrap();
        vm.retire_actor(&b, &actor_b).unwrap();
        vm.begin_shutdown(&b).unwrap();
        vm.complete_shutdown(&b).unwrap();
        vm.destroy(&b).unwrap();
    }

    #[test]
    fn claimed_actor_completion_stays_pinned_during_stop_and_unwind() {
        use std::panic::{AssertUnwindSafe, catch_unwind};
        use std::sync::mpsc::channel;
        use std::thread;
        use std::time::Duration;

        let vm = OresVM::new(1).unwrap();
        let tenant = vm.create_isolate("claimed", 1, 1).unwrap();
        vm.start(&tenant).unwrap();
        let actor = vm.register_actor(&tenant, 1).unwrap();
        let pin = vm.pin_operation(&tenant, &actor).unwrap();
        assert!(
            vm.invoke_actor_completion(&tenant, &actor, &pin, |_| ())
                .is_err()
        );
        vm.publish_actor_completion(&tenant, &actor, &pin, 41)
            .unwrap();
        assert!(
            vm.publish_actor_completion(&tenant, &actor, &pin, 7)
                .is_err()
        );
        let (entered, claimed) = channel();
        let (release, resume) = channel();
        let timeout = Duration::from_secs(5);
        thread::scope(|scope| {
            let (vm, tenant, actor, pin) = (&vm, &tenant, &actor, &pin);
            let worker = scope.spawn(move || {
                catch_unwind(AssertUnwindSafe(|| {
                    let _ = vm.invoke_actor_completion(tenant, actor, pin, |v| {
                        entered.send(v).unwrap();
                        resume.recv_timeout(timeout).unwrap();
                        panic!("callback unwinds");
                    });
                }))
                .is_err()
            });
            assert_eq!(claimed.recv_timeout(timeout).unwrap(), 41);
            let receipt = vm.stop_actor(tenant, actor).unwrap();
            assert!(!receipt.is_settled());
            assert!(vm.retire_operation(tenant, actor, pin).is_err());
            assert!(
                vm.invoke_actor_completion(tenant, actor, pin, |_| ())
                    .is_err()
            );
            assert_eq!(vm.snapshot(tenant).unwrap().active_pins, 1);
            release.send(()).unwrap();
            assert!(worker.join().unwrap());
            assert!(receipt.is_settled());
            assert_eq!(vm.snapshot(tenant).unwrap().active_pins, 0);
        });
    }
}

#[cfg(test)]
#[path = "isolate_integration_tests.rs"]
mod integration_tests;
