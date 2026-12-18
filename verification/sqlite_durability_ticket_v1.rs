//! Standalone serialized supervisor ABI witness, not compiler guest lowering.
use std::{ffi::{CString,c_char,c_int,c_void},ptr::NonNull,marker::PhantomData,rc::Rc,os::unix::fs::DirBuilderExt};
#[repr(C)] struct Budget{_opaque:[u8;0]}
#[repr(C)] struct Driver{_opaque:[u8;0]}
#[repr(C)] struct Scheduler{_opaque:[u8;0]}
#[repr(C)] struct Policy{interval:u64,threshold:u64,retry_base:u64,retry_cap:u64,max_pages:c_int,max_bytes:u64}
#[repr(C)] struct Mutation{status:c_int,version:i64,sequence:i64}
#[repr(C)] struct Turn{id:u64,tick:c_int}
#[derive(Clone,Copy,Debug,PartialEq,Eq)] #[repr(C)] struct Receipt{id:u64,ticket:u64,target:u64,outcome:c_int}
unsafe extern "C"{
 fn atto_snapshot_scheduler_collect(s:*mut Scheduler,t:u64,out:*mut Receipt,capacity:usize,count:*mut usize)->c_int;
 fn atto_snapshot_budget_create(n:u64,b:*mut *mut Budget)->c_int;
 fn atto_snapshot_budget_destroy(b:*mut *mut Budget)->c_int;
 fn atto_snapshot_driver_open_dynamic(path:*const c_char,p:Policy,t:u64,b:*mut Budget,extra:u64,out:*mut *mut Driver)->c_int;
 fn atto_snapshot_driver_close(d:*mut Driver);
 fn atto_snapshot_scheduler_create_with_tickets(n:usize,tickets:usize,pages:c_int,t:u64,s:*mut *mut Scheduler)->c_int;
 fn atto_snapshot_scheduler_attach(s:*mut Scheduler,d:*mut *mut Driver,id:*mut u64)->c_int;
 fn atto_snapshot_scheduler_put(s:*mut Scheduler,id:u64,t:u64,op:*const c_char,digest:*const u8,key:*const c_char,expected:i64,data:*const c_void,n:usize)->Mutation;
 fn atto_snapshot_scheduler_request(s:*mut Scheduler,id:u64,t:u64,expires:u64,ticket:*mut u64)->c_int;
 fn atto_snapshot_scheduler_wait(s:*mut Scheduler,id:u64,ticket:u64,t:u64,out:*mut c_int)->c_int;
 fn atto_snapshot_scheduler_cancel_wait(s:*mut Scheduler,id:u64,ticket:u64,t:u64)->c_int;
 fn atto_snapshot_scheduler_release_wait(s:*mut Scheduler,id:u64,ticket:u64)->c_int;
 fn atto_snapshot_scheduler_turn(s:*mut Scheduler,t:u64,out:*mut Turn)->c_int;
 fn atto_snapshot_scheduler_destroy(s:*mut Scheduler);
}
const UNIT:u64=128*4096;
struct Host{pool:NonNull<Budget>,sched:NonNull<Scheduler>,_local:PhantomData<Rc<()>>}
impl Host{
 fn new()->Self{let mut b=std::ptr::null_mut();assert_eq!(unsafe{atto_snapshot_budget_create(2*UNIT,&mut b)},0);let mut s=std::ptr::null_mut();let r=unsafe{atto_snapshot_scheduler_create_with_tickets(1,8,1,0,&mut s)};if r!=0{unsafe{atto_snapshot_budget_destroy(&mut b)};panic!("scheduler create {r}");}Self{pool:NonNull::new(b).unwrap(),sched:NonNull::new(s).unwrap(),_local:PhantomData}}
 fn attach(&mut self,path:&CString,t:u64)->u64{let p=Policy{interval:100,threshold:100,retry_base:3,retry_cap:8,max_pages:128,max_bytes:UNIT};let mut d=std::ptr::null_mut();assert_eq!(unsafe{atto_snapshot_driver_open_dynamic(path.as_ptr(),p,t,self.pool.as_ptr(),UNIT,&mut d)},0);let mut id=0;let r=unsafe{atto_snapshot_scheduler_attach(self.sched.as_ptr(),&mut d,&mut id)};if r!=0{unsafe{atto_snapshot_driver_close(d)};}assert_eq!(r,0);assert!(d.is_null());id}
 fn put(&mut self,id:u64,t:u64,key:&str)->c_int{let k=CString::new(key).unwrap();let dg=[0u8;32];unsafe{atto_snapshot_scheduler_put(self.sched.as_ptr(),id,t,k.as_ptr(),dg.as_ptr(),k.as_ptr(),0,b"x".as_ptr().cast(),1).status}}
 fn request(&mut self,id:u64,t:u64,expires:u64)->u64{let mut k=0;assert_eq!(unsafe{atto_snapshot_scheduler_request(self.sched.as_ptr(),id,t,expires,&mut k)},0);assert_ne!(k,0);k}
 fn wait(&mut self,id:u64,k:u64,t:u64)->c_int{let mut w=-1;assert_eq!(unsafe{atto_snapshot_scheduler_wait(self.sched.as_ptr(),id,k,t,&mut w)},0);w}
 fn release(&mut self,id:u64,k:u64){assert_eq!(unsafe{atto_snapshot_scheduler_release_wait(self.sched.as_ptr(),id,k)},0);}
 fn cancel(&mut self,id:u64,k:u64,t:u64){assert_eq!(unsafe{atto_snapshot_scheduler_cancel_wait(self.sched.as_ptr(),id,k,t)},0);}
 fn publish(&mut self,t:u64){for _ in 0..128{let mut r=Turn{id:0,tick:0};assert_eq!(unsafe{atto_snapshot_scheduler_turn(self.sched.as_ptr(),t,&mut r)},0);match r.tick{3=>return,9=>(),x=>panic!("unexpected {x}")}}panic!("copy did not finish");}
}
impl Drop for Host{fn drop(&mut self){unsafe{atto_snapshot_scheduler_destroy(self.sched.as_ptr());let mut b=self.pool.as_ptr();let r=atto_snapshot_budget_destroy(&mut b);debug_assert_eq!(r,0);}}}
#[test]fn tickets(){
 let dir=std::env::temp_dir().join(format!("atto-ticket-rust-{}",std::process::id()));std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();let path=dir.join("db");let c=CString::new(path.to_str().unwrap()).unwrap();
 {let mut h=Host::new();let id=h.attach(&c,0);assert_eq!(h.put(id,1,"a"),0);let k=h.request(id,1,2);assert_eq!(h.wait(id,k,2),2);h.release(id,k);let k=h.request(id,2,10);h.cancel(id,k,2);assert_eq!(h.wait(id,k,2),3);h.release(id,k);let k=h.request(id,2,10);h.publish(2);assert_eq!(h.wait(id,k,10),1);h.release(id,k);}
 {let mut h=Host::new();let id=h.attach(&c,0);assert_eq!(h.put(id,1,"a"),1);}
 std::fs::remove_dir_all(dir).unwrap();
}

