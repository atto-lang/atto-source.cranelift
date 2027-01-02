//! Trusted native host wake adapter. Notifications are not execution authority.
//! Caller rechecks the event source after arm and attests physical retirement.
//! Lock order: lane admission gates ascending, adapter slot, inner queue locks.
//! Ticket-only calls snapshot and release the slot before taking a lane gate.

use crate::pending_index_host::PendingIndex;
pub use crate::ready_lanes_host::Ticket;
use crate::ready_lanes_host::{Phase as QueuePhase, ReadyLanes};
use std::sync::{Mutex, MutexGuard};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    Ready,
    Running,
    Armed,
    Parked,
    Pending,
}

struct Slot {
    generation: u64,
    lane: usize,
    phase: Phase,
    notified: bool,
    cancelled: bool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().expect("poisoned wake admission")
}

/// Private queue plus per-lane admission transactions and pending indexes.
/// A <= W*64, W in 1..=64; fixed capacity, no dynamic queue/index storage.
pub struct WakeLanes<const A: usize, const L: usize, const C: usize, const W: usize> {
    queue: ReadyLanes<A, L, C>,
    slots: [Mutex<Slot>; A],
    pending: [Mutex<PendingIndex<W>>; L],
}

impl<const A: usize, const L: usize, const C: usize, const W: usize> WakeLanes<A, L, C, W> {
    pub fn new(domains: [u32; L], migration_limit: u8) -> Self {
        assert!((1..=64).contains(&W) && A > 0 && A <= W * 64 && L > 0);
        Self {
            queue: ReadyLanes::new(domains, migration_limit),
            slots: std::array::from_fn(|_| {
                Mutex::new(Slot {
                    generation: 0,
                    lane: 0,
                    phase: Phase::Idle,
                    notified: false,
                    cancelled: false,
                })
            }),
            pending: std::array::from_fn(|_| Mutex::new(PendingIndex::default())),
        }
    }

    fn exact(s: &Slot, t: Ticket) -> bool {
        t.generation != 0 && s.generation == t.generation
    }

    // A same-generation move requires retry, not stale-ticket rejection.
    // At most migration_limit successful moves can occur in one generation.
    fn lock_ticket(
        &self,
        t: Ticket,
    ) -> Option<(MutexGuard<'_, PendingIndex<W>>, MutexGuard<'_, Slot>)> {
        let slot = self.slots.get(t.actor)?;
        loop {
            let lane = {
                let s = lock(slot);
                if !Self::exact(&s, t) {
                    return None;
                }
                s.lane
            };
            let index = lock(&self.pending[lane]);
            let s = lock(slot);
            if !Self::exact(&s, t) {
                return None;
            }
            if s.lane == lane {
                return Some((index, s));
            }
        }
    }

    // Lane gate held, no slot held. The index chooses exactly one waiter.
    // Full capacity leaves both membership and cursor unchanged.
    fn service_locked(&self, lane: usize, index: &mut PendingIndex<W>) -> bool {
        let Some(id) = index.candidate() else {
            return false;
        };
        let mut s = lock(&self.slots[id]);
        assert!(s.phase == Phase::Pending && s.lane == lane && s.notified && !s.cancelled);
        let Some(next) = self.queue.enqueue(id, lane) else {
            return false;
        };
        assert_eq!(s.generation.checked_add(1), Some(next.generation));
        assert!(index.commit(id));
        s.generation = next.generation;
        s.phase = Phase::Ready;
        s.notified = false;
        true
    }

    pub fn enqueue(&self, actor: usize, lane: usize) -> Option<Ticket> {
        let index = lock(self.pending.get(lane)?);
        let mut s = lock(self.slots.get(actor)?);
        if s.phase != Phase::Idle || index.candidate().is_some() {
            return None;
        }
        let t = self.queue.enqueue(actor, lane)?;
        s.generation = t.generation;
        s.lane = lane;
        s.phase = Phase::Ready;
        s.notified = false;
        s.cancelled = false;
        Some(t)
    }

    pub fn claim(&self, t: Ticket, lane: usize) -> bool {
        let (Some(index), Some(slot)) = (self.pending.get(lane), self.slots.get(t.actor)) else {
            return false;
        };
        let mut index = lock(index);
        let mut s = lock(slot);
        if !Self::exact(&s, t)
            || s.phase != Phase::Ready
            || s.lane != lane
            || !self.queue.claim(t, lane)
        {
            return false;
        }
        s.phase = Phase::Running;
        drop(s);
        self.service_locked(lane, &mut index);
        true
    }

