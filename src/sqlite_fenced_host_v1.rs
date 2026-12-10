//! Trusted, opt-in Linux native SQLite mutation host. No guest import or transport.
//! Requires the pinned atto-db C ABI and the system SQLite library.
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::marker::PhantomData;
use std::ptr::NonNull;
use std::rc::Rc;

const MAX_TEXT: usize = 4096;
const MAX_PAYLOAD: usize = 1 << 20;

#[repr(C)]
#[derive(Clone, Copy)]
struct NativeOwner {
    tenant: u64,
    actor: u64,
    incarnation: u64,
    issuer: u64,
}

#[repr(C)]
struct NativeResult {
    status: c_int,
    version: i64,
    change_sequence: i64,
}

#[link(name = "atto_sqlite_host", kind = "static")]
#[link(name = "sqlite3")]
#[link(name = "crypto")]
unsafe extern "C" {
    fn atto_gate_open(
        owner: NativeOwner,
        gate: u64,
        path: *const c_char,
        out: *mut *mut c_void,
    ) -> c_int;
    fn atto_gate_put(
        gate: *mut c_void,
        owner: NativeOwner,
        id: *const c_char,
        digest: *const u8,
        key: *const c_char,
        expected: i64,
        payload: *const c_void,
        length: usize,
        count: i64,
        bytes: i64,
        result: *mut NativeResult,
    ) -> c_int;
    fn atto_gate_begin(
        gate: *mut c_void,
        owner: NativeOwner,
        max: usize,
        ticket: *mut NativeTicket,
        event: *mut NativeEvent,
    ) -> c_int;
    fn atto_gate_finish_authenticated(
        gate: *mut c_void,
        owner: NativeOwner,
        ticket: NativeTicket,
        stream: *const c_char,
        key: *const u8,
        event: *const NativeEvent,
        sequence: i64,
        tag: *const u8,
        result: *mut c_int,
    ) -> c_int;
    fn atto_sqlite_free_outbox_event(event: *mut NativeEvent);
    #[cfg(test)]
    fn atto_receipt_tag(
        key: *const u8,
        stream: *const c_char,
        owner: NativeOwner,
        ticket: NativeTicket,
        event: *const NativeEvent,
        sequence: i64,
        tag: *mut u8,
    ) -> c_int;
    fn atto_gate_retire(gate: *mut c_void, owner: NativeOwner) -> c_int;
    fn atto_gate_destroy(gate: *mut *mut c_void, owner: NativeOwner) -> c_int;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NativeTicket {
    gate: u64,
    serial: u64,
}

#[repr(C)]
struct NativeEvent {
    operation: *mut c_char,
    digest: [u8; 32],
    record: *mut c_char,
    version: i64,
    payload: *mut c_void,
    length: usize,
}

impl NativeEvent {
    fn empty() -> Self {
        Self {
            operation: std::ptr::null_mut(),
            digest: [0; 32],
            record: std::ptr::null_mut(),
            version: 0,
            payload: std::ptr::null_mut(),
            length: 0,
        }
    }
}

struct Flight {
    gate: NonNull<c_void>,
    owner: NativeOwner,
    ticket: NativeTicket,
    event: NativeEvent,
    drained: bool,
}
impl Drop for Flight {
    fn drop(&mut self) {
        // Trusted synchronous transport must have retired on return or unwind.
        // A missing receipt drains the ticket but cannot acknowledge the outbox.
        if !self.drained {
            let mut status = 7;
            unsafe {
                atto_gate_finish_authenticated(
                    self.gate.as_ptr(),
                    self.owner,
                    self.ticket,
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    0,
                    std::ptr::null(),
                    &mut status,
                );
            }
        }
        unsafe {
            atto_sqlite_free_outbox_event(&mut self.event);
        }
    }
}

pub struct SyncEvent<'a> {
    pub owner: [u64; 4],
    pub gate: u64,
    pub serial: u64,
    pub operation: &'a [u8],
    pub record: &'a [u8],
    pub version: i64,
    pub digest: &'a [u8; 32],
    pub payload: &'a [u8],
}

