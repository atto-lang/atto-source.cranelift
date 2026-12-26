//! Serialized descriptor-local broker. The transport owns OS dispatch and must
//! return each chunk ticket once. Keep the broker until revoke + quiescent.
//! Empty chunks are errors; None is EOF. No guest authority or scheduler here.
use crate::stdin_byte_framer::{Status as F, StdinByteFramer};
use crate::stdin_lease_host::{Error, Kind, Lease, Physical, Read, StdinLeaseHost};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_CHUNK: AtomicU64 = AtomicU64::new(1);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chunk(u64);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drive {
    Idle,
    ReadChunk(Chunk),
    Published,
}
pub struct StdinDescriptorBroker {
    host: StdinLeaseHost,
    frame: Option<StdinByteFramer>,
    tail: Box<[u8]>,
    pos: usize,
    end: usize,
    physical: Option<Physical>,
    chunk: Option<Chunk>,
    eof: bool,
    revoked: bool,
}
impl StdinDescriptorBroker {
    pub fn new(record_limit: usize, chunk_limit: usize) -> Result<Self, Error> {
        if !(1..=65536).contains(&chunk_limit) {
            return Err(Error::Quota);
        }
        Ok(Self {
            host: StdinLeaseHost::new(record_limit)?,
            frame: Some(StdinByteFramer::new(record_limit).map_err(|_| Error::Quota)?),
            tail: vec![0; chunk_limit].into_boxed_slice(),
            pos: 0,
            end: 0,
            physical: None,
            chunk: None,
            eof: false,
            revoked: false,
        })
    }
    pub fn claim(&mut self, kind: Kind) -> Result<Lease, Error> {
        self.host.claim(kind)
    }
    pub fn request(&mut self, lease: Lease) -> Result<Read, Error> {
        self.host.request(lease)
    }
    pub fn reserve(&mut self, lease: Lease) -> Result<(), Error> {
        self.host.reserve(lease)
    }
    pub fn poll(&mut self, lease: Lease) -> Result<Read, Error> {
        self.host.poll(lease)
    }
    pub fn cancel(&mut self, lease: Lease) -> bool {
        self.host.cancel(lease)
    }
    pub fn cancel_pending(&mut self, lease: Lease) -> bool {
        self.host.cancel_pending(lease)
    }
    pub fn ready(&self, lease: Lease) -> bool {
        self.host.ready(lease)
    }
    pub fn retained_bytes(&self) -> usize {
        self.end - self.pos
    }
    pub fn quiescent(&self) -> bool {
        self.host.quiescent() && self.chunk.is_none()
    }
    fn clear_tail(&mut self) {
        self.tail[..self.end].fill(0);
        self.pos = 0;
        self.end = 0;
    }
    fn publish(&mut self, status: F) -> Result<Drive, Error> {
        let ticket = self.physical.ok_or(Error::StalePhysical)?;
        match status {
            F::Record => {
                let frame = self.frame.as_mut().ok_or(Error::SourceFailure)?;
                let record = frame.record().ok_or(Error::SourceFailure)?;
                self.host.complete(ticket, Ok(Some(record)))?;
                frame.acknowledge();
                // Terminal UTF-8 failure must not retain unread bytes.
                if !self.host.accounting().staged {
                    self.clear_tail();
                    self.frame = None;
                }
            }
            F::Eof => self.host.complete(ticket, Ok(None))?,
            _ => {
                self.host.complete(ticket, Err(()))?;
                self.clear_tail();
                self.frame = None;
            }
        }
        self.physical = None;
        Ok(Drive::Published)
    }
    pub fn drive(&mut self) -> Result<Drive, Error> {
        if self.revoked || self.chunk.is_some() || !self.host.accounting().pending {
            return Ok(Drive::Idle);
        }
        if self.physical.is_none() {
            self.physical = match self.host.start() {
                Ok(ticket) => ticket,
                Err(Error::IdentityExhausted) => {
                    self.clear_tail();
                    self.frame = None;
                    return Ok(Drive::Published);
                }
                Err(error) => return Err(error),
            };
            if self.physical.is_none() {
                return Ok(Drive::Idle);
            }
        }
        if self.pos < self.end {
            let step = self
                .frame
                .as_mut()
                .ok_or(Error::SourceFailure)?
                .feed(&self.tail[self.pos..self.end]);
            self.tail[self.pos..self.pos + step.consumed].fill(0);
            self.pos += step.consumed;
            if self.pos == self.end {
                self.clear_tail()
            }
            if step.status != F::NeedInput {
                return self.publish(step.status);
            }
        }
        if self.eof {
            let status = self.frame.as_mut().ok_or(Error::SourceFailure)?.finish();
            return self.publish(status);
        }
        let id = match NEXT_CHUNK
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
        {
            Ok(id) => id,
            Err(_) => return self.publish(F::Quota),
        };
        let ticket = Chunk(id);
        self.chunk = Some(ticket);
        Ok(Drive::ReadChunk(ticket))
    }
    pub fn complete_chunk(
        &mut self,
        ticket: Chunk,
        result: Result<Option<&[u8]>, ()>,
    ) -> Result<(), Error> {
        if self.chunk != Some(ticket) {
            return Err(Error::StalePhysical);
        }
        self.chunk = None;
        if self.revoked {
            self.host
                .complete(self.physical.ok_or(Error::StalePhysical)?, Err(()))?;
            self.physical = None;
            return Ok(());
        }
        match result {
            Err(()) => {
                self.publish(F::Quota)?;
            }
            Ok(None) => self.eof = true,
            Ok(Some(bytes)) if bytes.is_empty() || bytes.len() > self.tail.len() => {
                self.publish(F::Quota)?;
            }
            Ok(Some(bytes)) => {
                self.tail[..bytes.len()].copy_from_slice(bytes);
                self.pos = 0;
                self.end = bytes.len();
            }
        }
        Ok(())
    }
    pub fn revoke(&mut self) -> Result<(), Error> {
        self.revoked = true;
        self.host.revoke();
        self.clear_tail();
        self.frame = None;
        // Nested because verification/ also compiles this file as edition 2021.
        #[allow(clippy::collapsible_if)]
        if self.chunk.is_none() {
            if let Some(ticket) = self.physical {
                self.host.complete(ticket, Err(()))?;
                self.physical = None;
            }
        }
        Ok(())
    }
}

