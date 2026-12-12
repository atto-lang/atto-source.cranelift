//! Actual Unix socket reads and independent physical lifetime credits.
#[allow(dead_code)]
#[path="../src/select_continuation_fence.rs"] mod select_continuation_fence;
#[allow(dead_code)]
#[path="../src/multi_pool_reservation_ledger_v1.rs"] mod multi_pool_reservation_ledger_v1;
#[allow(dead_code)]
#[path="../src/multi_pool_scoped_allocation_v1.rs"] mod multi_pool_scoped_allocation_v1;
use select_continuation_fence::{Fence,Execution,AdmissionError};
use multi_pool_reservation_ledger_v1::Ledger;
use multi_pool_scoped_allocation_v1::ScopedAllocation;
use std::{io::{Read,Write},os::unix::net::UnixStream,sync::Barrier,thread,time::Duration};
type L=Ledger<2,3>;
const FULL:[u64;2]=[4,3];
fn charged(l:&L){assert_eq!(l.used(),Ok(FULL));assert!(l.reserve([Some(1),None]).is_err());assert!(l.reserve([None,Some(1)]).is_err());}
fn run(first:usize,eof:bool){
 let l=L::new(FULL);
 let backing=ScopedAllocation::new(&l,FULL.map(Some)).unwrap();
 let f=Fence::new(1,3).unwrap();
 let queued=f.register(1).unwrap();
 let a=f.retain_external(1).unwrap();let b=f.retain_external(1).unwrap();
 assert!(matches!(f.retain_external(2),Err(AdmissionError::StaleGeneration)));
 assert!(matches!(f.retain_external(1),Err(AdmissionError::Capacity)));
 assert_eq!(f.advance(1),Ok(false));
 let (r0,w0)=UnixStream::pair().unwrap();let (r1,w1)=UnixStream::pair().unwrap();
 let entered=Barrier::new(3);
 let mut writers=[Some(w0),Some(w1)];
 thread::scope(|s|{
  let read=|i:usize,mut r:UnixStream,lease:Execution|{
   assert_eq!(lease.generation(),1);
   r.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
   let mut byte=[0u8;1];entered.wait();
   let n=r.read(&mut byte).unwrap();
   assert_eq!(n,if eof&&i==first{0}else{1});
   if n==1{assert_eq!(byte[0],42+i as u8);}
   // No guest pointer crosses the blocking I/O boundary; borrowed scope is
   // still present after the actual terminal receipt.
   assert_eq!(backing.data(i).unwrap().len(),FULL[i] as usize);
   drop(lease);
  };
  let x=s.spawn(move||read(0,r0,a));let y=s.spawn(move||read(1,r1,b));
  entered.wait();assert_eq!(f.counts(),(1,2));assert!(f.close());assert!(!queued.close());assert!(!f.retirement_ready());
  assert!(matches!(f.retain_external(1),Err(AdmissionError::Closed)));charged(&l);
  let mut settle=|i:usize|{let mut writer=writers[i].take().unwrap();if !(eof&&i==first){writer.write_all(&[42+i as u8]).unwrap();}drop(writer);};
  settle(first);
  if first==0{x.join().unwrap();assert_eq!(f.counts(),(0,1));charged(&l);assert!(!f.retirement_ready());settle(1);y.join().unwrap();}
  else{y.join().unwrap();assert_eq!(f.counts(),(0,1));charged(&l);assert!(!f.retirement_ready());settle(0);x.join().unwrap();}
 });
 assert!(f.retirement_ready());charged(&l);drop(backing);assert_eq!(l.used(),Ok([0,0]));
 let peer=l.reserve(FULL.map(Some)).unwrap();l.acknowledge_reclaim(&peer).unwrap();
}
fn main(){let mut cases=0;for _ in 0..32{for first in 0..2{for eof in [false,true]{run(first,eof);cases+=1;}}}assert_eq!(cases,128);println!("CRANELIFT_EXTERNAL_SOCKET_PASS cases=128 receipts=256");}
