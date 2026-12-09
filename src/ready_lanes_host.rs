//! Fixed-capacity native host ready queues. Trusted caller-selected tickets;
//! no guest execution authority, CPU pinning, or scheduler integration.
//! Lock order: one actor, then lanes ascending; snapshots take all actors
//! ascending, then all lanes ascending. Poisoned locks fail closed by panic.

use std::sync::{Mutex, MutexGuard};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket {
    pub actor: usize,
    pub generation: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Ready,
    Running,
}

/// Read-only debug view of underlying queue ownership.
#[derive(Clone, Copy)]
#[allow(dead_code)] // Standalone queue test/replay need not consume fields.
pub struct ActorSnapshot {
    pub generation: u64,
    pub phase: Phase,
    pub lane: usize,
}

struct Actor {
    generation: u64,
    phase: Phase,
    lane: usize,
    moves: u8,
}

struct Lane<const C: usize> {
    entries: [Option<Ticket>; C],
    len: usize,
}

impl<const C: usize> Lane<C> {
    fn push(&mut self, ticket: Ticket) {
        assert!(self.len < C);
        self.entries[self.len] = Some(ticket);
        self.len += 1;
    }

    fn remove(&mut self, pos: usize) {
        assert!(pos < self.len);
        self.entries.copy_within(pos + 1..self.len, pos);
        self.len -= 1;
        self.entries[self.len] = None;
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().expect("poisoned host queue")
}

/// Fixed arrays, no dynamic queue storage. Domain membership is immutable.
pub struct ReadyLanes<const A: usize, const L: usize, const C: usize> {
    actors: [Mutex<Actor>; A],
    lanes: [Mutex<Lane<C>>; L],
    domains: [u32; L],
    migration_limit: u8,
}

impl<const A: usize, const L: usize, const C: usize> ReadyLanes<A, L, C> {
    pub fn new(domains: [u32; L], migration_limit: u8) -> Self {
        Self {
            actors: std::array::from_fn(|_| {
                Mutex::new(Actor {
                    generation: 0,
                    phase: Phase::Idle,
                    lane: 0,
                    moves: 0,
                })
            }),
            lanes: std::array::from_fn(|_| {
                Mutex::new(Lane {
                    entries: [None; C],
                    len: 0,
                })
            }),
            domains,
            migration_limit,
        }
    }

    pub fn enqueue(&self, actor: usize, lane: usize) -> Option<Ticket> {
        let mut a = lock(self.actors.get(actor)?);
        let mut q = lock(self.lanes.get(lane)?);
        if a.phase != Phase::Idle || q.len == C {
            return None;
        }
        let generation = a.generation.checked_add(1)?;
        let ticket = Ticket { actor, generation };
        q.push(ticket);
        a.generation = generation;
        a.phase = Phase::Ready;
        a.lane = lane;
        a.moves = 0;
        Some(ticket)
    }

    fn matches(a: &Actor, t: Ticket, phase: Phase, lane: usize) -> bool {
        t.generation != 0
            && a.generation == t.generation
            && a.phase == phase
            && a.lane == lane
    }

    /// Advisory snapshot only. The caller must release the snapshot lock
    /// before transfer or claim, which independently revalidate the ticket.
    pub fn peek_tail(&self, lane: usize) -> Option<Ticket> {
        let q = lock(self.lanes.get(lane)?);
        q.len.checked_sub(1).and_then(|i| q.entries[i])
    }

    pub fn transfer(&self, t: Ticket, from: usize, to: usize) -> bool {
        if from >= L || to >= L || from == to || self.domains[from] != self.domains[to] {
            return false;
        }
        let Some(actor) = self.actors.get(t.actor) else {
            return false;
        };
        let mut a = lock(actor);
        if !Self::matches(&a, t, Phase::Ready, from) || a.moves >= self.migration_limit {
            return false;
        }
        let mut low = lock(&self.lanes[from.min(to)]);
        let mut high = lock(&self.lanes[from.max(to)]);
        let (src, dst) = if from < to {
            (&mut *low, &mut *high)
        } else {
            (&mut *high, &mut *low)
        };
        if src.len == 0 || src.entries[src.len - 1] != Some(t) || dst.len == C {
            return false;
        }
        src.remove(src.len - 1);
        dst.push(t);
        a.lane = to;
        a.moves += 1;
        true
    }

    pub fn claim(&self, t: Ticket, lane: usize) -> bool {
        let (Some(actor), Some(queue)) = (self.actors.get(t.actor), self.lanes.get(lane)) else {
            return false;
        };
        let mut a = lock(actor);
        if !Self::matches(&a, t, Phase::Ready, lane) {
            return false;
        }
        let mut q = lock(queue);
        if q.len == 0 || q.entries[0] != Some(t) {
            return false;
        }
        q.remove(0);
        a.phase = Phase::Running;
        true
    }

    pub fn cancel(&self, t: Ticket) -> bool {
        let Some(actor) = self.actors.get(t.actor) else {
            return false;
        };
        let mut a = lock(actor);
        if !Self::matches(&a, t, Phase::Ready, a.lane) {
            return false;
        }
        let mut q = lock(&self.lanes[a.lane]);
        let Some(pos) = q.entries[..q.len].iter().position(|e| *e == Some(t)) else {
            return false;
        };
        q.remove(pos);
        a.phase = Phase::Idle;
        true
    }