#[derive(Debug, PartialEq, Eq)]
pub struct SyncResult {
    pub gate_status: c_int,
    pub store_status: c_int,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Closed,
    Native(c_int),
    NullHandle,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Mutation {
    pub gate_status: c_int,
    pub store_status: c_int,
    pub version: i64,
    pub change_sequence: i64,
}

/// A non-Send, non-Sync native handle owned by a single trusted provider thread.
/// Creation claims the durable owner fence; callers authenticate the identity,
/// grant the database path and allocate unique nonreused issuer/gate identifiers.
/// Synchronous transport profile; no scheduler or detached background requests.
pub struct SqliteFencedHostV1 {
    ptr: Option<NonNull<c_void>>,
    owner: NativeOwner,
    _thread: PhantomData<Rc<()>>,
}

fn text(value: &str) -> Result<CString, Error> {
    if value.is_empty() || value.len() > MAX_TEXT {
        return Err(Error::Invalid);
    }
    CString::new(value).map_err(|_| Error::Invalid)
}

impl SqliteFencedHostV1 {
    pub fn open(
        path: &str,
        tenant: i64,
        actor: i64,
        incarnation: i64,
        issuer: i64,
        gate: i64,
    ) -> Result<Self, Error> {
        if [tenant, actor, incarnation, issuer, gate]
            .iter()
            .any(|&x| x <= 0)
        {
            return Err(Error::Invalid);
        }
        let path = text(path)?;
        let owner = NativeOwner {
            tenant: tenant as u64,
            actor: actor as u64,
            incarnation: incarnation as u64,
            issuer: issuer as u64,
        };
        let mut ptr = std::ptr::null_mut();
        // C initializes the out parameter and takes no ownership of path.
        let rc = unsafe { atto_gate_open(owner, gate as u64, path.as_ptr(), &mut ptr) };
        if rc != 0 {
            return Err(Error::Native(rc));
        }
        Ok(Self {
            ptr: Some(NonNull::new(ptr).ok_or(Error::NullHandle)?),
            owner,
            _thread: PhantomData,
        })
    }

    pub fn put(
        &mut self,
        id: &str,
        digest: &[u8; 32],
        key: &str,
        expected: i64,
        payload: &[u8],
        count: i64,
        bytes: i64,
    ) -> Result<Mutation, Error> {
        let ptr = self.ptr.ok_or(Error::Closed)?;
        if expected < 0 || count <= 0 || bytes <= 0 || payload.len() > MAX_PAYLOAD {
            return Err(Error::Invalid);
        }
        let id = text(id)?;
        let key = text(key)?;
        let mut result = NativeResult {
            status: 7,
            version: 0,
            change_sequence: 0,
        };
        // All buffers are valid for this synchronous call. No borrow survives it.
        let rc = unsafe {
            atto_gate_put(
                ptr.as_ptr(),
                self.owner,
                id.as_ptr(),
                digest.as_ptr(),
                key.as_ptr(),
                expected,
                payload.as_ptr().cast(),
                payload.len(),
                count,
                bytes,
                &mut result,
            )
        };
        Ok(Mutation {
            gate_status: rc,
            store_status: result.status,
            version: result.version,
            change_sequence: result.change_sequence,
        })
    }

