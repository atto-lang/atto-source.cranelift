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
/// Coherent diagnostic credits, not admission or physical I/O authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceSnapshot {
    pub capacity: usize, pub free: usize, pub reserved: usize,
    pub ready: usize, pub running: usize, pub retired: usize,
    pub sealed: bool, pub drained: bool,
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
    /// Stable logical ledger predicate, not physical I/O retirement.
    pub fn sealed_and_drained(&self) -> Result<bool, Error> {
        let s = self.state.lock().map_err(|_| Error::Poisoned)?;
        Ok(s.sealed && s.live == 0 && !s.active)
    }
    pub fn resource_snapshot(&self) -> Result<ResourceSnapshot, Error> {
        let s = self.state.lock().map_err(|_| Error::Poisoned)?;
        let running = usize::from(s.active);
        Ok(ResourceSnapshot {
            capacity: s.slots.len(), free: s.free.len(),
            reserved: s.live - s.queued - running, ready: s.queued, running,
            retired: s.slots.len() - s.free.len() - s.live,
            sealed: s.sealed, drained: s.sealed && s.live == 0 && !s.active,
        })
    }
    // Advisory owner-only availability, not an execution lease.
    pub fn can_dispatch_here(&self) -> Result<bool, Error> {
        if thread::current().id() != self.owner { return Ok(false); }
        let s = self.state.lock().map_err(|_| Error::Poisoned)?;
        Ok(!s.active)
    }
    pub fn run_one(&self, timeout: Duration, consume: impl FnOnce(u64)) -> Result<Outcome, Error> {
        if thread::current().id() != self.owner { return Ok(Outcome::Foreign); }
        let mut s = self.state.lock().map_err(|_| Error::Poisoned)?;
        if s.active { return Ok(Outcome::Busy); }
        // The predicate and claim use one lock. An immediate outcome must
        // not enter the timed wait (in particular with a huge timeout).
        if s.queued == 0 && !(s.sealed && s.live == 0) && !timeout.is_zero() {
            (s, _) = self.changed.wait_timeout_while(s, timeout,
                |s| s.queued == 0 && !(s.sealed && s.live == 0)).map_err(|_| Error::Poisoned)?;
        }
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

    #[test]
    fn differential_ledger_and_dispatch_guard() {
        #[derive(Clone)]
        struct Cell { phase: u8, generation: u64, stamp: usize, ticket: usize, value: u64 }
        let mut decisions = 0usize;
        for capacity in [1usize, 2, 4, 8] {
            for seed in [0u64, (1u64<<63)-2, u64::MAX-3, u64::MAX] {
                for trial in 0..8u32 {
                    let pump=OwnerCompletionPump::with_seed(capacity,u64::MAX,seed).unwrap();
                    assert!(pump.can_dispatch_here().unwrap());
                    thread::scope(|scope| {
                        scope.spawn(|| assert!(!pump.can_dispatch_here().unwrap())).join().unwrap();
                    });
                    let mut slots: Vec<Cell>=(0..capacity).map(|i|Cell{phase:0,generation:seed,stamp:capacity-i,ticket:usize::MAX,value:0}).collect();
                    let mut stamp=capacity;
                    let mut ready=std::collections::VecDeque::<usize>::new();
                    let mut tickets:Vec<Option<Ticket>>=Vec::new();
                    let mut rng=0x9e3779b9u32^(capacity as u32)^trial.wrapping_mul(0x45d9f3b);
                    let mut random=||{rng^=rng<<13;rng^=rng>>17;rng^=rng<<5;rng};
                    let mut sealed=false;
                    for step in 0..512 {
                        if step==480 {pump.seal().unwrap();sealed=true;}
                        let op=random()%7;
                        let id=if tickets.is_empty(){0}else{random() as usize%tickets.len()};
                        let value=(u64::from(random())<<32)|u64::from(random());
                        if op<2 {
                            let chosen=if sealed{None}else{slots.iter().enumerate().filter(|(_,s)|s.phase==0&&s.generation!=u64::MAX).max_by_key(|(_,s)|s.stamp).map(|(i,_)|i)};
                            let actual=pump.reserve().unwrap();
                            assert_eq!(actual.is_some(),chosen.is_some());
                            if let Some(i)=chosen{
                                let s=&mut slots[i];s.phase=1;s.generation+=1;s.ticket=tickets.len();
                                let t=actual.as_ref().unwrap();assert_eq!((t.slot,t.generation),(i,s.generation));
                            }
                            tickets.push(actual);
                        }else if op==2||op==3 {
                            let chosen=slots.iter().position(|s|s.phase==1&&s.ticket==id);
                            let actual=tickets.get(id).and_then(Option::as_ref).is_some_and(|t|if op==2{pump.complete(t,value).unwrap()}else{pump.cancel(t).unwrap()});
                            assert_eq!(actual,chosen.is_some());
                            if let Some(i)=chosen{
                                if op==2{slots[i].phase=2;slots[i].value=value;ready.push_back(i);}
                                else{stamp+=1;slots[i].phase=0;slots[i].stamp=stamp;}
                            }
                        }else{
                            let chosen=ready.pop_front();
                            let expected=if chosen.is_some(){Outcome::Ran}else if sealed&&slots.iter().all(|s|s.phase==0){Outcome::Drained}else{Outcome::Timeout};
                            let actual=pump.run_one(Duration::ZERO,|v|{
                                assert_eq!(v,slots[chosen.unwrap()].value);
                                assert!(!pump.can_dispatch_here().unwrap());
                                assert_eq!(pump.run_one(Duration::ZERO, |_|panic!("nested")).unwrap(),Outcome::Busy);
                            }).unwrap();
                            assert_eq!(actual,expected);
                            if let Some(i)=chosen{stamp+=1;slots[i].phase=0;slots[i].stamp=stamp;}
                            assert!(pump.can_dispatch_here().unwrap());
                        }
                        decisions+=1;
                    }
                    pump.seal().unwrap();
                    for (id,t) in tickets.iter().enumerate(){
                        let chosen=slots.iter().position(|s|s.phase==1&&s.ticket==id);
                        let actual=t.as_ref().is_some_and(|t|pump.cancel(t).unwrap());
                        assert_eq!(actual,chosen.is_some());
                        if let Some(i)=chosen{slots[i].phase=0;}
                    }
                    while let Some(i)=ready.pop_front(){
                        assert_eq!(pump.run_one(Duration::ZERO,|v|assert_eq!(v,slots[i].value)).unwrap(),Outcome::Ran);
                        slots[i].phase=0;
                    }
                    assert_eq!(pump.run_one(Duration::ZERO, |_|panic!("drained")).unwrap(),Outcome::Drained);
                    assert!(pump.can_dispatch_here().unwrap());
                }
            }
        }
        let pump=OwnerCompletionPump::new(1).unwrap();
        let t=pump.reserve().unwrap().unwrap();assert!(pump.complete(&t,1).unwrap());
        assert!(catch_unwind(AssertUnwindSafe(||pump.run_one(Duration::ZERO, |_| {
            assert!(!pump.can_dispatch_here().unwrap());panic!("callback");
        }))).is_err());
        assert!(pump.can_dispatch_here().unwrap());
        assert_eq!(decisions,65536);
        println!("RUST_OWNER_DIFFERENTIAL_PASS decisions=65536 scenarios=128");
    }

}