    pub fn transfer(&self, t: Ticket, from: usize, to: usize) -> bool {
        if from >= L || to >= L || from == to || t.actor >= A {
            return false;
        }
        let mut low = lock(&self.pending[from.min(to)]);
        let mut high = lock(&self.pending[from.max(to)]);
        let (src, dst) = if from < to {
            (&mut *low, &mut *high)
        } else {
            (&mut *high, &mut *low)
        };
        let mut s = lock(&self.slots[t.actor]);
        if !Self::exact(&s, t)
            || s.phase != Phase::Ready
            || s.lane != from
            || dst.candidate().is_some()
            || !self.queue.transfer(t, from, to)
        {
            return false;
        }
        s.lane = to;
        drop(s);
        self.service_locked(from, src);
        true
    }

    pub fn arm(&self, t: Ticket) -> bool {
        let Some((_index, mut s)) = self.lock_ticket(t) else {
            return false;
        };
        if s.phase != Phase::Running || s.cancelled || s.generation == u64::MAX {
            return false;
        }
        s.phase = Phase::Armed;
        true
    }

    pub fn wake(&self, t: Ticket) -> bool {
        let Some((mut index, mut s)) = self.lock_ticket(t) else {
            return false;
        };
        if s.cancelled || s.notified || !matches!(s.phase, Phase::Armed | Phase::Parked) {
            return false;
        }
        s.notified = true;
        if s.phase == Phase::Parked {
            assert!(index.insert(t.actor));
            s.phase = Phase::Pending;
            let lane = s.lane;
            drop(s);
            self.service_locked(lane, &mut index);
        }
        true
    }

    /// Caller must have physically relinquished execution before calling.
    pub fn retire_to_wait(&self, t: Ticket, lane: usize) -> bool {
        let (Some(index), Some(slot)) = (self.pending.get(lane), self.slots.get(t.actor)) else {
            return false;
        };
        let mut index = lock(index);
        let mut s = lock(slot);
        if !Self::exact(&s, t)
            || s.phase != Phase::Armed
            || s.lane != lane
            || !self.queue.finish(t, lane)
        {
            return false;
        }
        if s.cancelled {
            s.phase = Phase::Idle;
            s.notified = false;
        } else if s.notified {
            assert!(index.insert(t.actor));
            s.phase = Phase::Pending;
            drop(s);
            self.service_locked(lane, &mut index);
        } else {
            s.phase = Phase::Parked;
        }
        true
    }

    pub fn cancel(&self, t: Ticket) -> bool {
        let Some((mut index, mut s)) = self.lock_ticket(t) else {
            return false;
        };
        if s.phase == Phase::Idle || s.cancelled {
            return false;
        }
        if matches!(s.phase, Phase::Running | Phase::Armed) {
            s.cancelled = true;
            s.notified = false;
            return true;
        }
        let released = s.phase == Phase::Ready;
        if released && !self.queue.cancel(t) {
            return false;
        }
        if s.phase == Phase::Pending {
            assert!(index.remove(t.actor));
        }
        let lane = s.lane;
        s.phase = Phase::Idle;
        s.cancelled = true;
        s.notified = false;
        drop(s);
        if released {
            self.service_locked(lane, &mut index);
        }
        true
    }

    pub fn complete(&self, t: Ticket, lane: usize) -> bool {
        let (Some(index), Some(slot)) = (self.pending.get(lane), self.slots.get(t.actor)) else {
            return false;
        };
        let _index = lock(index);
        let mut s = lock(slot);
        if !Self::exact(&s, t)
            || !matches!(s.phase, Phase::Running | Phase::Armed)
            || s.lane != lane
            || !self.queue.finish(t, lane)
        {
            return false;
        }
        s.phase = Phase::Idle;
        s.notified = false;
        true
    }

    /// Explicit bounded service; automatic service also occurs on releases.
    pub fn service(&self, lane: usize) -> bool {
        let Some(index) = self.pending.get(lane) else {
            return false;
        };
        self.service_locked(lane, &mut lock(index))
    }

    /// Advisory slot snapshot, not an execution grant.
    pub fn ready_ticket(&self, id: usize) -> Option<Ticket> {
        let s = lock(self.slots.get(id)?);
        (s.phase == Phase::Ready).then_some(Ticket {
            actor: id,
            generation: s.generation,
        })
    }