/// One-shot read continuation on the serialized owner lane. The trusted
/// scheduler authenticates its carrier and calls retire only after frame
/// access stops. The descriptor never consumes a pending result before then.
/// One slot is reserved until retirement and dispatch (or abandonment).
#[derive(Debug, PartialEq, Eq)]
pub enum BeginRead {
    Immediate(Read),
    Suspended(Lease),
}
#[derive(Debug, PartialEq, Eq)]
pub enum ResumeRead {
    Waiting,
    Ready(Result<Read, Error>),
    Stale,
}
struct ReadWait {
    lease: Lease,
    retired: bool,
    abandoned: bool,
}
pub struct StdinReadContinuation {
    broker: StdinDescriptorBroker,
    wait: Option<ReadWait>,
}
impl StdinReadContinuation {
    pub fn new(record_limit: usize, chunk_limit: usize) -> Result<Self, Error> {
        Ok(Self {
            broker: StdinDescriptorBroker::new(record_limit, chunk_limit)?,
            wait: None,
        })
    }
    pub fn begin(&mut self) -> Result<BeginRead, Error> {
        if self.wait.is_some() {
            return Err(Error::ReadBusy);
        }
        let lease = self.broker.claim(Kind::Read)?;
        match self.broker.request(lease) {
            Ok(Read::Pending) => {
                self.wait = Some(ReadWait {
                    lease,
                    retired: false,
                    abandoned: false,
                });
                Ok(BeginRead::Suspended(lease))
            }
            Ok(value) => Ok(BeginRead::Immediate(value)),
            Err(error) => {
                self.broker.cancel(lease);
                Err(error)
            }
        }
    }
    /// Called after the old carrier physically stops accessing its frame.
    pub fn retire(&mut self, lease: Lease) -> bool {
        let Some(wait) = self.wait.as_mut() else {
            return false;
        };
        if wait.lease != lease || wait.retired {
            return false;
        }
        wait.retired = true;
        if wait.abandoned {
            self.wait = None
        }
        true
    }
    /// Abandon only this continuation; physical transport still belongs to
    /// the descriptor. No successor reservation until the old carrier retires.
    pub fn abandon(&mut self, lease: Lease) -> bool {
        let Some(wait) = self.wait.as_mut() else {
            return false;
        };
        if wait.lease != lease || wait.abandoned {
            return false;
        }
        if !self.broker.cancel(lease) {
            return false;
        }
        wait.abandoned = true;
        if wait.retired {
            self.wait = None
        }
        true
    }
    /// Level-triggered non-consuming readiness, including accepted failure callbacks.
    pub fn wake_token(&self) -> Option<Lease> {
        let w = self.wait.as_ref()?;
        (w.retired && !w.abandoned && self.broker.ready(w.lease)).then_some(w.lease)
    }
    /// Scheduler rechecks on retirement, every accepted callback and publication.
    /// The exact lease is the one-shot wake token.
    pub fn dispatch(&mut self, lease: Lease) -> ResumeRead {
        let Some(wait) = self.wait.as_ref() else {
            return ResumeRead::Stale;
        };
        if wait.lease != lease || wait.abandoned {
            return ResumeRead::Stale;
        }
        if !wait.retired {
            return ResumeRead::Waiting;
        }
        match self.broker.poll(lease) {
            Ok(Read::Pending) => ResumeRead::Waiting,
            result => {
                self.wait = None;
                ResumeRead::Ready(result)
            }
        }
    }
    pub fn drive(&mut self) -> Result<Drive, Error> {
        self.broker.drive()
    }
    pub fn complete_chunk(
        &mut self,
        ticket: Chunk,
        result: Result<Option<&[u8]>, ()>,
    ) -> Result<(), Error> {
        self.broker.complete_chunk(ticket, result)
    }
    pub fn revoke(&mut self) -> Result<(), Error> {
        self.broker.revoke()?;
        if let Some(wait) = self.wait.as_mut() {
            wait.abandoned = true;
            if wait.retired {
                self.wait = None
            }
        }
        Ok(())
    }
    pub fn quiescent(&self) -> bool {
        self.wait.is_none() && self.broker.quiescent()
    }
}