    /// Trusted, synchronous transport only. The closure must return/unwind only
    /// after the request has conclusively retired, even on failure. No detached
    /// transport, guest access, or re-entry is permitted. It receives immutable
    /// borrowed event bytes, and returns an optional sequence/authentication tag.
    /// The expected stream and verification key are supplied by trusted host
    /// configuration, never by the receipt or the guest.
    pub fn sync_once<F>(
        &mut self,
        stream: &str,
        key: &[u8; 32],
        max: usize,
        transport: F,
    ) -> Result<SyncResult, Error>
    where
        F: FnOnce(SyncEvent<'_>) -> Option<(i64, [u8; 32])>,
    {
        let gate = self.ptr.ok_or(Error::Closed)?;
        let stream = text(stream)?;
        if max == 0 || max > MAX_PAYLOAD {
            return Err(Error::Invalid);
        }
        let mut flight = Flight {
            gate,
            owner: self.owner,
            ticket: NativeTicket { gate: 0, serial: 0 },
            event: NativeEvent::empty(),
            drained: true,
        };
        let rc = unsafe {
            atto_gate_begin(
                gate.as_ptr(),
                self.owner,
                max,
                &mut flight.ticket,
                &mut flight.event,
            )
        };
        if rc != 0 {
            return Err(Error::Native(rc));
        }
        flight.drained = false;
        let e = &flight.event;
        if e.operation.is_null()
            || e.record.is_null()
            || e.length > max
            || (e.length != 0 && e.payload.is_null())
        {
            return Err(Error::Invalid);
        }
        // C provider owns NUL-terminated identifiers and bounded event buffers.
        let operation = unsafe { CStr::from_ptr(e.operation) }.to_bytes();
        let record = unsafe { CStr::from_ptr(e.record) }.to_bytes();
        if operation.is_empty()
            || operation.len() > MAX_TEXT
            || record.is_empty()
            || record.len() > MAX_TEXT
        {
            return Err(Error::Invalid);
        }
        let payload = if e.length == 0 {
            &[][..]
        } else {
            unsafe { std::slice::from_raw_parts(e.payload.cast::<u8>(), e.length) }
        };
        let response = transport(SyncEvent {
            owner: [
                self.owner.tenant,
                self.owner.actor,
                self.owner.incarnation,
                self.owner.issuer,
            ],
            gate: flight.ticket.gate,
            serial: flight.ticket.serial,
            operation,
            record,
            version: e.version,
            digest: &e.digest,
            payload,
        });
        let mut store = 7;
        let rc = match response {
            Some((seq, tag)) => unsafe {
                atto_gate_finish_authenticated(
                    gate.as_ptr(),
                    self.owner,
                    flight.ticket,
                    stream.as_ptr(),
                    key.as_ptr(),
                    &flight.event,
                    seq,
                    tag.as_ptr(),
                    &mut store,
                )
            },
            None => unsafe {
                atto_gate_finish_authenticated(
                    gate.as_ptr(),
                    self.owner,
                    flight.ticket,
                    stream.as_ptr(),
                    key.as_ptr(),
                    std::ptr::null(),
                    0,
                    std::ptr::null(),
                    &mut store,
                )
            },
        };
        flight.drained = true;
        Ok(SyncResult {
            gate_status: rc,
            store_status: store,
        })
    }

    pub fn close(&mut self) -> Result<(), Error> {
        let Some(ptr) = self.ptr else { return Ok(()) };
        // sync_once holds &mut self and drains its scoped transport before return.
        let rc = unsafe { atto_gate_retire(ptr.as_ptr(), self.owner) };
        if rc != 0 && rc != 2 {
            return Err(Error::Native(rc));
        }
        let mut raw = ptr.as_ptr();
        let rc = unsafe { atto_gate_destroy(&mut raw, self.owner) };
        if rc != 0 {
            return Err(Error::Native(rc));
        }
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
            let p = std::env::temp_dir().join(format!(
                "atto-rs-sqlite-{}-{}",
                std::process::id(),
                SERIAL.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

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
        let first = old.put("op", &d, "k", 0, &[1, 2, 3], 2, 4).unwrap();
        assert_eq!(
            (
                first.gate_status,
                first.store_status,
                first.version,
                first.change_sequence
            ),
            (0, 0, 1, 1)
        );
        let replay = old.put("op", &d, "k", 0, &[1, 2, 3], 2, 4).unwrap();
        assert_eq!(
            (
                replay.gate_status,
                replay.store_status,
                replay.version,
                replay.change_sequence
            ),
            (0, 1, 1, 1)
        );
        assert_eq!(old.put("a\0b", &d, "k", 0, &[], 2, 4), Err(Error::Invalid));
        assert_eq!(old.put("op", &d, "k", -1, &[], 2, 4), Err(Error::Invalid));
        assert_eq!(old.put("op", &d, "k", 0, &[], 0, 4), Err(Error::Invalid));
        assert!(matches!(
            SqliteFencedHostV1::open(p, 8, 2, 2, 4, 5),
            Err(Error::Native(4))
        ));
        assert!(matches!(
            SqliteFencedHostV1::open(p, 1, 2, 1, 4, 5),
            Err(Error::Native(4))
        ));
        let mut next = SqliteFencedHostV1::open(p, 1, 2, 2, 4, 5).unwrap();
        statuses(old.put("stale", &d, "k", 1, &[], 2, 4).unwrap(), 4, 10);
        statuses(next.put("op", &d, "k", 0, &[1, 2, 3], 2, 4).unwrap(), 0, 1);
        statuses(next.put("op", &d, "k", 0, &[9], 2, 4).unwrap(), 0, 3);
        statuses(
            next.put("too-large", &d, "k", 1, &[1, 2], 2, 4).unwrap(),
            0,
            9,
        );
        statuses(next.put("new", &d, "k", 1, &[7], 2, 4).unwrap(), 0, 0);
        statuses(next.put("full", &d, "k", 2, &[], 2, 4).unwrap(), 0, 9);
        next.close().unwrap();
        next.close().unwrap();
        assert_eq!(
            next.put("closed", &d, "k", 2, &[], 2, 4),
            Err(Error::Closed)
        );
        old.close().unwrap();
        let mut last = SqliteFencedHostV1::open(p, 1, 2, 3, 5, 6).unwrap();
        statuses(last.put("new", &d, "k", 1, &[7], 2, 4).unwrap(), 0, 1);
    }

    #[test]
    fn authenticated_sync_and_unwind_drain() {
        let temp = Temp::new();
        let file = temp.0.join("sync.db");
        let mut h = SqliteFencedHostV1::open(file.to_str().unwrap(), 1, 2, 1, 3, 4).unwrap();
        let key = [7u8; 32];
        statuses(
            h.put("op", &[1; 32], "k", 0, &[1, 2, 3], 2, 8).unwrap(),
            0,
            0,
        );
        assert_eq!(
            h.sync_once("stream", &key, 2, |_| panic!("oversized")),
            Err(Error::Native(10))
        );
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = h.sync_once("stream", &key, 8, |_| {
                    panic!("transport retired before unwind")
                });
            }))
            .is_err()
        );
        let missing = h.sync_once("stream", &key, 8, |_| None).unwrap();
        assert_eq!(missing.gate_status, 8);
        let bad = h
            .sync_once("stream", &key, 8, |_| Some((1, [0; 32])))
            .unwrap();
        assert_eq!(bad.gate_status, 8);
        let good = h
            .sync_once("stream", &key, 8, |e| {
                assert_eq!(
                    (e.owner, e.gate, e.operation, e.record, e.version, e.payload),
                    ([1, 2, 1, 3], 4, &b"op"[..], &b"k"[..], 1, &[1, 2, 3][..])
                );
                let op = CString::new(e.operation).unwrap();
                let rec = CString::new(e.record).unwrap();
                let stream = CString::new("stream").unwrap();
                let native = NativeEvent {
                    operation: op.as_ptr().cast_mut(),
                    record: rec.as_ptr().cast_mut(),
                    digest: *e.digest,
                    version: e.version,
                    payload: e.payload.as_ptr().cast_mut().cast(),
                    length: e.payload.len(),
                };
                let owner = NativeOwner {
                    tenant: e.owner[0],
                    actor: e.owner[1],
                    incarnation: e.owner[2],
                    issuer: e.owner[3],
                };
                let mut tag = [0; 32];
                assert_eq!(
                    unsafe {
                        atto_receipt_tag(
                            key.as_ptr(),
                            stream.as_ptr(),
                            owner,
                            NativeTicket {
                                gate: e.gate,
                                serial: e.serial,
                            },
                            &native,
                            1,
                            tag.as_mut_ptr(),
                        )
                    },
                    1
                );
                Some((1, tag))
            })
            .unwrap();
        assert_eq!(
            good,
            SyncResult {
                gate_status: 0,
                store_status: 0
            }
        );
        assert_eq!(
            h.sync_once("stream", &key, 8, |_| panic!("empty")),
            Err(Error::Native(9))
        );
        h.close().unwrap();
    }

    #[test]
    fn validate_bounded_inputs() {
        assert!(matches!(
            SqliteFencedHostV1::open("bad", 0, 2, 1, 3, 4),
            Err(Error::Invalid)
        ));
        assert_eq!(text("").unwrap_err(), Error::Invalid);
        assert_eq!(text(&"a".repeat(MAX_TEXT + 1)).unwrap_err(), Error::Invalid);
        assert!(text("µ").is_ok());
        assert_eq!(std::mem::size_of::<NativeOwner>(), 32);
        assert_eq!(std::mem::size_of::<NativeResult>(), 24);
    }
}
