//! Standalone serialized host witness, not compiler lowering.
use std::{ffi::{c_char,c_int,c_void,CString},ptr::NonNull,marker::PhantomData,rc::Rc};
#[repr(C)] struct Raw{_opaque:[u8;0]}
#[repr(C)] struct Policy{interval:u64,threshold:u64,retry_base:u64,retry_cap:u64,max_pages:c_int,max_bytes:u64}
#[repr(C)] struct Mutation{status:c_int,version:i64,sequence:i64}
#[repr(C)] struct Progress{committed:u64,durable:u64,now:u64,retry_at:u64,uncertain:c_int}
unsafe extern "C" {
 fn atto_snapshot_driver_open_exclusive(path:*const c_char,p:Policy,now:u64,out:*mut *mut Raw)->c_int;
 fn atto_snapshot_driver_put(d:*mut Raw,t:u64,id:*const c_char,digest:*const u8,key:*const c_char,expected:i64,data:*const c_void,n:usize)->Mutation;
 fn atto_snapshot_driver_tick_isolated(d:*mut Raw,t:u64,force:c_int,pages:c_int,extra:u64)->c_int;
 fn atto_snapshot_driver_progress(d:*const Raw,out:*mut Progress)->c_int;
 fn atto_snapshot_driver_close(d:*mut Raw);
}
struct Driver(NonNull<Raw>,PhantomData<Rc<()>>);
impl Driver{
 fn open(path:&CString)->Self{let mut d=std::ptr::null_mut();let p=Policy{interval:10,threshold:2,retry_base:3,retry_cap:8,max_pages:128,max_bytes:128*4096};assert_eq!(unsafe{atto_snapshot_driver_open_exclusive(path.as_ptr(),p,0,&mut d)},0);Self(NonNull::new(d).unwrap(),PhantomData)}
 fn put(&mut self,t:u64,id:&str)->c_int{let id=CString::new(id).unwrap();let digest=[0u8;32];unsafe{atto_snapshot_driver_put(self.0.as_ptr(),t,id.as_ptr(),digest.as_ptr(),id.as_ptr(),0,b"x".as_ptr().cast(),1).status}}
 fn tick(&mut self,t:u64,pages:c_int)->c_int{unsafe{atto_snapshot_driver_tick_isolated(self.0.as_ptr(),t,1,pages,128*4096)}}
 fn state(&self)->(u64,u64){let mut p=Progress{committed:0,durable:0,now:0,retry_at:0,uncertain:0};assert_eq!(unsafe{atto_snapshot_driver_progress(self.0.as_ptr(),&mut p)},0);assert_eq!(p.uncertain,0);(p.committed,p.durable)}
 fn flush(&mut self,t:u64){for _ in 0..128{match self.tick(t,1){3=>return,9=>(),r=>panic!("unexpected tick {r}")}}panic!("copy did not finish");}
}
impl Drop for Driver{fn drop(&mut self){unsafe{atto_snapshot_driver_close(self.0.as_ptr())}}}
#[test] fn isolated_cut(){
 let dir=std::env::temp_dir().join(format!("atto-isolated-rust-{}",std::process::id()));std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(),0o700).create(&dir).unwrap();let path=dir.join("db");let c=CString::new(path.to_str().unwrap()).unwrap();
 {let mut d=Driver::open(&c);assert_eq!(d.put(1,"base"),0);d.flush(1);assert_eq!(d.put(2,"captured"),0);assert_eq!(d.tick(2,1),9);assert_eq!(d.put(3,"later"),0);assert_eq!(d.state(),(3,1));d.flush(3);assert_eq!(d.state(),(3,2));}
 {let mut d=Driver::open(&c);assert_eq!(d.put(1,"base"),1);assert_eq!(d.put(1,"captured"),1);assert_eq!(d.put(1,"later"),0);d.flush(1);}
 {let mut d=Driver::open(&c);assert_eq!(d.put(1,"later"),1);}
 std::fs::remove_file(path).unwrap();std::fs::remove_dir(dir).unwrap();
}