#[cfg(test)]
mod seal_parity_tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    #[test]
    fn seal_conserves_all_accepted_work() {
        let p = OwnerCompletionPump::new(1).unwrap();
        assert!(!p.sealed_and_drained().unwrap());
        let ticket = p.reserve().unwrap().unwrap();
        p.seal().unwrap();
        assert!(!p.sealed_and_drained().unwrap());
        assert!(p.reserve().unwrap().is_none());
        assert!(p.complete(&ticket,42).unwrap());
        assert!(!p.sealed_and_drained().unwrap());
        assert_eq!(p.run_one(Duration::ZERO, |v| {
            assert_eq!(v,42);
            assert!(!p.sealed_and_drained().unwrap());
        }).unwrap(),Outcome::Ran);
        assert!(p.sealed_and_drained().unwrap());
        for _ in 0..128 {
            let p = OwnerCompletionPump::new(8).unwrap();
            let anchor=p.reserve().unwrap().unwrap();
            let go=AtomicBool::new(false);
            let accepted=AtomicUsize::new(0);
            let cancelled=AtomicUsize::new(0);
            let published=AtomicUsize::new(0);
            let expected=std::array::from_fn::<_,17,_>(|_|AtomicBool::new(false));
            thread::scope(|s|{
                for id in 0..2 {
                    let (p,go,accepted,cancelled,published,expected)=(&p,&go,&accepted,&cancelled,&published,&expected);
                    s.spawn(move || {
                        while !go.load(Ordering::Acquire) {thread::yield_now();}
                        for i in 0..8 {
                            if let Some(t)=p.reserve().unwrap(){
                                accepted.fetch_add(1,Ordering::Relaxed);
                                if i%2==0 {
                                    assert!(p.cancel(&t).unwrap());
                                    cancelled.fetch_add(1,Ordering::Relaxed);
                                } else {
                                    let value=1+id*8+i;
                                    assert!(p.complete(&t,value as u64).unwrap());
                                    expected[value].store(true,Ordering::Relaxed);
                                    published.fetch_add(1,Ordering::Relaxed);
                                }
                            }
                        }
                    });
                }
                s.spawn(||{while !go.load(Ordering::Acquire){thread::yield_now();}p.seal().unwrap();});
                go.store(true,Ordering::Release);
            });
            assert!(!p.sealed_and_drained().unwrap());
            assert!(p.reserve().unwrap().is_none());
            assert!(p.complete(&anchor,0).unwrap());
            expected[0].store(true,Ordering::Relaxed);
            let mut seen=[false;17];
            let mut received=0;
            while p.run_one(Duration::ZERO, |v| {
                let i=v as usize;
                assert!(i<17 && expected[i].load(Ordering::Relaxed) && !seen[i]);
                assert!(!p.sealed_and_drained().unwrap());
                seen[i]=true;
            }).unwrap()==Outcome::Ran {received+=1;}
            assert_eq!(seen,expected.map(|b|b.into_inner()));
            assert_eq!(received,published.load(Ordering::Relaxed)+1);
            assert_eq!(accepted.load(Ordering::Relaxed),cancelled.load(Ordering::Relaxed)+published.load(Ordering::Relaxed));
            assert!(p.sealed_and_drained().unwrap());
            assert!(!p.cancel(&anchor).unwrap());
            p.seal().unwrap();
            assert!(p.sealed_and_drained().unwrap());
        }
    }
}

