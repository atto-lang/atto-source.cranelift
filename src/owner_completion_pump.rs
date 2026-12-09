//! Standalone host reference: fixed owner, bounded reservations, FIFO completion.
//! Allocates tables only at construction; blocking mutex/condition variable.
//! No guest entry authority, external I/O cancellation or physical retirement.
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, ThreadId};
use std::time::Duration;

#[derive(Clone)]
pub struct Ticket {
    identity: Arc<()>,
    slot: usize,
    generation: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome { Ran, Timeout, Drained, Foreign, Busy }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error { InvalidCapacity, Poisoned }
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase { Free, Reserved, Ready, Running }
struct Slot { generation: u64, value: u64, phase: Phase }
struct State {
    slots: Vec<Slot>,
    free: Vec<usize>,
    ready: Vec<usize>,
    head: usize,
    tail: usize,
    queued: usize,
    live: usize,
    active: bool,
    sealed: bool,
    generation_limit: u64,
}
impl State {
    fn valid(&self, t: &Ticket) -> bool {
        self.slots.get(t.slot).is_some_and(|s| s.generation == t.generation)
    }
    fn release(&mut self, i: usize) {
        let s = &mut self.slots[i];
        s.phase = Phase::Free;
        s.value = 0;
        if s.generation < self.generation_limit { self.free.push(i); }
        self.live -= 1;
    }
}
pub struct OwnerCompletionPump {
    owner: ThreadId,
    identity: Arc<()>,
    state: Mutex<State>,
    changed: Condvar,
}
struct Active<'a> { pump: &'a OwnerCompletionPump, slot: usize }
impl Drop for Active<'_> {
    fn drop(&mut self) {
        // If an internal panic poisoned the lock, leave the pump failed closed.
        // User callbacks run outside the lock, so their unwind does not poison it.
        if let Ok(mut s) = self.pump.state.lock() {
            s.release(self.slot);
            s.active = false;
            drop(s);
            self.pump.changed.notify_one();
        }
    }
}
impl OwnerCompletionPump {
    pub fn new(capacity: usize) -> Result<Self, Error> {
        Self::with_limit(capacity, u64::MAX)
    }
    fn with_limit(capacity: usize, generation_limit: u64) -> Result<Self, Error> {
        Self::with_seed(capacity, generation_limit, 0)
    }
    fn with_seed(capacity: usize, generation_limit: u64, initial_generation: u64) -> Result<Self, Error> {
        if !(1..=65536).contains(&capacity) || generation_limit == 0 || initial_generation > generation_limit {
            return Err(Error::InvalidCapacity);
        }
        let mut free = Vec::with_capacity(capacity);
        if initial_generation < generation_limit { free.extend((0..capacity).rev()); }
        let slots = (0..capacity).map(|_| Slot { generation: initial_generation, value: 0, phase: Phase::Free }).collect();
        Ok(Self { owner: thread::current().id(), identity: Arc::new(()),
            state: Mutex::new(State { slots, free, ready: vec![0; capacity],
                head: 0, tail: 0, queued: 0, live: 0, active: false,
                sealed: false, generation_limit }), changed: Condvar::new() })
    }
    pub fn reserve(&self) -> Result<Option<Ticket>, Error> {
        let mut s = self.state.lock().map_err(|_| Error::Poisoned)?;
        if s.sealed { return Ok(None); }
        let Some(i) = s.free.pop() else { return Ok(None); };
        let slot = &mut s.slots[i];
        slot.generation += 1;
        slot.phase = Phase::Reserved;
        let generation = slot.generation;
        s.live += 1;
        Ok(Some(Ticket { identity: self.identity.clone(), slot: i, generation }))
    }
    pub fn complete(&self, ticket: &Ticket, value: u64) -> Result<bool, Error> {
        let mut s = self.state.lock().map_err(|_| Error::Poisoned)?;
        if !Arc::ptr_eq(&ticket.identity, &self.identity) || !s.valid(ticket)
            || s.slots[ticket.slot].phase != Phase::Reserved { return Ok(false); }
        let i = ticket.slot;
        s.slots[i].phase = Phase::Ready;
        s.slots[i].value = value;
        let tail = s.tail;
        s.ready[tail] = i;
        s.tail = (tail + 1) % s.ready.len();
        s.queued += 1;
        drop(s);
        self.changed.notify_one();
        Ok(true)
    }
    pub fn cancel(&self, ticket: &Ticket) -> Result<bool, Error> {
        let mut s = self.state.lock().map_err(|_| Error::Poisoned)?;
        if !Arc::ptr_eq(&ticket.identity, &self.identity) || !s.valid(ticket)
            || s.slots[ticket.slot].phase != Phase::Reserved { return Ok(false); }
        s.release(ticket.slot);
        drop(s);
        self.changed.notify_one();
        Ok(true)
    }
    pub fn seal(&self) -> Result<(), Error> {
        let mut s = self.state.lock().map_err(|_| Error::Poisoned)?;
        s.sealed = true;
        drop(s);
        self.changed.notify_one();
        Ok(())
    }
    pub fn run_one(&self, timeout: Duration, consume: impl FnOnce(u64)) -> Result<Outcome, Error> {
        if thread::current().id() != self.owner { return Ok(Outcome::Foreign); }
        let s = self.state.lock().map_err(|_| Error::Poisoned)?;
        if s.active { return Ok(Outcome::Busy); }
        let (mut s, _) = self.changed.wait_timeout_while(s, timeout,
            |s| s.queued == 0 && !(s.sealed && s.live == 0)).map_err(|_| Error::Poisoned)?;
        if s.queued == 0 {
            return Ok(if s.sealed && s.live == 0 { Outcome::Drained } else { Outcome::Timeout });
        }
        let i = s.ready[s.head];
        s.head = (s.head + 1) % s.ready.len();
        s.queued -= 1;
        let value = s.slots[i].value;
        s.slots[i].phase = Phase::Running;
        s.active = true;
        drop(s);
        let _active = Active { pump: self, slot: i };
        consume(value);
        Ok(Outcome::Ran)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::sync::atomic::{AtomicUsize, Ordering};
    const WAIT: Duration = Duration::from_secs(2);
    #[test]
    fn lifecycle_and_exhaustion() {
        assert!(matches!(OwnerCompletionPump::new(0), Err(Error::InvalidCapacity)));
        let p = OwnerCompletionPump::with_limit(1, 3).unwrap();
        let other = OwnerCompletionPump::new(1).unwrap();
        let a = p.reserve().unwrap().unwrap();
        assert!(p.reserve().unwrap().is_none());
        assert!(!other.complete(&a, 1).unwrap());
        assert!(!other.cancel(&a).unwrap());
        assert!(p.cancel(&a).unwrap());
        let b = p.reserve().unwrap().unwrap();
        assert!(!p.complete(&a, 2).unwrap());
        assert!(p.complete(&b, 42).unwrap());
        assert!(!p.complete(&b, 43).unwrap());
        assert!(!p.cancel(&b).unwrap());
        assert_eq!(p.run_one(Duration::ZERO, |v| {
            assert_eq!(v, 42);
            assert!(p.reserve().unwrap().is_none());
            assert_eq!(p.run_one(Duration::ZERO, |_| panic!("nested")).unwrap(), Outcome::Busy);
        }).unwrap(), Outcome::Ran);
        let c = p.reserve().unwrap().unwrap();
        p.seal().unwrap();
        assert_eq!(p.run_one(Duration::ZERO, |_| panic!("premature")).unwrap(), Outcome::Timeout);
        assert!(p.complete(&c, 9).unwrap());
        assert!(catch_unwind(AssertUnwindSafe(|| p.run_one(Duration::ZERO, |_| panic!("callback")))).is_err());
        assert_eq!(p.run_one(Duration::ZERO, |_| panic!("extra")).unwrap(), Outcome::Drained);
        assert!(p.reserve().unwrap().is_none());
        assert!(!p.complete(&c, 3).unwrap());
        let e = OwnerCompletionPump::with_limit(1, 1).unwrap();
        let x = e.reserve().unwrap().unwrap();
        assert!(e.cancel(&x).unwrap());
        assert!(e.reserve().unwrap().is_none());
        e.seal().unwrap();
        assert_eq!(e.run_one(Duration::ZERO, |_| panic!("extra")).unwrap(), Outcome::Drained);
    }
    #[test]
    fn races_and_foreign_owner() {
        for _ in 0..256 {
            let p = Arc::new(OwnerCompletionPump::new(1).unwrap());
            let t = p.reserve().unwrap().unwrap();
            let wins = Arc::new(AtomicUsize::new(0));
            let (a, b, w, v, x, y) = (p.clone(), p.clone(), wins.clone(), wins.clone(), t.clone(), t);
            let j = thread::spawn(move || { if a.complete(&x, 7).unwrap() { w.fetch_add(1, Ordering::Relaxed); } });
            let k = thread::spawn(move || {
                assert_eq!(b.run_one(Duration::ZERO, |_| panic!("foreign")).unwrap(), Outcome::Foreign);
                if b.cancel(&y).unwrap() { v.fetch_add(1, Ordering::Relaxed); }
            });
            j.join().unwrap(); k.join().unwrap();
            assert_eq!(wins.load(Ordering::Relaxed), 1);
            p.seal().unwrap();
            assert!(matches!(p.run_one(Duration::ZERO, |v| assert_eq!(v, 7)).unwrap(), Outcome::Ran | Outcome::Drained));
            assert_eq!(p.run_one(Duration::ZERO, |_| panic!("extra")).unwrap(), Outcome::Drained);
        }
    }
    #[test]
    fn concurrent_fifo() {
        let p = Arc::new(OwnerCompletionPump::new(8).unwrap());
        let mut workers = Vec::new();
        for id in 0..4u64 {
            let p = p.clone();
            workers.push(thread::spawn(move || {
                for n in 1..=5000u64 {
                    loop {
                        if let Some(t) = p.reserve().unwrap() {
                            assert!(p.complete(&t, (id << 32) | n).unwrap());
                            break;
                        }
                        thread::yield_now();
                    }
                }
            }));
        }
        let mut seen = [0u64; 4];
        for _ in 0..20000 {
            assert_eq!(p.run_one(WAIT, |v| {
                let id = (v >> 32) as usize;
                assert!(id < 4);
                seen[id] += 1;
                assert_eq!(v & 0xffff_ffff, seen[id]);
            }).unwrap(), Outcome::Ran);
        }
        for worker in workers { worker.join().unwrap(); }
        assert_eq!(seen, [5000; 4]);
        p.seal().unwrap();
        assert_eq!(p.run_one(Duration::ZERO, |_| panic!("extra")).unwrap(), Outcome::Drained);
    }
    #[test]
    fn free_index_full_width_and_churn() {
        let p = OwnerCompletionPump::with_seed(1, u64::MAX, (1u64 << 63) - 2).unwrap();
        let a = p.reserve().unwrap().unwrap();
        assert!(p.cancel(&a).unwrap());
        let b = p.reserve().unwrap().unwrap();
        assert!(!p.complete(&a, 99).unwrap() && p.cancel(&b).unwrap());
        let c = p.reserve().unwrap().unwrap();
        assert_eq!(c.generation, (1u64 << 63) + 1);
        assert!(p.complete(&c, 42).unwrap());
        assert_eq!(p.run_one(Duration::ZERO, |v| assert_eq!(v, 42)).unwrap(), Outcome::Ran);
        let e = OwnerCompletionPump::with_seed(2, u64::MAX, u64::MAX - 1).unwrap();
        let x = e.reserve().unwrap().unwrap();
        let y = e.reserve().unwrap().unwrap();
        assert_eq!((x.generation,y.generation), (u64::MAX,u64::MAX));
        assert!(e.reserve().unwrap().is_none());
        assert!(e.cancel(&x).unwrap() && e.complete(&y, 7).unwrap());
        assert!(e.reserve().unwrap().is_none());
        assert_eq!(e.run_one(Duration::ZERO, |v| assert_eq!(v, 7)).unwrap(), Outcome::Ran);
        assert!(e.reserve().unwrap().is_none());
        assert!(!e.complete(&x, 9).unwrap() && !e.cancel(&y).unwrap());
        e.seal().unwrap();
        assert_eq!(e.run_one(Duration::ZERO, |_| panic!("extra")).unwrap(), Outcome::Drained);
        let none = OwnerCompletionPump::with_seed(2, u64::MAX, u64::MAX).unwrap();
        assert!(none.reserve().unwrap().is_none());
        none.seal().unwrap();
        assert_eq!(none.run_one(Duration::ZERO, |_| panic!("extra")).unwrap(), Outcome::Drained);
        let pump = OwnerCompletionPump::new(64).unwrap();
        let mut old: Vec<Ticket> = Vec::new();
        for _ in 0..1024 {
            let tickets: Vec<Ticket> = (0..64).map(|_| pump.reserve().unwrap().unwrap()).collect();
            assert!(pump.reserve().unwrap().is_none());
            for t in &old { assert!(!pump.complete(t,99).unwrap() && !pump.cancel(t).unwrap()); }
            for (i,t) in tickets.iter().enumerate() {
                if i%2 == 0 { assert!(pump.cancel(t).unwrap()); }
                else { assert!(pump.complete(t,i as u64).unwrap()); }
            }
            for i in (1..64).step_by(2) {
                assert_eq!(pump.run_one(Duration::ZERO, |v| assert_eq!(v,i)).unwrap(), Outcome::Ran);
            }
            old = tickets;
        }
        pump.seal().unwrap();
        assert_eq!(pump.run_one(Duration::ZERO, |_| panic!("extra")).unwrap(), Outcome::Drained);
        println!("RUST_OWNER_FREE_INDEX_PASS reservations=65536 boundary_cases=3");
    }

}
