//! Standalone host ABI witness; serialized driver, shared pool outlives drivers.
use std::{ffi::{c_char,c_int,c_void,CString},marker::PhantomData,ptr::NonNull,rc::Rc,os::unix::fs::DirBuilderExt};
#[repr(C)] struct Raw{_opaque:[u8;0]}
#[repr(C)] struct Budget{_opaque:[u8;0]}
#[repr(C)] struct Policy{interval:u64,threshold:u64,retry_base:u64,retry_cap:u64,max_pages:c_int,max_bytes:u64}
#[repr(C)] struct Mutation{status:c_int,version:i64,sequence:i64}
unsafe extern "C"{
 fn atto_snapshot_budget_create(limit:u64,out:*mut *mut Budget)->c_int;
 fn atto_snapshot_budget_create_headroom(limit:u64,headroom:u64,out:*mut *mut Budget)->c_int;
 fn atto_snapshot_budget_usage(b:*const Budget,out:*mut u64)->c_int;
 fn atto_snapshot_budget_destroy(b:*mut *mut Budget)->c_int;
 fn atto_snapshot_driver_open_dynamic(path:*const c_char,p:Policy,now:u64,b:*mut Budget,extra:u64,out:*mut *mut Raw)->c_int;
 fn atto_snapshot_driver_put(d:*mut Raw,t:u64,id:*const c_char,digest:*const u8,key:*const c_char,expected:i64,data:*const c_void,n:usize)->Mutation;
 fn atto_snapshot_driver_tick_adaptive(d:*mut Raw,t:u64,force:c_int,pages:c_int,extra:u64)->c_int;
 fn atto_snapshot_driver_close(d:*mut Raw);
}
const UNIT:u64=128*4096;
struct Pool(NonNull<Budget>);
impl Pool{
 fn new()->Self{let mut p=std::ptr::null_mut();assert_eq!(unsafe{atto_snapshot_budget_create(2*UNIT,&mut p)},0);Self(NonNull::new(p).unwrap())}
 fn with_headroom()->Self{let mut p=std::ptr::null_mut();assert_eq!(unsafe{atto_snapshot_budget_create_headroom(3*UNIT,UNIT,&mut p)},0);Self(NonNull::new(p).unwrap())}
 fn usage(&self)->u64{let mut n=0;assert_eq!(unsafe{atto_snapshot_budget_usage(self.0.as_ptr(),&mut n)},0);n}
}
impl Drop for Pool{fn drop(&mut self){let mut p=self.0.as_ptr();let rc=unsafe{atto_snapshot_budget_destroy(&mut p)};debug_assert_eq!(rc,0);}}
struct Driver<'a>(NonNull<Raw>,PhantomData<(&'a Pool,Rc<()>)>);
impl<'a> Driver<'a>{
 fn open(pool:&'a Pool,path:&CString)->Self{
  let p=Policy{interval:10,threshold:2,retry_base:3,retry_cap:8,max_pages:128,max_bytes:UNIT};
  let mut d=std::ptr::null_mut();assert_eq!(unsafe{atto_snapshot_driver_open_dynamic(path.as_ptr(),p,0,pool.0.as_ptr(),UNIT,&mut d)},0);Self(NonNull::new(d).unwrap(),PhantomData)
 }
 fn put(&mut self,t:u64,id:&str)->c_int{let id=CString::new(id).unwrap();let digest=[0u8;32];unsafe{atto_snapshot_driver_put(self.0.as_ptr(),t,id.as_ptr(),digest.as_ptr(),id.as_ptr(),0,b"x".as_ptr().cast(),1).status}}
 fn tick(&mut self,t:u64)->c_int{unsafe{atto_snapshot_driver_tick_adaptive(self.0.as_ptr(),t,1,1,UNIT)}}
 fn flush(&mut self,t:u64){for _ in 0..128{match self.tick(t){3=>return,9=>(),r=>panic!("unexpected tick {r}")}}panic!("unfinished copy");}
}
impl Drop for Driver<'_>{fn drop(&mut self){unsafe{atto_snapshot_driver_close(self.0.as_ptr())}}}
#[test] fn adaptive_full_pool(){
 let root=std::env::temp_dir().join(format!("atto-adaptive-rs-{}",std::process::id()));std::fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
 let a=root.join("a");let b=root.join("b");for dir in [&a,&b]{std::fs::DirBuilder::new().mode(0o700).create(dir).unwrap();}
 let pa=a.join("db");let pb=b.join("db");let ca=CString::new(pa.to_str().unwrap()).unwrap();let cb=CString::new(pb.to_str().unwrap()).unwrap();
 let pool=Pool::new();
 {let mut x=Driver::open(&pool,&ca);let mut y=Driver::open(&pool,&cb);assert_eq!(pool.usage(),2*UNIT);
  assert_eq!(x.put(1,"x"),0);assert_eq!(y.put(1,"y"),0);assert_eq!(x.tick(1),9);assert_eq!(y.tick(1),9);
  assert_eq!(x.put(1,"blocked"),9);assert_eq!(y.put(1,"blocked"),9);x.flush(1);y.flush(1);assert_eq!(pool.usage(),2*UNIT);}
 assert_eq!(pool.usage(),0);
 {let mut x=Driver::open(&pool,&ca);assert_eq!(x.put(1,"x"),1);assert_eq!(x.put(1,"blocked"),0);assert_eq!(x.tick(1),9);assert_eq!(pool.usage(),2*UNIT);assert_eq!(x.put(2,"later"),0);x.flush(2);assert_eq!(pool.usage(),UNIT);}
 assert_eq!(pool.usage(),0);std::fs::remove_dir_all(root).unwrap();
}

#[test] fn protected_headroom(){
 let root=std::env::temp_dir().join(format!("atto-headroom-rs-{}",std::process::id()));std::fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
 let a=root.join("a");let b=root.join("b");let c=root.join("c");for dir in [&a,&b,&c]{std::fs::DirBuilder::new().mode(0o700).create(dir).unwrap();}
 let ca=CString::new(a.join("db").to_str().unwrap()).unwrap();let cb=CString::new(b.join("db").to_str().unwrap()).unwrap();let cc=CString::new(c.join("db").to_str().unwrap()).unwrap();
 let pool=Pool::with_headroom();
 {let mut x=Driver::open(&pool,&ca);let mut y=Driver::open(&pool,&cb);assert_eq!(pool.usage(),2*UNIT);
  let mut raw=std::ptr::null_mut();let p=Policy{interval:10,threshold:2,retry_base:3,retry_cap:8,max_pages:128,max_bytes:UNIT};
  assert_eq!(unsafe{atto_snapshot_driver_open_dynamic(cc.as_ptr(),p,0,pool.0.as_ptr(),UNIT,&mut raw)},9);assert!(raw.is_null());
  assert_eq!(x.put(1,"a"),0);assert_eq!(x.tick(1),9);assert_eq!(pool.usage(),3*UNIT);assert_eq!(x.put(1,"later"),0);
  assert_eq!(y.put(1,"b"),0);assert_eq!(y.tick(1),9);assert_eq!(y.put(1,"blocked"),9);
  x.flush(1);assert_eq!(pool.usage(),2*UNIT);y.flush(1);}
 assert_eq!(pool.usage(),0);std::fs::remove_dir_all(root).unwrap();
}
