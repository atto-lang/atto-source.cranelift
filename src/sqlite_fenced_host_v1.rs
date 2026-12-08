//! Trusted, opt-in Linux native SQLite mutation host. No guest import or transport.
//! Requires the pinned atto-db C ABI and the system SQLite library.
use std::ffi::{c_char, c_int, c_void, CString};
use std::marker::PhantomData;
use std::ptr::NonNull;
use std::rc::Rc;

const MAX_TEXT: usize = 4096;
const MAX_PAYLOAD: usize = 1 << 20;

#[repr(C)]
#[derive(Clone, Copy)]
struct NativeOwner { tenant: u64, actor: u64, incarnation: u64, issuer: u64 }

#[repr(C)]
struct NativeResult { status: c_int, version: i64, change_sequence: i64 }

#[link(name = "atto_sqlite_host", kind = "static")]
#[link(name = "sqlite3")]
unsafe extern "C" {
    fn atto_gate_open(owner: NativeOwner, gate: u64, path: *const c_char,
        out: *mut *mut c_void) -> c_int;
    fn atto_gate_put(gate: *mut c_void, owner: NativeOwner, id: *const c_char,
        digest: *const u8, key: *const c_char, expected: i64, payload: *const c_void,
        length: usize, count: i64, bytes: i64, result: *mut NativeResult) -> c_int;
    fn atto_gate_retire(gate: *mut c_void, owner: NativeOwner) -> c_int;
    fn atto_gate_destroy(gate: *mut *mut c_void, owner: NativeOwner) -> c_int;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error { Invalid, Closed, Native(c_int), NullHandle }

#[derive(Debug, PartialEq, Eq)]
pub struct Mutation { pub gate_status: c_int, pub store_status: c_int,
    pub version: i64, pub change_sequence: i64 }

/// A non-Send, non-Sync native handle owned by a single trusted provider thread.
/// Creation claims the durable owner fence; callers authenticate the identity,
/// grant the database path and allocate unique nonreused issuer/gate identifiers.
/// This profile is synchronous and never starts a transport flight.
pub struct SqliteFencedHostV1 {
    ptr: Option<NonNull<c_void>>,
    owner: NativeOwner,
    _thread: PhantomData<Rc<()>>,
}

fn text(value: &str) -> Result<CString, Error> {
    if value.is_empty() || value.len() > MAX_TEXT { return Err(Error::Invalid); }
    CString::new(value).map_err(|_| Error::Invalid)
}

impl SqliteFencedHostV1 {
    pub fn open(path: &str, tenant: i64, actor: i64, incarnation: i64, issuer: i64, gate: i64)
        -> Result<Self, Error> {
        if [tenant, actor, incarnation, issuer, gate].iter().any(|&x| x <= 0) {
            return Err(Error::Invalid);
        }
        let path = text(path)?;
        let owner = NativeOwner { tenant: tenant as u64, actor: actor as u64,
            incarnation: incarnation as u64, issuer: issuer as u64 };
        let mut ptr = std::ptr::null_mut();
        // C initializes the out parameter and takes no ownership of path.
        let rc = unsafe { atto_gate_open(owner, gate as u64, path.as_ptr(), &mut ptr) };
        if rc != 0 { return Err(Error::Native(rc)); }
        Ok(Self { ptr: Some(NonNull::new(ptr).ok_or(Error::NullHandle)?),
            owner, _thread: PhantomData })
    }

    pub fn put(&mut self, id: &str, digest: &[u8; 32], key: &str, expected: i64,
        payload: &[u8], count: i64, bytes: i64) -> Result<Mutation, Error> {
        let ptr = self.ptr.ok_or(Error::Closed)?;
        if expected < 0 || count <= 0 || bytes <= 0 || payload.len() > MAX_PAYLOAD {
            return Err(Error::Invalid);
        }
        let id = text(id)?;
        let key = text(key)?;
        let mut result = NativeResult { status: 7, version: 0, change_sequence: 0 };
        // All buffers are valid for this synchronous call. No borrow survives it.
        let rc = unsafe { atto_gate_put(ptr.as_ptr(), self.owner, id.as_ptr(), digest.as_ptr(),
            key.as_ptr(), expected, payload.as_ptr().cast(), payload.len(), count, bytes,
            &mut result) };
        Ok(Mutation { gate_status: rc, store_status: result.status,
            version: result.version, change_sequence: result.change_sequence })
    }

    pub fn close(&mut self) -> Result<(), Error> {
        let Some(ptr) = self.ptr else { return Ok(()) };
        // No public API in this wrapper can create a transport flight.
        let rc = unsafe { atto_gate_retire(ptr.as_ptr(), self.owner) };
        if rc != 0 && rc != 2 { return Err(Error::Native(rc)); }
        let mut raw = ptr.as_ptr();
        let rc = unsafe { atto_gate_destroy(&mut raw, self.owner) };
        if rc != 0 { return Err(Error::Native(rc)); }
        self.ptr = None;
        Ok(())
    }
}

impl Drop for SqliteFencedHostV1 {
    fn drop(&mut self) {
        // Unexpected native close failure is fail-closed (may leak); never free
        // native-owned storage in Rust or retry a possibly completed mutation.
        let _ = self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    static SERIAL: AtomicU64 = AtomicU64::new(0);

    struct Temp(std::path::PathBuf);
    impl Temp {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!("atto-rs-sqlite-{}-{}",
                std::process::id(), SERIAL.fetch_add(1, Ordering::Relaxed)));
            std::fs::create_dir(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Temp { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

    fn statuses(m: Mutation, gate: c_int, store: c_int) {
        assert_eq!((m.gate_status, m.store_status), (gate, store));
    }

    #[test]
    fn actual_sqlite_mutation_and_takeover() {
        let temp = Temp::new();
        let file = temp.0.join("store.db");
        let p = file.to_str().unwrap();
        let d = [0u8; 32];
        let mut old = SqliteFencedHostV1::open(p, 1, 2, 1, 3, 4).unwrap();
        let first = old.put("op", &d, "k", 0, &[1,2,3], 2, 4).unwrap();
        assert_eq!((first.gate_status, first.store_status, first.version, first.change_sequence), (0,0,1,1));
        let replay = old.put("op", &d, "k", 0, &[1,2,3], 2, 4).unwrap();
        assert_eq!((replay.gate_status, replay.store_status, replay.version, replay.change_sequence), (0,1,1,1));
        assert_eq!(old.put("a\0b", &d, "k", 0, &[], 2, 4), Err(Error::Invalid));
        assert_eq!(old.put("op", &d, "k", -1, &[], 2, 4), Err(Error::Invalid));
        assert_eq!(old.put("op", &d, "k", 0, &[], 0, 4), Err(Error::Invalid));
        assert!(matches!(SqliteFencedHostV1::open(p,8,2,2,4,5), Err(Error::Native(4))));
        assert!(matches!(SqliteFencedHostV1::open(p,1,2,1,4,5), Err(Error::Native(4))));
        let mut next = SqliteFencedHostV1::open(p,1,2,2,4,5).unwrap();
        statuses(old.put("stale",&d,"k",1,&[],2,4).unwrap(),4,10);
        statuses(next.put("op",&d,"k",0,&[1,2,3],2,4).unwrap(),0,1);
        statuses(next.put("op",&d,"k",0,&[9],2,4).unwrap(),0,3);
        statuses(next.put("too-large",&d,"k",1,&[1,2],2,4).unwrap(),0,9);
        statuses(next.put("new",&d,"k",1,&[7],2,4).unwrap(),0,0);
        statuses(next.put("full",&d,"k",2,&[],2,4).unwrap(),0,9);
        next.close().unwrap();
        next.close().unwrap();
        assert_eq!(next.put("closed",&d,"k",2,&[],2,4),Err(Error::Closed));
        old.close().unwrap();
        let mut last = SqliteFencedHostV1::open(p,1,2,3,5,6).unwrap();
        statuses(last.put("new",&d,"k",1,&[7],2,4).unwrap(),0,1);
    }

    #[test]
    fn validate_bounded_inputs() {
        assert!(matches!(SqliteFencedHostV1::open("bad",0,2,1,3,4),Err(Error::Invalid)));
        assert_eq!(text("").unwrap_err(), Error::Invalid);
        assert_eq!(text(&"a".repeat(MAX_TEXT+1)).unwrap_err(), Error::Invalid);
        assert!(text("µ").is_ok());
        assert_eq!(std::mem::size_of::<NativeOwner>(), 32);
        assert_eq!(std::mem::size_of::<NativeResult>(), 24);
    }
}
