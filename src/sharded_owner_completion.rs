//! Standalone experimental sharded host reference. Fixed route per producer,
//! independent bounded shard ledgers, one callback owner, round-robin ready scan.
//! Local FIFO only; no global FIFO, producer fairness or lock-free claim.
#[allow(dead_code)]
#[path="owner_completion_pump.rs"]
pub mod pump;
pub use pump::{Error,Outcome};
use std::sync::{Mutex,Condvar,atomic::{AtomicBool,AtomicU64,AtomicUsize,Ordering}};
use std::thread::{self,ThreadId};
use std::time::{Duration,Instant};

#[derive(Clone)]
pub struct ShardedTicket { shard:usize, inner:pump::Ticket }
pub struct ShardedOwnerCompletion {
    owner:ThreadId,
    shards:Vec<pump::OwnerCompletionPump>,
    // High bit closes admission; lower bits count in-flight reserve calls.
    // Seal waits for admitted calls before sealing local ledgers.
    admission:Vec<PaddedAdmission>,
    closing:AtomicBool,
    seal_gate:Mutex<()>,
    // Ready bit transitions are serialized with each shard ledger's queue edges.
    ready:AtomicU64,
    all_sealed:AtomicBool,
    dirty:AtomicBool,
    waiting:AtomicBool,
    wait_gate:Mutex<()>,
    changed:Condvar,
    active:AtomicBool,
    cursor:AtomicUsize,
}
const CLOSED:u64=1<<63;
// Conservative separation of independently written admission counters.
#[repr(align(128))]
struct PaddedAdmission(AtomicU64);
struct Admission<'a>(&'a AtomicU64);
impl Drop for Admission<'_>{fn drop(&mut self){self.0.fetch_sub(1,Ordering::AcqRel);}}
struct Active<'a>(&'a AtomicBool);
impl Drop for Active<'_>{fn drop(&mut self){self.0.store(false,Ordering::Release);}}
/// Initialization-only capacity plan: one slot per shard, then distribute
/// remaining credits by largest remainder. Ties prefer lower shard index.
/// Zero total weight uses equal weights. No live migration or route changes.
pub fn weighted_capacities(total:usize,weights:&[u32])->Result<Vec<usize>,Error>{
    let n=weights.len();
    if n==0||n>64||total<n||total>65536{return Err(Error::InvalidCapacity);}
    let sum:u64=weights.iter().map(|&w|u64::from(w)).sum();
    let denom=if sum==0{n as u64}else{sum};
    let extra=(total-n) as u64;
    let mut caps=vec![1usize;n];
    let mut rank=Vec::with_capacity(n);
    let mut assigned=0usize;
    for (i,&weight) in weights.iter().enumerate(){
        let weight=if sum==0{1}else{u64::from(weight)};
        let product=extra*weight;
        let q=(product/denom) as usize;
        caps[i]+=q;assigned+=q;
        rank.push((product%denom,i));
    }
    rank.sort_unstable_by(|a,b|b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let remaining=total-n-assigned;
    assert!(remaining<n);
    for &(_,i) in rank.iter().take(remaining){caps[i]+=1;}
    Ok(caps)
}
impl ShardedOwnerCompletion {
    pub fn new_weighted(total:usize,weights:&[u32])->Result<Self,Error>{
        Self::new(&weighted_capacities(total,weights)?)
    }
    pub fn new(capacities:&[usize])->Result<Self,Error>{
        if capacities.is_empty()||capacities.len()>64
            ||capacities.iter().any(|&n|n==0||n>65536)
            ||capacities.iter().sum::<usize>()>65536{return Err(Error::InvalidCapacity);}
        let shards=capacities.iter().map(|&n|pump::OwnerCompletionPump::new(n)).collect::<Result<Vec<_>,_>>()?;
        Ok(Self{owner:thread::current().id(),shards,admission:capacities.iter().map(|_|PaddedAdmission(AtomicU64::new(0))).collect(),closing:AtomicBool::new(false),seal_gate:Mutex::new(()),ready:AtomicU64::new(0),all_sealed:AtomicBool::new(false),dirty:AtomicBool::new(false),waiting:AtomicBool::new(false),wait_gate:Mutex::new(()),changed:Condvar::new(),active:AtomicBool::new(false),cursor:AtomicUsize::new(0)})
    }
    fn notify(&self)->Result<(),Error>{
        // SeqCst dirty/waiting handshake: either the owner observes dirty after
        // registration, or the notifier observes waiting and takes the wait gate.
        self.dirty.store(true,Ordering::SeqCst);
        if self.waiting.load(Ordering::SeqCst){
            let _gate=self.wait_gate.lock().map_err(|_|Error::Poisoned)?;
            self.changed.notify_one();
        }
        Ok(())
    }
    fn enter_admission(&self,shard:usize)->Option<Admission<'_>>{
        if self.closing.load(Ordering::SeqCst){return None;}
        let word=&self.admission.get(shard)?.0;
        let mut old=word.load(Ordering::Acquire);
        loop{
            if old>=CLOSED-1{return None;} // closed or saturated; never wrap
            match word.compare_exchange_weak(old,old+1,Ordering::AcqRel,Ordering::Acquire){
                Ok(_)=>{
                    let guard=Admission(word);
                    // A racing global close rejects admission even before this
                    // shard's closed bit is installed. RAII refunds the count.
                    if self.closing.load(Ordering::SeqCst){return None;}
                    return Some(guard);
                },
                Err(now)=>old=now,
            }
        }
    }
    // An invalid route, closed admission, saturation or full local shard returns None; no spill.
    pub fn reserve(&self,shard:usize)->Result<Option<ShardedTicket>,Error>{
        let Some(p)=self.shards.get(shard)else{return Ok(None)};
        let Some(_admission)=self.enter_admission(shard)else{return Ok(None)};
        Ok(p.reserve()?.map(|inner|ShardedTicket{shard,inner}))
    }
    /// Set a logical per-shard admission cap without moving any storage or ticket.
    /// Existing reservations, queued items and active callbacks retain their credit.
    pub fn set_admission_limit(&self,shard:usize,limit:usize)->Result<bool,Error>{
        if thread::current().id()!=self.owner||self.closing.load(Ordering::SeqCst){return Ok(false);}
        let p=self.shards.get(shard).ok_or(Error::InvalidCapacity)?;
        // Local mutex serializes update against reserve and local seal.
        // A racing update may linearize before its local seal; no admission reopens.
        p.set_admission_limit(limit)
    }
    /// Physical capacity, logical limit, live debt, ready queue depth.
    pub fn admission_snapshot(&self,shard:usize)->Result<(usize,usize,usize,usize),Error>{
        self.shards.get(shard).ok_or(Error::InvalidCapacity)?.admission_snapshot()
    }
    pub fn complete(&self,t:&ShardedTicket,value:u64)->Result<bool,Error>{
        let Some(p)=self.shards.get(t.shard)else{return Ok(false)};
        let (accepted,became_ready)=p.complete_with_hint(&t.inner,value,Some((&self.ready,1u64<<t.shard)))?;
        if became_ready{self.notify()?;}Ok(accepted)
    }
    pub fn cancel(&self,t:&ShardedTicket)->Result<bool,Error>{
        let Some(p)=self.shards.get(t.shard)else{return Ok(false)};
        let accepted=p.cancel(&t.inner)?;
        if accepted{self.notify()?;}Ok(accepted)
    }
    pub fn seal(&self)->Result<(),Error>{
        let _seal=self.seal_gate.lock().map_err(|_|Error::Poisoned)?;
        if self.all_sealed.load(Ordering::Acquire){return Ok(());}
        self.closing.store(true,Ordering::SeqCst);
        for a in &self.admission{a.0.fetch_or(CLOSED,Ordering::AcqRel);}
        // Cold-path drain: a stalled admitted producer can delay seal.
        // No fairness or bounded wall-clock seal claim.
        for a in &self.admission{
            while a.0.load(Ordering::Acquire)!=CLOSED{thread::yield_now();}
        }
        for p in &self.shards{p.seal()?;}
        self.all_sealed.store(true,Ordering::Release);
        self.notify()
    }
    pub fn run_one(&self,timeout:Duration,consume:impl FnOnce(u64))->Result<Outcome,Error>{
        if thread::current().id()!=self.owner{return Ok(Outcome::Foreign);}
        if self.active.swap(true,Ordering::AcqRel){return Ok(Outcome::Busy);}
        let _active=Active(&self.active);
        let start=Instant::now();
        let mut consume=Some(consume);
        loop{
            self.dirty.store(false,Ordering::SeqCst);
            let n=self.shards.len();let first=self.cursor.load(Ordering::Relaxed);
            let sealed=self.all_sealed.load(Ordering::Acquire);
            let mut drained=sealed;
            // After sealing, inspect every ledger for outstanding reservations.
            // Otherwise visit only the snapshot of ready hints.
            let mut mask=if sealed{u64::MAX>>(64-n)}else{self.ready.load(Ordering::Acquire)};
            while mask!=0{
                let rotated=mask.rotate_right(first as u32);
                let k=(first+rotated.trailing_zeros() as usize)%64;
                let bit=1u64<<k;
                mask&=!bit;
                // The local ledger serializes last-pop clear versus first-push mark.
                let result=self.shards[k].run_one_with_hint(Duration::ZERO,Some((&self.ready,bit)),|v|{
                    // Advance before calling user code, including panic.
                    self.cursor.store((k+1)%n,Ordering::Relaxed);
                    consume.take().expect("single callback")(v);
                })?;
                match result{
                    Outcome::Ran=>return Ok(Outcome::Ran),
                    Outcome::Drained=>{},
                    Outcome::Timeout=>drained=false,
                    _=>unreachable!("owner and active gate invariant"),
                }
            }
            if drained{return Ok(Outcome::Drained);}
            let left=timeout.saturating_sub(start.elapsed());
            if left.is_zero(){return Ok(Outcome::Timeout);}
            let gate=self.wait_gate.lock().map_err(|_|Error::Poisoned)?;
            self.waiting.store(true,Ordering::SeqCst);
            let result=self.changed.wait_timeout_while(gate,left.min(Duration::from_secs(1)),|_| !self.dirty.load(Ordering::SeqCst));
            self.waiting.store(false,Ordering::SeqCst);
            let (_gate,_)=result.map_err(|_|Error::Poisoned)?;
        }
    }
}