    /// Debug-only complete correspondence at a coherent operation boundary.
    /// All lane gates exclude adapter mutation; queue is private.
    pub fn invariant(&self) -> bool {
        let indexes: [_; L] = std::array::from_fn(|i| lock(&self.pending[i]));
        let Some((owners, occupancy)) = self.queue.diagnostic_snapshot() else {
            return false;
        };
        let mut expected = [[0u64; W]; L];
        for (id, slot) in self.slots.iter().enumerate() {
            let s = lock(slot);
            let owner = &owners[id];
            if s.lane >= L
                || owner.generation != s.generation
                || owner.lane != s.lane
                || (s.phase != Phase::Idle && s.generation == 0)
            {
                return false;
            }
            let phase = match s.phase {
                Phase::Idle | Phase::Parked | Phase::Pending => QueuePhase::Idle,
                Phase::Ready => QueuePhase::Ready,
                Phase::Running | Phase::Armed => QueuePhase::Running,
            };
            if owner.phase != phase {
                return false;
            }
            let flags_ok = match s.phase {
                Phase::Idle | Phase::Running => !s.notified,
                Phase::Ready => !s.notified && !s.cancelled,
                Phase::Armed => s.generation < u64::MAX && (!s.cancelled || !s.notified),
                Phase::Parked => s.generation < u64::MAX && !s.notified && !s.cancelled,
                Phase::Pending => s.generation < u64::MAX && s.notified && !s.cancelled,
            };
            if !flags_ok {
                return false;
            }
            if s.phase == Phase::Pending {
                expected[s.lane][id / 64] |= 1u64 << (id % 64);
            }
        }
        for (lane, index) in indexes.iter().enumerate() {
            if !index.membership_matches(&expected[lane])
                || (index.candidate().is_some() && occupancy[lane] != C)
            {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn correspondence_rejects_missing_and_extra_membership() {
        let q = WakeLanes::<65, 1, 1, 2>::new([0], 2);
        let a = q.enqueue(0, 0).unwrap();
        assert!(q.claim(a, 0) && q.arm(a) && q.retire_to_wait(a, 0));
        let b = q.enqueue(64, 0).unwrap();
        assert!(q.claim(b, 0) && q.arm(b) && q.retire_to_wait(b, 0));
        let blocker = q.enqueue(1, 0).unwrap();
        assert!(q.wake(a) && q.wake(b) && q.invariant());
        assert!(lock(&q.pending[0]).remove(64));
        assert!(!q.invariant()); // candidate zero still valid
        assert!(lock(&q.pending[0]).insert(64));
        assert!(q.invariant());
        assert!(lock(&q.pending[0]).insert(127));
        assert!(!q.invariant()); // unused bitmap capacity
        assert!(lock(&q.pending[0]).remove(127));
        assert!(q.invariant());
        assert!(q.cancel(blocker) && q.invariant());
    }

    #[test]
    fn correspondence_rejects_owner_and_capacity_drift() {
        let q = WakeLanes::<3, 2, 1, 1>::new([0, 0], 2);
        let t = q.enqueue(0, 0).unwrap();
        assert!(q.invariant());
        lock(&q.slots[0]).generation += 1;
        assert!(!q.invariant());
        lock(&q.slots[0]).generation -= 1;
        lock(&q.slots[0]).lane = 1;
        assert!(!q.invariant());
        lock(&q.slots[0]).lane = 0;
        assert!(q.queue.claim(t, 0));
        assert!(!q.invariant()); // inner running, adapter ready
        lock(&q.slots[0]).phase = Phase::Running;
        assert!(q.arm(t) && q.retire_to_wait(t, 0));
        let b = q.enqueue(1, 0).unwrap();
        assert!(q.wake(t) && q.invariant());
        assert!(q.queue.cancel(b)); // simulate missed automatic service
        lock(&q.slots[1]).phase = Phase::Idle;
        assert!(!q.invariant());
        assert!(q.service(0) && q.invariant());
    }

    #[test]
    fn capacity_handoff_and_stale_generation() {
        let q = WakeLanes::<4, 2, 1, 1>::new([0, 0], 2);
        let t = q.enqueue(0, 0).unwrap();
        assert!(q.claim(t, 0) && q.arm(t));
        let blocker = q.enqueue(1, 0).unwrap();
        assert!(q.wake(t) && !q.wake(t) && q.ready_ticket(0).is_none());
        assert!(q.retire_to_wait(t, 0) && !q.service(0));
        let other = q.enqueue(2, 1).unwrap();
        assert!(!q.transfer(other, 1, 0));
        assert!(q.cancel(blocker) && q.invariant());
        let n = q.ready_ticket(0).unwrap();
        assert_eq!(n.generation, t.generation + 1);
        assert!(!q.cancel(t) && q.enqueue(3, 0).is_none());
        assert!(q.claim(n, 0) && q.complete(n, 0) && q.cancel(other));
        assert!(q.invariant());
    }

    #[test]
    fn delayed_receipts_cannot_release_reused_slot_or_cancelled_running_turn() {
        let q = WakeLanes::<1, 1, 1, 1>::new([0], 0);
        let old = q.enqueue(0, 0).unwrap();
        assert!(q.claim(old, 0) && q.arm(old) && q.wake(old));
        assert!(q.retire_to_wait(old, 0));
        let current = q.ready_ticket(0).unwrap();
        assert_eq!(current.generation, old.generation + 1);
        assert!(q.claim(current, 0) && q.arm(current));
        // The host ticket generation is per ready admission, not an actor
        // incarnation. A delayed receipt from the previous turn must fail.
        assert!(!q.complete(old, 0));
        assert!(!q.retire_to_wait(old, 0));
        assert!(!q.cancel(old));
        assert!(!q.wake(old));
        assert!(q.invariant());
        // Logical cancellation does not relinquish physical execution.
        assert!(q.cancel(current));
        assert!(q.enqueue(0, 0).is_none());
        assert!(!q.wake(current));
        assert!(!q.complete(old, 0));
        assert!(q.invariant());
        assert!(q.retire_to_wait(current, 0));
        let next = q.enqueue(0, 0).unwrap();
        assert_eq!(next.generation, current.generation + 1);
        assert!(q.claim(next, 0));
        assert!(!q.complete(current, 0));
        assert!(!q.retire_to_wait(current, 0));
        assert!(!q.cancel(current));
        assert!(q.complete(next, 0) && q.invariant());
    }

    #[test]
    fn cancelled_armed_wait_cannot_publish() {
        let q = WakeLanes::<1, 1, 1, 1>::new([0], 0);
        let t = q.enqueue(0, 0).unwrap();
        assert!(q.claim(t, 0) && q.arm(t) && q.wake(t));
        assert!(q.cancel(t) && q.retire_to_wait(t, 0));
        assert!(q.ready_ticket(0).is_none() && !q.wake(t));
        let n = q.enqueue(0, 0).unwrap();
        assert_eq!(n.generation, t.generation + 1);
        assert!(q.cancel(n) && q.invariant());
    }

    #[test]
    fn sparse_waiters_cancel_and_reuse() {
        let q = WakeLanes::<130, 2, 1, 3>::new([0, 1], 2);
        let mut tickets = Vec::new();
        for id in [0, 63, 64, 129] {
            let t = q.enqueue(id, 0).unwrap();
            assert!(q.claim(t, 0) && q.arm(t) && q.retire_to_wait(t, 0));
            tickets.push(t);
        }
        let blocker = q.enqueue(1, 0).unwrap();
        for &t in tickets.iter().rev() {
            assert!(q.wake(t));
        }
        assert!(q.cancel(tickets[1]));
        let reused = q.enqueue(63, 1).unwrap();
        assert!(!q.wake(tickets[1]) && q.cancel(blocker));
        for i in [0, 2, 3] {
            let t = tickets[i];
            let n = q.ready_ticket(t.actor).unwrap();
            assert_eq!(n.generation, t.generation + 1);
            assert!(q.claim(n, 0) && q.complete(n, 0) && q.invariant());
        }
        assert!(q.cancel(reused) && q.invariant());
    }

    #[test]
    fn concurrent_transfer_cancel() {
        let q = WakeLanes::<1, 2, 1, 1>::new([0, 0], 2);
        for _ in 0..256 {
            let t = q.enqueue(0, 0).unwrap();
            let gate = Barrier::new(2);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    gate.wait();
                    q.transfer(t, 0, 1);
                    q.transfer(t, 1, 0);
                });
                scope.spawn(|| {
                    gate.wait();
                    assert!(q.cancel(t));
                });
            });
            assert!(q.ready_ticket(0).is_none() && q.invariant());
        }
    }

    #[test]
    fn competing_arrival_cannot_take_pending_credit() {
        let q = WakeLanes::<4, 2, 1, 1>::new([0, 0], 2);
        for _ in 0..256 {
            let t = q.enqueue(0, 0).unwrap();
            assert!(q.claim(t, 0) && q.arm(t) && q.retire_to_wait(t, 0));
            let b = q.enqueue(1, 0).unwrap();
            let incoming = q.enqueue(2, 1).unwrap();
            assert!(q.wake(t));
            let gate = Barrier::new(3);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    gate.wait();
                    assert!(q.cancel(b));
                });
                scope.spawn(|| {
                    gate.wait();
                    assert!(q.enqueue(3, 0).is_none());
                });
                scope.spawn(|| {
                    gate.wait();
                    assert!(!q.transfer(incoming, 1, 0));
                });
            });
            let n = q.ready_ticket(0).unwrap();
            assert_eq!(n.generation, t.generation + 1);
            assert!(q.cancel(n) && q.cancel(incoming) && q.invariant());
        }
    }
}