// Persistent stream lease and per-demand carrier identity are distinct.
// Closing a stream abandons its current demand but cannot retire its carrier.
// Owner lane must authenticate each retirement; no guest or scheduler ABI.
static NEXT_STREAM_OP: AtomicU64 = AtomicU64::new(1);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamOp(u64);
#[derive(Debug, PartialEq, Eq)]
pub enum StreamNext {
    Immediate(Read),
    Suspended(StreamOp),
}
struct StreamWait {
    op: StreamOp,
    lease: Lease,
    retired: bool,
    abandoned: bool,
    held: bool,
    one_shot: bool,
}
pub struct StdinStreamContinuation {
    broker: StdinDescriptorBroker,
    stream: Option<Lease>,
    wait: Option<StreamWait>,
}
impl StdinStreamContinuation {
    pub fn new(record_limit: usize, chunk_limit: usize) -> Result<Self, Error> {
        Ok(Self {
            broker: StdinDescriptorBroker::new(record_limit, chunk_limit)?,
            stream: None,
            wait: None,
        })
    }
    pub fn open(&mut self) -> Result<Lease, Error> {
        if self.wait.is_some() {
            return Err(Error::ReadBusy);
        }
        let lease = self.broker.claim(Kind::Stream)?;
        self.stream = Some(lease);
        Ok(lease)
    }
    /// One broker for both one-shot and persistent stream authority.
    /// Both one-shot forms hold input until exact retired dispatch.
    pub fn begin_read(&mut self) -> Result<StreamOp, Error> {
        self.admit_read(false)
    }
    pub fn reserve_read(&mut self) -> Result<StreamOp, Error> {
        self.admit_read(true)
    }
    fn admit_read(&mut self, held: bool) -> Result<StreamOp, Error> {
        if self.wait.is_some() {
            return Err(Error::ReadBusy);
        }
        if self.stream.is_some() {
            return Err(Error::ConsumerBusy);
        }
        let op = StreamOp(
            NEXT_STREAM_OP
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                .map_err(|_| Error::IdentityExhausted)?,
        );
        let lease = self.broker.claim(Kind::Read)?;
        if let Err(e) = self.broker.reserve(lease) {
            self.broker.cancel(lease);
            return Err(e);
        }
        self.wait = Some(StreamWait {
            op,
            lease,
            retired: false,
            abandoned: false,
            held,
            one_shot: true,
        });
        Ok(op)
    }
    /// Select admission always returns a fresh operation, even if ready.
    pub fn reserve_next(&mut self, lease: Lease) -> Result<StreamOp, Error> {
        if self.stream != Some(lease) {
            return Err(Error::StaleLease);
        }
        if self.wait.is_some() {
            return Err(Error::ReadBusy);
        }
        let op = StreamOp(
            NEXT_STREAM_OP
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                .map_err(|_| Error::IdentityExhausted)?,
        );
        self.broker.reserve(lease)?;
        self.wait = Some(StreamWait {
            op,
            lease,
            retired: false,
            abandoned: false,
            held: true,
            one_shot: false,
        });
        Ok(op)
    }
    pub fn next(&mut self, lease: Lease) -> Result<StreamNext, Error> {
        if self.stream != Some(lease) {
            return Err(Error::StaleLease);
        }
        if self.wait.is_some() {
            return Err(Error::ReadBusy);
        }
        let op = StreamOp(
            NEXT_STREAM_OP
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                .map_err(|_| Error::IdentityExhausted)?,
        );
        match self.broker.request(lease) {
            Ok(Read::Pending) => {
                self.wait = Some(StreamWait {
                    op,
                    lease,
                    retired: false,
                    abandoned: false,
                    held: false,
                    one_shot: false,
                });
                Ok(StreamNext::Suspended(op))
            }
            Ok(value) => {
                if !matches!(value, Read::Record(_)) {
                    self.stream = None
                }
                Ok(StreamNext::Immediate(value))
            }
            Err(error) => {
                self.broker.cancel(lease);
                self.stream = None;
                Err(error)
            }
        }
    }
    fn held_live(&self, op: StreamOp) -> bool {
        self.wait
            .as_ref()
            .is_some_and(|w| w.op == op && w.held && !w.abandoned)
    }
    /// Trusted serialized owner lane: distinct mutable borrows exclude aliasing.
    /// No external callback between winner consumption and loser abandonment.
    /// Preflight every arm before consumption. Distinct mutable borrows
    /// prevent aliasing; cap bounds validation and loser cleanup.
    pub fn commit_many(arms: &mut [(&mut Self, StreamOp)], winner: usize) -> ResumeRead {
        if arms.len() < 2 || arms.len() > 64 || winner >= arms.len() {
            return ResumeRead::Stale;
        }
        if arms.iter().any(|(g, op)| !g.held_live(*op)) {
            return ResumeRead::Stale;
        }
        let (g, op) = &mut arms[winner];
        if g.wake_token() != Some(*op) {
            return ResumeRead::Waiting;
        }
        let r = g.dispatch(*op);
        for (i, (g, op)) in arms.iter_mut().enumerate() {
            if i != winner {
                assert!(g.abandon(*op), "serialized selection invariant");
            }
        }
        r
    }
    pub fn commit_pair(
        winner: &mut Self,
        w: StreamOp,
        loser: &mut Self,
        l: StreamOp,
    ) -> ResumeRead {
        Self::commit_many(&mut [(winner, w), (loser, l)], 0)
    }
    pub fn retire(&mut self, op: StreamOp) -> bool {
        let Some(w) = self.wait.as_mut() else {
            return false;
        };
        if w.op != op || w.retired {
            return false;
        }
        w.retired = true;
        if w.abandoned {
            self.wait = None
        }
        true
    }
    pub fn wake_token(&self) -> Option<StreamOp> {
        let w = self.wait.as_ref()?;
        (w.retired && !w.abandoned && self.broker.ready(w.lease)).then_some(w.op)
    }
    pub fn dispatch(&mut self, op: StreamOp) -> ResumeRead {
        let Some(w) = self.wait.as_ref() else {
            return ResumeRead::Stale;
        };
        if w.op != op || w.abandoned {
            return ResumeRead::Stale;
        }
        if !w.retired {
            return ResumeRead::Waiting;
        }
        match self.broker.poll(w.lease) {
            Ok(Read::Pending) => ResumeRead::Waiting,
            result => {
                if !matches!(result, Ok(Read::Record(_))) {
                    self.stream = None
                }
                self.wait = None;
                ResumeRead::Ready(result)
            }
        }
    }
    /// Losing select arm: preserve stream authority and descriptor-owned input.
    pub fn abandon(&mut self, op: StreamOp) -> bool {
        let Some(w) = self.wait.as_mut() else {
            return false;
        };
        if w.op != op || w.abandoned {
            return false;
        }
        if !(if w.one_shot {
            self.broker.cancel(w.lease)
        } else {
            self.broker.cancel_pending(w.lease)
        }) {
            return false;
        }
        w.abandoned = true;
        if w.retired {
            self.wait = None
        }
        true
    }
    pub fn close(&mut self, lease: Lease) -> bool {
        if self.stream != Some(lease) || !self.broker.cancel(lease) {
            return false;
        }
        self.stream = None;
        if let Some(w) = self.wait.as_mut() {
            w.abandoned = true;
            if w.retired {
                self.wait = None
            }
        }
        true
    }
    pub fn drive(&mut self) -> Result<Drive, Error> {
        self.broker.drive()
    }
    pub fn complete_chunk(
        &mut self,
        ticket: Chunk,
        result: Result<Option<&[u8]>, ()>,
    ) -> Result<(), Error> {
        self.broker.complete_chunk(ticket, result)
    }
    pub fn revoke(&mut self) -> Result<(), Error> {
        self.broker.revoke()?;
        self.stream = None;
        if let Some(w) = self.wait.as_mut() {
            w.abandoned = true;
            if w.retired {
                self.wait = None
            }
        }
        Ok(())
    }
    pub fn quiescent(&self) -> bool {
        self.wait.is_none() && self.broker.quiescent()
    }
}
