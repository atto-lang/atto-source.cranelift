//! Standalone trusted host ABI witness, not compiler guest lowering.
use std::{ffi::{c_char,c_int,c_void,CString},marker::PhantomData,ptr::NonNull,rc::Rc};
#[repr(C)] struct Raw { _opaque: [u8;0] }
#[repr(C)] struct ResultV1 { status:c_int, version:i64, sequence:i64 }
unsafe extern "C" {
    fn atto_sqlite_open(path:*const c_char,out:*mut *mut Raw)->c_int;
    fn atto_sqlite_restore_memory_limited(source:*mut Raw,pages:c_int,bytes:u64,out:*mut *mut Raw)->c_int;
    fn atto_sqlite_put(s:*mut Raw,id:*const c_char,digest:*const u8,key:*const c_char,expected:i64,data:*const c_void,n:usize)->ResultV1;
    fn atto_sqlite_close(s:*mut Raw);
}
const OK:c_int=0; const REPLAYED:c_int=1; const BACKPRESSURE:c_int=9;
struct Store(NonNull<Raw>,PhantomData<Rc<()>>);
impl Store {
    fn from_result(status:c_int,p:*mut Raw)->Result<Self,c_int>{
        if status!=OK {assert!(p.is_null());return Err(status);}
        Ok(Self(NonNull::new(p).expect("successful non-null store"),PhantomData))
    }
    fn open(path:&CString)->Result<Self,c_int>{
        let mut p=std::ptr::null_mut();
        Self::from_result(unsafe{atto_sqlite_open(path.as_ptr(),&mut p)},p)
    }
    fn restore(&mut self,pages:c_int,bytes:u64)->Result<Self,c_int>{
        let mut p=std::ptr::null_mut();
        Self::from_result(unsafe{atto_sqlite_restore_memory_limited(self.0.as_ptr(),pages,bytes,&mut p)},p)
    }
    fn put(&mut self,id:&str,key:&str,data:&[u8])->c_int{
        let id=CString::new(id).unwrap();let key=CString::new(key).unwrap();let digest=[0u8;32];
        unsafe{atto_sqlite_put(self.0.as_ptr(),id.as_ptr(),digest.as_ptr(),key.as_ptr(),0,data.as_ptr().cast(),data.len()).status}
    }
}
impl Drop for Store {fn drop(&mut self){unsafe{atto_sqlite_close(self.0.as_ptr())}}}
#[test] fn capped_restore_and_retry(){
    let dir=std::env::temp_dir().join(format!("atto-rust-restore-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir(&dir).unwrap();
    let path=dir.join("db");let c=CString::new(path.to_str().unwrap()).unwrap();
    {
        let mut disk=Store::open(&c).unwrap();
        assert_eq!(disk.put("op","k",b"a"),OK);
        assert!(matches!(disk.restore(1,1),Err(BACKPRESSURE)));
        let mut memory=disk.restore(64,64*4096).unwrap();
        assert_eq!(memory.put("op","k",b"a"),REPLAYED);
        assert_eq!(memory.put("large","overflow",&vec![0;1048576]),BACKPRESSURE);
        assert_eq!(memory.put("small","after",b"b"),OK);
    }
    std::fs::remove_file(path).unwrap();std::fs::remove_dir(dir).unwrap();
}