#[cfg(test)]
mod coherent_snapshot_tests {
    use super::*;
    use std::sync::Barrier;
    fn inv(s: ResourceSnapshot) {
        assert!(s.running <= 1);
        assert_eq!(s.capacity, s.free+s.reserved+s.ready+s.running+s.retired);
        assert_eq!(s.drained,s.sealed && s.reserved+s.ready+s.running==0);
    }
    fn expect(p: &OwnerCompletionPump, credits: [usize;5], sealed: bool, drained: bool) {
        let s=p.resource_snapshot().unwrap(); inv(s);
        assert_eq!([s.free,s.reserved,s.ready,s.running,s.retired],credits);
        assert_eq!((s.sealed,s.drained),(sealed,drained));
    }
    #[test]
    fn coherent_snapshot_exhaustion_and_concurrent_samples() {
        let p=OwnerCompletionPump::with_seed(2,u64::MAX,u64::MAX-1).unwrap();
        expect(&p,[2,0,0,0,0],false,false);
        let a=p.reserve().unwrap().unwrap();let b=p.reserve().unwrap().unwrap();
        expect(&p,[0,2,0,0,0],false,false);
        assert!(p.cancel(&a).unwrap());expect(&p,[0,1,0,0,1],false,false);
        assert!(p.complete(&b,7).unwrap());expect(&p,[0,0,1,0,1],false,false);
        p.seal().unwrap();expect(&p,[0,0,1,0,1],true,false);
        assert_eq!(p.run_one(Duration::ZERO,|v|{assert_eq!(v,7);expect(&p,[0,0,0,1,1],true,false);}).unwrap(),Outcome::Ran);
        expect(&p,[0,0,0,0,2],true,true);
        let exhausted=OwnerCompletionPump::with_seed(2,u64::MAX,u64::MAX).unwrap();
        expect(&exhausted,[0,0,0,0,2],false,false);
        for _ in 0..32 {
            let q=OwnerCompletionPump::new(8).unwrap();let anchor=q.reserve().unwrap().unwrap();
            let start=Barrier::new(3);
            thread::scope(|s|{
                for _ in 0..2 {
                    s.spawn(||{
                        start.wait();
                        for _ in 0..1024 {
                            if let Some(t)=q.reserve().unwrap(){assert!(q.cancel(&t).unwrap());}
                            inv(q.resource_snapshot().unwrap());
                        }
                    });
                }
                start.wait();
                for i in 0..1024 {
                    if i==512 {q.seal().unwrap();}
                    let sample=q.resource_snapshot().unwrap();inv(sample);
                    assert!(!sample.drained && sample.reserved>=1);
                }
            });
            expect(&q,[7,1,0,0,0],true,false);
            assert!(q.complete(&anchor,1).unwrap());
            assert_eq!(q.run_one(Duration::ZERO,|_|expect(&q,[7,0,0,1,0],true,false)).unwrap(),Outcome::Ran);
            expect(&q,[8,0,0,0,0],true,true);
        }
        println!("RUST_SNAPSHOT_PASS samples=98304 rounds=32");
    }
}

