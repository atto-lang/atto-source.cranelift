//! Trusted owner-lane stdin descriptor substrate, not a guest ABI or OS reader.
//! The broker authenticates the descriptor grant before calling this API.
//! One outstanding physical ticket survives logical cancellation. Completion
//! can stage a record for the next authorized lease, never a stale one.
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
fn issue_from(ids: &AtomicU64) -> Result<u64, Error> {
    ids.try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .map_err(|_| Error::IdentityExhausted)
}
#[cfg(test)]
std::thread_local! {
    static EXHAUSTED_TEST_IDS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
#[cfg(test)]
#[allow(dead_code)] // called by verification/stdin_descriptor_broker.rs
pub(crate) fn with_exhausted_ids_for_test<T>(f: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            EXHAUSTED_TEST_IDS.with(|v| v.set(false));
        }
    }
    EXHAUSTED_TEST_IDS.with(|v| assert!(!v.replace(true)));
    let _reset = Reset;
    f()
}
fn issue() -> Result<u64, Error> {
    // Test threads exercise the same checked allocator against an isolated
    // exhausted counter; never reset or mutate the production global counter.
    #[cfg(test)]
    if EXHAUSTED_TEST_IDS.with(|v| v.get()) {
        return issue_from(&AtomicU64::new(u64::MAX));
    }
    issue_from(&NEXT_ID)
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lease(u64);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Physical(u64);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Read,
    Stream,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Quota,
    ConsumerBusy,
    ReadBusy,
    StaleLease,
    StalePhysical,
    Revoked,
    InvalidRecord,
    SourceFailure,
    IdentityExhausted,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Read {
    Pending,
    Record(Box<str>),
    Eof,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accounting {
    pub lease: bool,
    pub pending: bool,
    pub physical: bool,
    pub staged_bytes: usize,
    pub staged: bool,
}
pub struct StdinLeaseHost {
    limit: usize,
    lease: Option<(Lease, Kind)>,
    pending: bool,
    physical: Option<Physical>,
    staged: Option<Box<str>>,
    eof: bool,
    failure: Option<Error>,
    revoked: bool,
}
impl StdinLeaseHost {
    pub fn new(limit: usize) -> Result<Self, Error> {
        if !(1..=65536).contains(&limit) {
            return Err(Error::Quota);
        }
        Ok(Self {
            limit,
            lease: None,
            pending: false,
            physical: None,
            staged: None,
            eof: false,
            failure: None,
            revoked: false,
        })
    }
    pub fn accounting(&self) -> Accounting {
        Accounting {
            lease: self.lease.is_some(),
            pending: self.pending,
            physical: self.physical.is_some(),
            staged_bytes: self.staged.as_ref().map_or(0, |s| s.len()),
            staged: self.staged.is_some(),
        }
    }
    pub fn claim(&mut self, kind: Kind) -> Result<Lease, Error> {
        if self.revoked {
            return Err(Error::Revoked);
        }
        if self.lease.is_some() {
            return Err(Error::ConsumerBusy);
        }
        let lease = Lease(issue()?);
        self.lease = Some((lease, kind));
        Ok(lease)
    }
    fn kind(&self, lease: Lease) -> Result<Kind, Error> {
        self.lease
            .filter(|(id, _)| *id == lease)
            .map(|(_, kind)| kind)
            .ok_or(Error::StaleLease)
    }
    /// Reserve without consuming even a staged record or terminal result.
    pub fn reserve(&mut self, lease: Lease) -> Result<(), Error> {
        self.kind(lease)?;
        if self.pending {
            return Err(Error::ReadBusy);
        }
        self.pending = true;
        Ok(())
    }
    pub fn request(&mut self, lease: Lease) -> Result<Read, Error> {
        self.reserve(lease)?;
        self.poll(lease)
    }
    /// Called on the owner lane after a physical completion or a demand.
    /// Pending stays reserved until a record or terminal result is consumed.
    pub fn poll(&mut self, lease: Lease) -> Result<Read, Error> {
        let kind = self.kind(lease)?;
        if !self.pending {
            return Err(Error::ReadBusy);
        }
        let (result, terminal) = if let Some(record) = self.staged.take() {
            (Ok(Read::Record(record)), false)
        } else if let Some(error) = self.failure {
            (Err(error), true)
        } else if self.eof {
            (Ok(Read::Eof), true)
        } else {
            return Ok(Read::Pending);
        };
        self.pending = false;
        if terminal || kind == Kind::Read {
            self.lease = None;
        }
        result
    }
    /// The trusted provider starts at most one physical read for current demand.
    /// No new ticket is issued while a cancelled read still owns the provider.
    pub fn start(&mut self) -> Result<Option<Physical>, Error> {
        if self.revoked
            || !self.pending
            || self.physical.is_some()
            || self.staged.is_some()
            || self.eof
            || self.failure.is_some()
        {
            return Ok(None);
        }
        let ticket = match issue() {
            Ok(id) => Physical(id),
            Err(error) => {
                self.failure = Some(error);
                return Err(error);
            }
        };
        self.physical = Some(ticket);
        Ok(Some(ticket))
    }
    /// Provider passes already-framed bytes; LF/CRLF framing is outside this API.
    /// Borrowed input means the descriptor never retains the provider allocation.
    pub fn complete(
        &mut self,
        ticket: Physical,
        result: Result<Option<&[u8]>, ()>,
    ) -> Result<(), Error> {
        if self.physical != Some(ticket) {
            return Err(Error::StalePhysical);
        }
        self.physical = None;
        if self.revoked {
            return Ok(());
        }
        match result {
            Err(()) => self.failure = Some(Error::SourceFailure),
            Ok(None) => self.eof = true,
            Ok(Some(bytes)) if bytes.len() > self.limit => {
                self.failure = Some(Error::InvalidRecord)
            }
            Ok(Some(bytes)) => match std::str::from_utf8(bytes) {
                Ok(s) => self.staged = Some(s.into()),
                Err(_) => self.failure = Some(Error::InvalidRecord),
            },
        }
        Ok(())
    }
    /// Non-consuming exact-demand readiness, including sticky outcomes.
    pub fn ready(&self, lease: Lease) -> bool {
        self.kind(lease).is_ok()
            && self.pending
            && (self.staged.is_some() || self.eof || self.failure.is_some())
    }
    /// Cancel one stream demand while preserving the lease and physical ticket.
    pub fn cancel_pending(&mut self, lease: Lease) -> bool {
        if self.kind(lease) != Ok(Kind::Stream) || !self.pending {
            return false;
        }
        self.pending = false;
        true
    }
    pub fn cancel(&mut self, lease: Lease) -> bool {
        if self.kind(lease).is_err() {
            return false;
        }
        self.lease = None;
        self.pending = false;
        true
    }
    /// Revocation is permanent. Caller must not recycle the descriptor until
    /// the provider acknowledges completion of any outstanding physical read.
    pub fn revoke(&mut self) {
        self.revoked = true;
        self.lease = None;
        self.pending = false;
        self.staged = None;
    }
    pub fn quiescent(&self) -> bool {
        self.revoked && self.physical.is_none()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelled_read_survives_and_delivers_only_to_successor() {
        let mut q = StdinLeaseHost::new(8).unwrap();
        let a = q.claim(Kind::Stream).unwrap();
        assert_eq!(q.claim(Kind::Read), Err(Error::ConsumerBusy));
        assert_eq!(q.request(a), Ok(Read::Pending));
        assert_eq!(q.request(a), Err(Error::ReadBusy));
        let physical = q.start().unwrap().unwrap();
        assert!(q.cancel(a));
        let b = q.claim(Kind::Read).unwrap();
        assert_eq!(q.request(b), Ok(Read::Pending));
        assert_eq!(q.start(), Ok(None));
        assert_eq!(q.poll(a), Err(Error::StaleLease));
        assert!(!q.cancel(a));
        q.complete(physical, Ok(Some(b""))).unwrap();
        assert_eq!(q.poll(b), Ok(Read::Record("".into())));
        assert_eq!(q.complete(physical, Ok(None)), Err(Error::StalePhysical));
        let s = q.claim(Kind::Stream).unwrap();
        assert_eq!(q.request(s), Ok(Read::Pending));
        let p = q.start().unwrap().unwrap();
        q.complete(p, Ok(Some("é".as_bytes()))).unwrap();
        assert_eq!(q.poll(s), Ok(Read::Record("é".into())));
        assert_eq!(q.request(s), Ok(Read::Pending));
        let p = q.start().unwrap().unwrap();
        q.complete(p, Ok(None)).unwrap();
        assert_eq!(q.poll(s), Ok(Read::Eof));
        let e = q.claim(Kind::Read).unwrap();
        assert_eq!(q.request(e), Ok(Read::Eof));
        assert_eq!(q.start(), Ok(None));
    }
    #[test]
    fn staged_record_and_revocation_retirement() {
        let mut q = StdinLeaseHost::new(4).unwrap();
        let a = q.claim(Kind::Read).unwrap();
        q.request(a).unwrap();
        let p = q.start().unwrap().unwrap();
        q.cancel(a);
        q.complete(p, Ok(Some("😀".as_bytes()))).unwrap();
        assert_eq!(q.accounting().staged_bytes, 4);
        let b = q.claim(Kind::Stream).unwrap();
        assert_eq!(q.request(b), Ok(Read::Record("😀".into())));
        q.request(b).unwrap();
        let p = q.start().unwrap().unwrap();
        q.revoke();
        assert!(!q.quiescent());
        assert_eq!(q.claim(Kind::Read), Err(Error::Revoked));
        q.complete(p, Ok(Some(b"late"))).unwrap();
        assert!(q.quiescent());
        assert_eq!(q.accounting().staged_bytes, 0);
    }
    #[test]
    fn malformed_oversize_and_provider_failure_are_sticky() {
        for (record, error) in [
            (Ok(Some(&[0xff][..])), Error::InvalidRecord),
            (Ok(Some(&b"12345"[..])), Error::InvalidRecord),
            (Err(()), Error::SourceFailure),
        ] {
            let mut q = StdinLeaseHost::new(4).unwrap();
            let a = q.claim(Kind::Read).unwrap();
            q.request(a).unwrap();
            let p = q.start().unwrap().unwrap();
            q.complete(p, record).unwrap();
            assert_eq!(q.poll(a), Err(error));
            let b = q.claim(Kind::Read).unwrap();
            assert_eq!(q.request(b), Err(error));
            assert_eq!(q.start(), Ok(None));
        }
    }
    #[test]
    fn cross_descriptor_tokens_never_alias() {
        let mut a = StdinLeaseHost::new(8).unwrap();
        let mut b = StdinLeaseHost::new(8).unwrap();
        let la = a.claim(Kind::Read).unwrap();
        let lb = b.claim(Kind::Read).unwrap();
        assert_ne!(la, lb);
        a.request(la).unwrap();
        b.request(lb).unwrap();
        let pa = a.start().unwrap().unwrap();
        let pb = b.start().unwrap().unwrap();
        assert_eq!(b.complete(pa, Ok(None)), Err(Error::StalePhysical));
        assert_eq!(b.poll(la), Err(Error::StaleLease));
        b.complete(pb, Ok(Some(b"b"))).unwrap();
        assert_eq!(b.poll(lb), Ok(Read::Record("b".into())));
    }
}

#[test]
fn exhausted_test_ids_do_not_escape_their_scope() {
    assert_eq!(
        with_exhausted_ids_for_test(issue),
        Err(Error::IdentityExhausted)
    );
    assert!(issue().is_ok());
}