#[cfg(test)]
mod tests{
 use super::*;
 use std::panic::{catch_unwind,AssertUnwindSafe};
 #[test] fn local_fifo_round_robin_and_unwind(){
    assert!(ShardedOwnerCompletion::new(&[]).is_err());
    assert!(ShardedOwnerCompletion::new(&[65536,1]).is_err());
    let p=ShardedOwnerCompletion::new(&[2,2]).unwrap();
    let q=ShardedOwnerCompletion::new(&[2,2]).unwrap();
    assert!(p.reserve(2).unwrap().is_none());
    let a=p.reserve(0).unwrap().unwrap();let b=p.reserve(0).unwrap().unwrap();
    let c=p.reserve(1).unwrap().unwrap();let d=p.reserve(1).unwrap().unwrap();
    assert!(p.reserve(0).unwrap().is_none());
    assert!(!q.complete(&a,99).unwrap());
    assert!(p.complete(&b,2).unwrap());assert!(p.complete(&a,1).unwrap());
    assert!(p.complete(&d,4).unwrap());assert!(p.complete(&c,3).unwrap());
    for expect in [2,4,1,3]{
        assert_eq!(p.run_one(Duration::ZERO,|v|{
            assert_eq!(v,expect);
            assert_eq!(p.run_one(Duration::ZERO,|_|panic!("nested")).unwrap(),Outcome::Busy);
        }).unwrap(),Outcome::Ran);
    }
    let t=p.reserve(0).unwrap().unwrap();assert!(!p.complete(&a,99).unwrap());
    assert!(p.complete(&t,7).unwrap());
    assert!(catch_unwind(AssertUnwindSafe(||p.run_one(Duration::ZERO,|_|panic!("callback")))).is_err());
    let pending=p.reserve(1).unwrap().unwrap();p.seal().unwrap();
    assert!(p.reserve(0).unwrap().is_none()&&p.reserve(1).unwrap().is_none());
    assert_eq!(p.run_one(Duration::ZERO,|_|panic!("premature")).unwrap(),Outcome::Timeout);
    assert!(p.cancel(&pending).unwrap());
    assert_eq!(p.run_one(Duration::ZERO,|_|panic!("extra")).unwrap(),Outcome::Drained);
 }
 #[test] fn shared_notification_and_seal(){
    for route in [0,1,0,1]{
        let p=ShardedOwnerCompletion::new(&[1,1]).unwrap();
        let t=p.reserve(route).unwrap().unwrap();
        thread::scope(|s|{
            s.spawn(||{
                assert_eq!(p.run_one(Duration::ZERO,|_|panic!("foreign")).unwrap(),Outcome::Foreign);
                assert!(p.complete(&t,42).unwrap());
            });
            assert_eq!(p.run_one(Duration::from_secs(2),|v|assert_eq!(v,42)).unwrap(),Outcome::Ran);
        });
        let t=p.reserve(route).unwrap().unwrap();p.seal().unwrap();
        thread::scope(|s|{
            s.spawn(||assert!(p.cancel(&t).unwrap()));
            assert_eq!(p.run_one(Duration::from_secs(2),|_|panic!("extra")).unwrap(),Outcome::Drained);
        });
    }
 }
 #[test] fn concurrent_route_fifo(){
    let p=ShardedOwnerCompletion::new(&[4,4,4,4]).unwrap();
    thread::scope(|s|{
        for id in 0..8u64{let p=&p;s.spawn(move||{
            for seq in 0..1000{
                let t=loop{if let Some(t)=p.reserve(id as usize%4).unwrap(){break t}thread::yield_now();};
                assert!(p.complete(&t,(id<<32)|seq).unwrap());
            }
        });}
        let mut seen=[0u64;8];
        for _ in 0..8000{assert_eq!(p.run_one(Duration::from_secs(5),|v|{
            let id=(v>>32)as usize;assert_eq!(v&0xffff_ffff,seen[id]);seen[id]+=1;
        }).unwrap(),Outcome::Ran);}
        assert_eq!(seen,[1000;8]);
    });
    p.seal().unwrap();assert_eq!(p.run_one(Duration::ZERO,|_|panic!("extra")).unwrap(),Outcome::Drained);
    println!("SHARDED_OWNER_PASS completions=8000 producers=8 shards=4");
 }
 #[test] fn bitmap_sticky_multi_ready_and_high_bit(){
    let p=ShardedOwnerCompletion::new(&[2;64]).unwrap();
    let a=p.reserve(63).unwrap().unwrap();let b=p.reserve(63).unwrap().unwrap();
    let c=p.reserve(0).unwrap().unwrap();
    assert!(p.complete(&a,1).unwrap()&&p.complete(&b,2).unwrap()&&p.complete(&c,3).unwrap());
    for v in [3,1,2]{assert_eq!(p.run_one(Duration::ZERO,|x|assert_eq!(x,v)).unwrap(),Outcome::Ran);}
    assert_eq!(p.run_one(Duration::ZERO,|_|panic!("extra")).unwrap(),Outcome::Timeout);
    let t=p.reserve(63).unwrap().unwrap();
    thread::scope(|s|{
        s.spawn(||assert!(p.complete(&t,42).unwrap()));
        assert_eq!(p.run_one(Duration::from_secs(2),|x|assert_eq!(x,42)).unwrap(),Outcome::Ran);
    });
    p.seal().unwrap();
    assert_eq!(p.run_one(Duration::ZERO,|_|panic!("extra")).unwrap(),Outcome::Drained);
 }

 #[test] fn admission_close_waits_for_inflight_and_is_idempotent(){
    let p=ShardedOwnerCompletion::new(&[1,1]).unwrap();
    p.admission[0].0.store(CLOSED-1,Ordering::Relaxed);
    assert!(p.enter_admission(0).is_none());
    assert_eq!(p.admission[0].0.load(Ordering::Relaxed),CLOSED-1);
    p.admission[0].0.store(0,Ordering::Relaxed);
    // Hold an admitted call across close. Both sealers must wait for it.
    let guard=p.enter_admission(1).unwrap();
    let mut pending=None;
    thread::scope(|s|{
        s.spawn(||p.seal().unwrap());
        s.spawn(||p.seal().unwrap());
        let start=Instant::now();
        while !p.closing.load(Ordering::SeqCst){
            assert!(start.elapsed()<Duration::from_secs(2));thread::yield_now();
        }
        assert!(!p.all_sealed.load(Ordering::Acquire));
        assert!(p.reserve(0).unwrap().is_none()&&p.reserve(1).unwrap().is_none());
        // Only an already admitted reservation may reach its shard.
        pending=p.shards[1].reserve().unwrap().map(|inner|ShardedTicket{shard:1,inner});
        drop(guard);
    });
    assert!(p.all_sealed.load(Ordering::Acquire));
    assert!(p.admission.iter().all(|a|a.0.load(Ordering::Acquire)==CLOSED));
    p.seal().unwrap();
    let t=pending.unwrap();
    assert_eq!(p.run_one(Duration::ZERO,|_|panic!("premature drain")).unwrap(),Outcome::Timeout);
    assert!(p.complete(&t,77).unwrap());
    assert_eq!(p.run_one(Duration::ZERO,|v|assert_eq!(v,77)).unwrap(),Outcome::Ran);
    assert_eq!(p.run_one(Duration::ZERO,|_|panic!("extra")).unwrap(),Outcome::Drained);
 }

 #[test] fn local_admission_independence_and_seal_race(){
    for _ in 0..64{
        let p=ShardedOwnerCompletion::new(&[8;4]).unwrap();
        assert_eq!(std::mem::align_of::<PaddedAdmission>(),128);
        let first=p.enter_admission(0).unwrap();
        assert_eq!(p.admission[0].0.load(Ordering::Acquire),1);
        assert_eq!(p.admission[1].0.load(Ordering::Acquire),0);
        drop(first);
        let start=std::sync::Barrier::new(5);
        thread::scope(|s|{
            for route in 0..4{
                let p=&p;let start=&start;
                s.spawn(move||{
                    start.wait();
                    for _ in 0..64{
                        if let Some(t)=p.reserve(route).unwrap(){assert!(p.cancel(&t).unwrap());}
                    }
                });
            }
            start.wait();p.seal().unwrap();
            for route in 0..4{assert!(p.reserve(route).unwrap().is_none());}
        });
        assert!(p.admission.iter().all(|a|a.0.load(Ordering::Acquire)==CLOSED));
        assert_eq!(p.run_one(Duration::ZERO,|_|panic!("extra")).unwrap(),Outcome::Drained);
    }
    println!("LOCAL_ADMISSION_PASS seal_races=64");
 }

 #[test] fn ready_edges_and_callback_publication(){
    let p=ShardedOwnerCompletion::new(&[4,4]).unwrap();
    let a=p.reserve(0).unwrap().unwrap();let b=p.reserve(0).unwrap().unwrap();
    assert!(p.complete(&a,1).unwrap()&&p.complete(&b,2).unwrap());
    assert_eq!(p.ready.load(Ordering::Acquire),1);
    assert_eq!(p.run_one(Duration::ZERO,|v|assert_eq!(v,1)).unwrap(),Outcome::Ran);
    assert_eq!(p.ready.load(Ordering::Acquire),1);
    let c=p.reserve(0).unwrap().unwrap();
    assert_eq!(p.run_one(Duration::ZERO,|v|{
        assert_eq!(v,2);assert_eq!(p.ready.load(Ordering::Acquire),0);
        assert!(p.complete(&c,3).unwrap());
    }).unwrap(),Outcome::Ran);
    assert_eq!(p.ready.load(Ordering::Acquire),1);
    assert!(catch_unwind(AssertUnwindSafe(||p.run_one(Duration::ZERO,|_|panic!("callback")))).is_err());
    assert_eq!(p.ready.load(Ordering::Acquire),0);
    p.seal().unwrap();assert_eq!(p.run_one(Duration::ZERO,|_|panic!("extra")).unwrap(),Outcome::Drained);
    println!("READY_EDGES_PASS");
 }

 #[test] fn weighted_capacity_exhaustive_and_admission(){
    let mut digest=2166136261u32;let mut cases=0;
    for n in 1..=4usize{
        for code in 0..4usize.pow(n as u32){
            let weights:Vec<u32>=(0..n).map(|i|((code>>(2*i))&3) as u32).collect();
            for total in n..=n+12{
                let c=weighted_capacities(total,&weights).unwrap();
                assert_eq!(c.iter().sum::<usize>(),total);assert!(c.iter().all(|&x|x>=1));
                let sum:u64=weights.iter().map(|&w|u64::from(w)).sum();
                let den=if sum==0{n as u64}else{sum};
                let numer:Vec<u64>=weights.iter().map(|&w|(total-n) as u64*if sum==0{1}else{u64::from(w)}).collect();
                for i in 0..n{
                    let floor=(numer[i]/den) as usize;
                    assert!(c[i]==1+floor||c[i]==2+floor);
                    if c[i]==2+floor{
                        for j in 0..n{
                            if c[j]==1+(numer[j]/den) as usize{
                                assert!(numer[i]%den>numer[j]%den||(numer[i]%den==numer[j]%den&&i<j));
                            }
                        }
                    }
                    digest=(digest^(c[i] as u32)).wrapping_mul(16777619);
                }
                cases+=1;
            }
        }
    }
    assert_eq!(weighted_capacities(64,&[12,0,0,0,1,1,1,1]).unwrap(),vec![43,1,1,1,5,5,4,4]);
    assert_eq!(weighted_capacities(65536,&[u32::MAX,u32::MAX]).unwrap(),vec![32768,32768]);
    assert_eq!(weighted_capacities(64,&[0;64]).unwrap(),vec![1;64]);
    for (total,weights) in [(0,&[][..]),(1,&[1,1][..]),(65537,&[1][..]),(65,&[1;65][..])]{assert!(weighted_capacities(total,weights).is_err());}
    let p=ShardedOwnerCompletion::new_weighted(9,&[3,1]).unwrap();
    let mut tickets=Vec::new();
    for (route,cap) in weighted_capacities(9,&[3,1]).unwrap().into_iter().enumerate(){
        for _ in 0..cap{tickets.push(p.reserve(route).unwrap().unwrap());}
        assert!(p.reserve(route).unwrap().is_none());
    }
    p.seal().unwrap();for t in tickets{assert!(p.cancel(&t).unwrap());}
    assert_eq!(p.run_one(Duration::ZERO,|_|panic!("extra")).unwrap(),Outcome::Drained);
    println!("WEIGHTED_CAPACITY_PASS cases={cases} digest={digest:08x}");
 }

 #[test] fn logical_admission_shrink_debt_and_callback(){
    let p=ShardedOwnerCompletion::new(&[4,2]).unwrap();
    let a=p.reserve(0).unwrap().unwrap();let b=p.reserve(0).unwrap().unwrap();
    let c=p.reserve(0).unwrap().unwrap();let d=p.reserve(0).unwrap().unwrap();
    assert_eq!(p.admission_snapshot(0).unwrap(),(4,4,4,0));
    assert!(p.set_admission_limit(0,2).unwrap());
    assert_eq!(p.admission_snapshot(0).unwrap(),(4,2,4,0));
    assert_eq!(p.set_admission_limit(0,0),Err(Error::InvalidCapacity));
    assert_eq!(p.set_admission_limit(0,5),Err(Error::InvalidCapacity));
    thread::scope(|s|{s.spawn(||assert!(!p.set_admission_limit(0,4).unwrap()));});
    assert!(p.reserve(0).unwrap().is_none());
    assert!(p.cancel(&a).unwrap());assert!(p.cancel(&b).unwrap());
    assert!(p.reserve(0).unwrap().is_none());
    assert!(p.complete(&c,33).unwrap());
    assert_eq!(p.run_one(Duration::ZERO,|v|{
        assert_eq!(v,33);assert_eq!(p.admission_snapshot(0).unwrap(),(4,2,2,0));
        assert!(p.reserve(0).unwrap().is_none());
    }).unwrap(),Outcome::Ran);
    let fresh=p.reserve(0).unwrap().unwrap();assert!(!p.cancel(&c).unwrap());
    assert!(p.reserve(0).unwrap().is_none());
    assert!(p.set_admission_limit(0,4).unwrap());
    let e=p.reserve(0).unwrap().unwrap();
    assert!(p.complete(&d,44).unwrap());assert!(p.complete(&fresh,55).unwrap());assert!(p.complete(&e,66).unwrap());
    assert!(p.set_admission_limit(0,1).unwrap());
    p.seal().unwrap();assert!(!p.set_admission_limit(0,4).unwrap());
    for value in [44,55,66]{assert_eq!(p.run_one(Duration::ZERO,|v|assert_eq!(v,value)).unwrap(),Outcome::Ran);}
    assert_eq!(p.admission_snapshot(0).unwrap(),(4,1,0,0));
    assert_eq!(p.run_one(Duration::ZERO,|_|panic!("extra")).unwrap(),Outcome::Drained);
    println!("LOGICAL_ADMISSION_PASS");
 }

}