#[cfg(test)]
mod active_snapshot_overlap_tests {
    use super::*;
    use std::sync::mpsc::sync_channel;
    use std::panic::{catch_unwind,AssertUnwindSafe};
    const WAIT:Duration=Duration::from_secs(5);
    fn expect(p:&OwnerCompletionPump,credits:[usize;5],sealed:bool){
        let s=p.resource_snapshot().unwrap();
        assert_eq!([s.free,s.reserved,s.ready,s.running,s.retired],credits);
        assert_eq!(s.capacity,credits.iter().sum::<usize>());
        assert_eq!(s.sealed,sealed);
        assert_eq!(s.drained,sealed&&s.reserved+s.ready+s.running==0);
    }
    #[test]
    fn active_snapshot_overlap_and_unwind(){
        let mut cases=0;
        for n in [1,2,4]{
            for last in [false,true]{for fault in [false,true]{for seal in [false,true]{
                for _ in 0..64{
                    let p=OwnerCompletionPump::with_seed(n,2,if last{1}else{0}).unwrap();
                    let first=p.reserve().unwrap().unwrap();
                    assert!(p.complete(&first,7).unwrap());
                    let (entered,entry)=sync_channel(0);
                    let (finished,done)=sync_channel(0);
                    thread::scope(|scope|{
                        let (pump,ticket)=(&p,&first);
                        let worker=scope.spawn(move ||{
                            entry.recv_timeout(WAIT).unwrap();
                            expect(pump,[n-1,0,0,1,0],false);
                            assert_eq!(pump.run_one(Duration::ZERO,|_|panic!("foreign callback")),Ok(Outcome::Foreign));
                            let mut others=Vec::new();
                            for _ in 1..n{others.push(pump.reserve().unwrap().unwrap());}
                            expect(pump,[0,n-1,0,1,0],false);
                            assert!(pump.reserve().unwrap().is_none());
                            assert!(!pump.cancel(ticket).unwrap()&&!pump.complete(ticket,99).unwrap());
                            if seal{pump.seal().unwrap();}
                            for (i,t) in others.iter().enumerate(){assert!(pump.complete(t,8+i as u64).unwrap());}
                            expect(pump,[0,0,n-1,1,0],seal);
                            finished.send(()).unwrap();
                        });
                        let result=catch_unwind(AssertUnwindSafe(||p.run_one(Duration::ZERO,|v|{
                            assert_eq!(v,7);entered.send(()).unwrap();done.recv_timeout(WAIT).unwrap();
                            expect(&p,[0,0,n-1,1,0],seal);
                            assert_eq!(p.run_one(Duration::ZERO,|_|panic!("nested")),Ok(Outcome::Busy));
                            assert!(p.reserve().unwrap().is_none());
                            if fault{std::panic::panic_any(17u8);}
                        })));
                        worker.join().unwrap();
                        if fault{assert_eq!(result.unwrap_err().downcast_ref::<u8>(),Some(&17));}
                        else{assert_eq!(result.unwrap().unwrap(),Outcome::Ran);}
                    });
                    expect(&p,[usize::from(!last),0,n-1,0,usize::from(last)],seal);
                    assert!(!p.complete(&first,99).unwrap()&&!p.cancel(&first).unwrap());
                    for i in 1..n{assert_eq!(p.run_one(Duration::ZERO,|v|assert_eq!(v,7+i as u64)).unwrap(),Outcome::Ran);}
                    p.seal().unwrap();
                    expect(&p,[if last{0}else{n},0,0,0,if last{n}else{0}],true);
                    cases+=1;
                }
            }}}
        }
        assert_eq!(cases,1536);
        println!("RUST_ACTIVE_SNAPSHOT_OVERLAP_PASS cases={cases}");
    }
}