    pub fn finish(&self, t: Ticket, lane: usize) -> bool {
        let Some(actor) = self.actors.get(t.actor) else {
            return false;
        };
        let mut a = lock(actor);
        if !Self::matches(&a, t, Phase::Running, lane) {
            return false;
        }
        a.phase = Phase::Idle;
        true
    }

    /// Debug-only coherent snapshot, including occupancy; no execution authority.
    pub fn diagnostic_snapshot(&self) -> Option<([ActorSnapshot; A], [usize; L])> {
        let actors: [_; A] = std::array::from_fn(|i| lock(&self.actors[i]));
        let lanes: [_; L] = std::array::from_fn(|i| lock(&self.lanes[i]));
        let mut seen = [false; A];
        for (lane, q) in lanes.iter().enumerate() {
            if q.len > C || q.entries[q.len..].iter().any(Option::is_some) {
                return None;
            }
            for entry in &q.entries[..q.len] {
                let Some(t) = entry else { return None };
                let Some(a) = actors.get(t.actor) else { return None };
                if seen[t.actor] || !Self::matches(a, *t, Phase::Ready, lane) {
                    return None;
                }
                seen[t.actor] = true;
            }
        }
        if !actors.iter().enumerate().all(|(i, a)| {
            seen[i] == (a.phase == Phase::Ready)
                && a.moves <= self.migration_limit
                && (a.phase == Phase::Idle || (a.generation != 0 && a.lane < L))
        }) {
            return None;
        }
        Some((
            std::array::from_fn(|i| ActorSnapshot {
                generation: actors[i].generation,
                phase: actors[i].phase,
                lane: actors[i].lane,
            }),
            std::array::from_fn(|i| lanes[i].len),
        ))
    }

    pub fn invariant(&self) -> bool {
        self.diagnostic_snapshot().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn ordered_transfer_and_generation() {
        let q = ReadyLanes::<4, 3, 2>::new([0, 0, 1], 2);
        let a = q.enqueue(0, 0).unwrap();
        let b = q.enqueue(1, 0).unwrap();
        let c = q.enqueue(2, 1).unwrap();
        assert!(q.enqueue(3, 0).is_none());
        assert_eq!(q.peek_tail(0), Some(b));
        assert!(!q.transfer(a, 0, 1));
        assert!(!q.transfer(b, 0, 2));
        assert!(q.transfer(b, 0, 1));
        assert!(!q.claim(b, 1));
        assert!(q.claim(c, 1) && q.finish(c, 1));
        assert!(q.transfer(b, 1, 0));
        assert!(!q.transfer(b, 0, 1));
        assert!(q.cancel(a) && q.claim(b, 0) && q.finish(b, 0));
        let next = q.enqueue(1, 0).unwrap();
        assert_eq!(next.generation, b.generation + 1);
        assert!(!q.cancel(b) && q.transfer(next, 0, 1));
        assert!(q.cancel(next) && q.invariant());
    }

    #[test]
    fn rejected_full_transfer_preserves_budget() {
        let q = ReadyLanes::<3, 2, 1>::new([0, 0], 1);
        let a = q.enqueue(0, 0).unwrap();
        let b = q.enqueue(1, 1).unwrap();
        assert!(!q.transfer(a, 0, 1));
        assert!(q.cancel(b) && q.transfer(a, 0, 1));
        assert!(!q.transfer(a, 1, 0));
        assert!(q.cancel(a) && q.invariant());
    }

    #[test]
    fn zero_capacity_and_exhaustion() {
        let empty = ReadyLanes::<1, 1, 0>::new([0], 0);
        assert!(empty.enqueue(0, 0).is_none() && empty.invariant());
        let q = ReadyLanes::<1, 2, 1>::new([0, 0], 0);
        lock(&q.actors[0]).generation = u64::MAX - 1;
        let t = q.enqueue(0, 0).unwrap();
        assert_eq!(t.generation, u64::MAX);
        assert!(!q.transfer(t, 0, 1));
        assert!(q.claim(t, 0) && q.finish(t, 0));
        assert!(q.enqueue(0, 0).is_none() && q.invariant());
    }

    #[test]
    fn concurrent_claim_transfer_cancel() {
        let q = ReadyLanes::<1, 2, 1>::new([0, 0], 2);
        for _ in 0..256 {
            let t = q.enqueue(0, 0).unwrap();
            let gate = Barrier::new(3);
            let (moved, claimed, cancelled) = std::thread::scope(|s| {
                let a = s.spawn(|| {
                    gate.wait();
                    q.transfer(t, 0, 1)
                });
                let b = s.spawn(|| {
                    gate.wait();
                    q.claim(t, 0)
                });
                let c = s.spawn(|| {
                    gate.wait();
                    q.cancel(t)
                });
                (a.join().unwrap(), b.join().unwrap(), c.join().unwrap())
            });
            assert_ne!(claimed, cancelled);
            assert!(!(moved && claimed));
            if claimed {
                assert!(q.finish(t, 0));
            }
            assert!(q.invariant());
        }
    }
}