#[test]fn independent_tickets(){
 let dir=std::env::temp_dir().join(format!("atto-multi-ticket-rust-{}",std::process::id()));std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();let path=dir.join("db");let c=CString::new(path.to_str().unwrap()).unwrap();
 {let mut h=Host::new();let id=h.attach(&c,0);assert_eq!(h.put(id,1,"a"),0);
  let a=h.request(id,1,10);let b=h.request(id,1,2);let k=h.request(id,1,10);h.cancel(id,k,1);
  let mut r=Turn{id:0,tick:0};assert_eq!(unsafe{atto_snapshot_scheduler_turn(h.sched.as_ptr(),1,&mut r)},0);assert_eq!(r.tick,9);
  assert_eq!(h.put(id,1,"b"),0);let later=h.request(id,1,10);h.publish(2);
  assert_eq!(h.wait(id,a,2),1);assert_eq!(h.wait(id,b,2),2);assert_eq!(h.wait(id,k,2),3);assert_eq!(h.wait(id,later,2),0);
  h.publish(3);assert_eq!(h.wait(id,later,3),1);for t in [a,b,k,later]{h.release(id,t);}
 }
 std::fs::remove_dir_all(dir).unwrap();
}

#[test]fn collect_receipts(){
 let dir=std::env::temp_dir().join(format!("atto-receipt-rust-{}",std::process::id()));std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();let path=dir.join("db");let c=CString::new(path.to_str().unwrap()).unwrap();
 {let mut h=Host::new();let id=h.attach(&c,0);let a=h.request(id,0,10);assert_eq!(h.put(id,1,"a"),0);let b=h.request(id,1,2);let d=h.request(id,1,10);h.cancel(id,d,1);
 let mut out=[Receipt{id:0,ticket:0,target:0,outcome:-1};64];let mut count=0;
 for expected in [Receipt{id,ticket:a,target:0,outcome:1},Receipt{id,ticket:b,target:1,outcome:2},Receipt{id,ticket:d,target:1,outcome:3}]{
  assert_eq!(unsafe{atto_snapshot_scheduler_collect(h.sched.as_ptr(),2,out.as_mut_ptr(),1,&mut count)},0);assert_eq!(count,1);assert_eq!(out[0],expected);
 }
 assert_eq!(unsafe{atto_snapshot_scheduler_collect(h.sched.as_ptr(),2,out.as_mut_ptr(),64,&mut count)},0);assert_eq!(count,3);
 assert_eq!(out[..count].iter().map(|x|x.ticket).collect::<Vec<_>>(),vec![a,b,d]);
 for receipt in &out[..count]{h.release(receipt.id,receipt.ticket);}
 let status=unsafe{atto_snapshot_scheduler_collect(h.sched.as_ptr(),2,out.as_mut_ptr(),64,&mut count)};assert_ne!(status,0);assert_eq!(count,0);
 let next=h.request(id,2,20);h.publish(2);assert_eq!(unsafe{atto_snapshot_scheduler_collect(h.sched.as_ptr(),2,out.as_mut_ptr(),64,&mut count)},0);assert_eq!(count,1);assert_eq!(out[0],Receipt{id,ticket:next,target:1,outcome:1});h.release(id,next);
 }
 std::fs::remove_dir_all(dir).unwrap();
}
