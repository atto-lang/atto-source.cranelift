#[allow(dead_code)]
#[path="../src/multi_pool_reservation_ledger_v1.rs"] mod multi_pool_reservation_ledger_v1;
#[allow(dead_code)]
#[path="../src/multi_pool_scoped_allocation_v1.rs"] mod multi_pool_scoped_allocation_v1;
#[path="../src/continuation_backing_v1.rs"] mod continuation_backing_v1;
use multi_pool_reservation_ledger_v1::Ledger;
use continuation_backing_v1::ContinuationBacking;
use std::{future::{Future,pending},task::{Context,Poll,Waker},sync::Barrier,thread};
fn main(){
 let l=Ledger::<2,2>::new([16,8]);
 for _ in 0..256 {
  let a=ContinuationBacking::new(&l,[Some(16),None]).unwrap();
  let b=ContinuationBacking::new(&l,[None,Some(8)]).unwrap();
  let mut e=a.try_execute().unwrap();
  assert!(e.write(0,0,42)&&e.write(0,15,91));assert!(!e.write(0,16,1));
  let mut f=std::pin::pin!(async move {pending::<()>().await;assert_eq!(e.read(0,0),Some(42));});
  // pin! keeps the hidden future alive until enclosing scope ends, so use Box
  // for the actual cancellation test below instead of dropping a Pin reference.
  assert!(matches!(f.as_mut().poll(&mut Context::from_waker(Waker::noop())),Poll::Pending));
  assert!(a.stop());assert!(!a.retired());assert!(!a.stop());assert!(a.try_read().is_none());
  assert!(a.try_execute().is_none());assert_eq!(l.used(),Ok([16,8]));
  assert!(ContinuationBacking::new(&l,[Some(1),None]).is_err());
  assert!(b.stop()&&b.retired());assert_eq!(l.used(),Ok([16,0]));
  let peer=ContinuationBacking::new(&l,[None,Some(8)]).unwrap();assert!(peer.stop());
  drop(f);assert!(a.retired());assert_eq!(l.used(),Ok([0,0]));
 }
 assert_eq!(l.used(),Ok([0,0]));
 for _ in 0..256 {
  let a=ContinuationBacking::new(&l,[Some(16),Some(8)]).unwrap();
  let mut e=a.try_execute().unwrap();assert_eq!(e.read(0,0),Some(0));assert!(e.write(0,0,23));
  let mut future=Box::pin(async move {pending::<()>().await;assert_eq!(e.read(0,0),Some(23));});
  assert!(matches!(future.as_mut().poll(&mut Context::from_waker(Waker::noop())),Poll::Pending));
  assert!(a.stop()&&!a.retired());assert_eq!(l.used(),Ok([16,8]));
  drop(future);assert!(a.retired());assert_eq!(l.used(),Ok([0,0]));
  let c=ContinuationBacking::new(&l,[Some(16),Some(8)]).unwrap();
  {let mut e=c.try_execute().unwrap();assert_eq!(e.read(0,0),Some(0));assert!(e.write(0,0,23));}
  let r=c.try_read().unwrap();let s=c.try_read().unwrap();
  let barrier=Barrier::new(2);
  thread::scope(|t|{
   let h=t.spawn(||{assert_eq!(r.read(0,0),Some(23));barrier.wait();barrier.wait();drop(r);});
   barrier.wait();assert!(c.try_execute().is_none());assert!(c.stop()&&!c.retired());
   assert!(c.try_read().is_none());barrier.wait();h.join().unwrap();
   assert_eq!(l.used(),Ok([16,8]));assert_eq!(s.read(0,0),Some(23));
  });
  drop(s);assert!(c.retired());assert_eq!(l.used(),Ok([0,0]));
 }
 println!("RUST_CONTINUATION_BACKING_PASS suspended=512 cancelled=512 borrow_pairs=256");
}
