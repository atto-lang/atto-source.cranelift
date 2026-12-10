//! Standalone experimental sharded host reference. Fixed route per producer,
//! independent bounded shard ledgers, one callback owner, round-robin ready scan.
//! Local FIFO only; no global FIFO, producer fairness or lock-free claim.
#[allow(dead_code)]
#[path="owner_completion_pump.rs"]
pub mod pump;
pub use pump::{Error,Outcome};
use std::sync::{Mutex,Condvar,RwLock,atomic::{AtomicBool,AtomicUsize,Ordering}};
use std::thread::{self,ThreadId};
use std::time::{Duration,Instant};

#[derive(Clone)]
pub struct ShardedTicket { shard:usize, inner:pump::Ticket }
pub struct ShardedOwnerCompletion {
    owner:ThreadId,
    shards:Vec<pump::OwnerCompletionPump>,
    // Read admission covers reserve; write admission seals all shards.
    admission:RwLock<bool>,
    // Sticky dirty bit: reset before scan; publisher sets it after settlement.
    // Never hold notification lock while scanning shard ledgers or calling user code.
    dirty:Mutex<bool>,
    changed:Condvar,
    active:AtomicBool,
    cursor:AtomicUsize,
}
struct Active<'a>(&'a AtomicBool);
impl Drop for Active<'_>{fn drop(&mut self){self.0.store(false,Ordering::Release);}}
impl ShardedOwnerCompletion {
    pub fn new(capacities:&[usize])->Result<Self,Error>{
        if capacities.is_empty()||capacities.len()>64
            ||capacities.iter().any(|&n|n==0||n>65536)
            ||capacities.iter().sum::<usize>()>65536{return Err(Error::InvalidCapacity);}
        let shards=capacities.iter().map(|&n|pump::OwnerCompletionPump::new(n)).collect::<Result<Vec<_>,_>>()?;
        Ok(Self{owner:thread::current().id(),shards,admission:RwLock::new(false),dirty:Mutex::new(false),changed:Condvar::new(),active:AtomicBool::new(false),cursor:AtomicUsize::new(0)})
    }
    fn notify(&self)->Result<(),Error>{
        let mut dirty=self.dirty.lock().map_err(|_|Error::Poisoned)?;
        *dirty=true;self.changed.notify_one();Ok(())
    }
    // An invalid route or a full local shard returns None; no cross-shard spill.
    pub fn reserve(&self,shard:usize)->Result<Option<ShardedTicket>,Error>{
        let Some(p)=self.shards.get(shard)else{return Ok(None)};
        let sealed=self.admission.read().map_err(|_|Error::Poisoned)?;
        if *sealed{return Ok(None)}
        Ok(p.reserve()?.map(|inner|ShardedTicket{shard,inner}))
    }
    pub fn complete(&self,t:&ShardedTicket,value:u64)->Result<bool,Error>{
        let Some(p)=self.shards.get(t.shard)else{return Ok(false)};
        let accepted=p.complete(&t.inner,value)?;
        if accepted{self.notify()?;}Ok(accepted)
    }
    pub fn cancel(&self,t:&ShardedTicket)->Result<bool,Error>{
        let Some(p)=self.shards.get(t.shard)else{return Ok(false)};
        let accepted=p.cancel(&t.inner)?;
        if accepted{self.notify()?;}Ok(accepted)
    }
    pub fn seal(&self)->Result<(),Error>{
        let mut sealed=self.admission.write().map_err(|_|Error::Poisoned)?;
        *sealed=true;
        for p in &self.shards{p.seal()?;}
        drop(sealed);self.notify()
    }
    pub fn run_one(&self,timeout:Duration,consume:impl FnOnce(u64))->Result<Outcome,Error>{
        if thread::current().id()!=self.owner{return Ok(Outcome::Foreign);}
        if self.active.swap(true,Ordering::AcqRel){return Ok(Outcome::Busy);}
        let _active=Active(&self.active);
        let start=Instant::now();
        let mut consume=Some(consume);
        loop{
            *self.dirty.lock().map_err(|_|Error::Poisoned)?=false;
            let n=self.shards.len();let first=self.cursor.load(Ordering::Relaxed);
            let mut drained=true;
            for offset in 0..n{
                let k=(first+offset)%n;
                let result=self.shards[k].run_one(Duration::ZERO,|v|{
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
            let dirty=self.dirty.lock().map_err(|_|Error::Poisoned)?;
            // A notification between the scan and wait remains visible.
            // Finite slices avoid platform-dependent enormous timeout conversion.
            let (_dirty,_)=self.changed.wait_timeout_while(dirty,left.min(Duration::from_secs(1)),|d| !*d).map_err(|_|Error::Poisoned)?;
            // Drop the guard before next scan, including after spurious/timeout wake.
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
}