// Shared two-pump sealed drain matrix; host reference, not guest execution.
#[cfg(test)]
mod composed_drain_tests {
    use super::*;
    fn rank(p: &OwnerCompletionPump) -> usize {
        let s = p.resource_snapshot().unwrap();
        assert!(s.sealed && s.running <= 1);
        assert_eq!(s.capacity, s.free+s.reserved+s.ready+s.running+s.retired);
        let r=3*s.reserved+2*s.ready+s.running;
        assert_eq!(s.drained,r==0);
        r
    }
    #[test]
    fn composed_sealed_drain_peer_isolation() {
        let (mut histories,mut steps,mut claims)=(0,0,0);
        for roles in 0..2 { for cancels in 0..16 { for mask in 0u32..256 {
            if mask.count_ones()!=4 {continue;}
            let p=[OwnerCompletionPump::new(2).unwrap(),OwnerCompletionPump::new(2).unwrap()];
            let t=p.each_ref().map(|pump|[pump.reserve().unwrap().unwrap(),pump.reserve().unwrap().unwrap()]);
            for pump in &p {pump.seal().unwrap();assert_eq!(rank(pump),6);}
            let (mut pos,mut delivered)=([0usize;2],[0usize;2]);
            for k in 0..8 {
                let i=(((mask>>k)&1) as usize)^roles;
                let j=1-i;
                let op=pos[i];pos[i]+=1;
                let (before,peer)=(rank(&p[i]),rank(&p[j]));
                assert!(p[i].reserve().unwrap().is_none());
                assert!(!p[i].complete(&t[j][0],999).unwrap());
                assert!(!p[i].cancel(&t[j][0]).unwrap());
                assert_eq!((rank(&p[i]),rank(&p[j])),(before,peer));
                if op<2 {
                    if (cancels>>(2*i+op))&1!=0 {
                        assert!(p[i].cancel(&t[i][op]).unwrap());
                        assert_eq!(rank(&p[i])+3,before);
                    } else {
                        assert!(p[i].complete(&t[i][op],(10*i+op) as u64).unwrap());
                        assert_eq!(rank(&p[i])+1,before);
                    }
                } else {
                    let mut expected=delivered[i];
                    while expected<2 && (cancels>>(2*i+expected))&1!=0 {expected+=1;}
                    let out=p[i].run_one(Duration::ZERO,|v|{
                        assert!(expected<2);
                        assert_eq!(v,(10*i+expected) as u64);
                        assert_eq!(rank(&p[i])+1,before);
                        assert_eq!(rank(&p[j]),peer);
                        assert!(!p[i].sealed_and_drained().unwrap());
                        claims+=1;delivered[i]=expected+1;
                    }).unwrap();
                    if expected==2 {assert_eq!(out,Outcome::Drained);assert_eq!((rank(&p[i]),before),(0,0));}
                    else {assert_eq!(out,Outcome::Ran);assert_eq!(rank(&p[i])+2,before);}
                }
                assert_eq!(rank(&p[j]),peer);
                steps+=1;
            }
            for i in 0..2 {
                assert_eq!(rank(&p[i]),0);
                assert!(p[i].sealed_and_drained().unwrap());
                for ticket in &t[i] {
                    assert!(!p[i].cancel(ticket).unwrap());
                    assert!(!p[i].complete(ticket,999).unwrap());
                }
            }
            histories+=1;
        }}}
        assert_eq!((histories,steps,claims),(2240,17920,4480));
        println!("RUST_COMPOSED_DRAIN_PASS histories={histories} steps={steps} claims={claims} guest=no");
    }
}
