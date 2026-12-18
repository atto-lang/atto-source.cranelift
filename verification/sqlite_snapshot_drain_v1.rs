//! Serialized host ABI witness; no guest lowering or scheduler integration.
use std::{ffi::{c_char,c_int,c_void,CString},marker::PhantomData,ptr::NonNull,rc::Rc};
#[repr(C)] struct Raw { _opaque:[u8;0] }
#[repr(C)] struct Policy { interval:u64, threshold:u64,retry_base:u64,retry_cap:u64,max_pages:c_int,max_bytes:u64 }
#[repr(C)] struct Mutation { status:c_int,version:i64,sequence:i64 }
unsafe extern "C" {
 fn atto_snapshot_driver_open(path:*const c_char,p:Policy,now:u64,out:*mut *mut Raw)->c_int;
 fn atto_snapshot_driver_put(d:*mut Raw,now:u64,id:*const c_char,digest:*const u8,key:*const c_char,expected:i64,bytes:*const c_void,size:usize)->Mutation;
 fn atto_snapshot_driver_tick(d:*mut Raw,now:u64,force:c_int,pages:c_int)->c_int;
 fn atto_snapshot_driver_deadline(d:*const Raw,out:*mut u64)->c_int;
 fn atto_snapshot_driver_begin_shutdown(d:*mut Raw,now:u64)->c_int;
 fn atto_snapshot_driver_finish_shutdown(d:*mut *mut Raw)->c_int;
 fn atto_snapshot_driver_close(d:*mut Raw);
}
struct Driver(Option<NonNull<Raw>>,PhantomData<Rc<()>>);
impl Driver{
 fn ptr(&self)->*mut Raw{self.0.expect("live handle").as_ptr()}
 fn open(path:&CString)->Self{
   let p=Policy{interval:10,threshold:2,retry_base:3,retry_cap:8,max_pages:128,max_bytes:128*4096};
   let mut d=std::ptr::null_mut();
   assert_eq!(unsafe{atto_snapshot_driver_open(path.as_ptr(),p,0,&mut d)},0);
   Self(Some(NonNull::new(d).expect("live driver")),PhantomData)
 }
 fn put(&mut self,t:u64,id:&str)->c_int{
   let id=CString::new(id).unwrap();let digest=[0u8;32];
   unsafe{atto_snapshot_driver_put(self.ptr(),t,id.as_ptr(),digest.as_ptr(),id.as_ptr(),0,b"x".as_ptr().cast(),1).status}
 }
 fn deadline(&self)->(c_int,u64){let mut t=0;let s=unsafe{atto_snapshot_driver_deadline(self.ptr(),&mut t)};(s,t)}
 fn tick(&mut self,t:u64,pages:c_int)->c_int{unsafe{atto_snapshot_driver_tick(self.ptr(),t,0,pages)}}
 fn drain(&mut self,t:u64)->c_int{unsafe{atto_snapshot_driver_begin_shutdown(self.ptr(),t)}}
 fn finish(&mut self)->c_int{
   let mut p=self.ptr();let s=unsafe{atto_snapshot_driver_finish_shutdown(&mut p)};
   self.0=NonNull::new(p);s
 }
}
impl Drop for Driver{fn drop(&mut self){if let Some(p)=self.0.take(){unsafe{atto_snapshot_driver_close(p.as_ptr())}}}}
#[test] fn deadline_and_graceful_drain(){
 let dir=std::env::temp_dir().join(format!("atto-sqlite-drain-{}",std::process::id()));
 std::fs::create_dir(&dir).unwrap();let path=dir.join("db");
 let c=CString::new(path.to_str().unwrap()).unwrap();
 {
  let mut d=Driver::open(&c);assert_eq!(d.deadline(),(4,0));
  assert_eq!(d.put(1,"a"),0);assert_eq!(d.deadline(),(0,11));
  assert_eq!(d.drain(2),9);assert_eq!(d.put(2,"b"),10);
  assert_eq!(d.finish(),9);assert_eq!(d.deadline(),(0,2));
  assert_eq!(d.tick(2,1),4);assert_eq!(d.deadline(),(0,5));
  assert_eq!(d.tick(4,128),2);assert_eq!(d.tick(5,128),3);
  assert_eq!(d.deadline(),(4,0));assert_eq!(d.finish(),0);assert!(d.0.is_none());
 }
 {
  let mut d=Driver::open(&c);assert_eq!(d.put(1,"a"),1);assert_eq!(d.put(1,"b"),0);
  assert_eq!(d.drain(1),9);assert_eq!(d.tick(1,128),3);assert_eq!(d.finish(),0);
 }
 std::fs::remove_file(path).unwrap();std::fs::remove_dir(dir).unwrap();
}
