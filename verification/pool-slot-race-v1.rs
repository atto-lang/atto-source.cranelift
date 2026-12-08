#[path="../src/multi_pool_reservation_ledger_v1.rs"]
mod actual;
use actual::{Ledger,LedgerError};
use std::sync::{Barrier,atomic::{AtomicUsize,Ordering}};
fn main(){
 for _ in 0..128{
  let l=Ledger::<2,1>::new([2,2]);let old=l.reserve([Some(1);2]).unwrap();
  let gate=Barrier::new(4);let clock=AtomicUsize::new(0);
  let tick=||clock.fetch_add(1,Ordering::SeqCst);
  let (a,b,c,d)=std::thread::scope(|s|{
   let a=s.spawn(||{gate.wait();let start=tick();let ok=l.acknowledge_reclaim(&old).is_ok();[start,tick(),usize::from(ok)]});
   let reserve=|req|{gate.wait();let start=tick();let r=match l.reserve(req){Ok(r)=>Some(r),Err(LedgerError::Exhausted)=>None,Err(e)=>panic!("{e:?}")};let end=tick();([start,end,usize::from(r.is_some())],r)};
   let b=s.spawn(move ||reserve([Some(2),None]));let c=s.spawn(move ||reserve([None,Some(2)]));
   let d=s.spawn(||{gate.wait();let start=tick();let v=l.used().unwrap();[start,tick(),v[0] as usize,v[1] as usize]});
   (a.join().unwrap(),b.join().unwrap(),c.join().unwrap(),d.join().unwrap())
  });
  let end=l.used().unwrap();assert_eq!(l.acknowledge_reclaim(&old),Err(LedgerError::InvalidReceipt));assert_eq!(l.used(),Ok(end));
  for r in [b.1,c.1].iter().flatten(){l.acknowledge_reclaim(r).unwrap();}
  assert_eq!(l.used(),Ok([0;2]));
  for v in a.into_iter().chain(b.0).chain(c.0).chain(d){print!("{v} ");}
  println!("{} {}",end[0],end[1]);
 }
}
