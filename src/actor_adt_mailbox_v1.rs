//! Serialized trusted-host DATA mailbox. Copies a validated frame on reserve.
//! No guest lowering, actor-reference authority, scheduler, or take! semantics.
use crate::actor_adt_data_wire_v1::{Value, WireError, decode};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};
#[derive(Clone, Debug)]
pub struct Ticket {
    owner: Arc<()>,
    serial: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Bounds,
    Closed,
    Full,
    Invalid(WireError),
    Ticket,
    Exhausted,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stats {
    pub reserved: usize,
    pub queued: usize,
    pub bytes: usize,
    pub closed: bool,
}
/// Host dequeue result, not a processing or durable settlement receipt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PollOutcome {
    Message(Value),
    OpenEmpty,
    ClosedDrained,
}
pub struct Mailbox {
    owner: Arc<()>,
    next: u64,
    slots: usize,
    capacity: usize,
    bytes: usize,
    closed: bool,
    pending: BTreeMap<u64, (usize, Value)>,
    queued: VecDeque<(u64, usize, Value)>,
}
impl Mailbox {
    pub fn new(slots: usize, capacity: usize) -> Result<Self, Error> {
        if !(1..=4096).contains(&slots) || !(7..=4096 * 265).contains(&capacity) {
            return Err(Error::Bounds);
        }
        Ok(Self {
            owner: Arc::new(()),
            next: 0,
            slots,
            capacity,
            bytes: 0,
            closed: false,
            pending: BTreeMap::new(),
            queued: VecDeque::new(),
        })
    }
    pub fn stats(&self) -> Stats {
        Stats {
            reserved: self.pending.len(),
            queued: self.queued.len(),
            bytes: self.bytes,
            closed: self.closed,
        }
    }
    pub fn reserve(&mut self, frame: &[u8]) -> Result<Ticket, Error> {
        if self.closed {
            return Err(Error::Closed);
        }
        let value = decode(frame).map_err(Error::Invalid)?;
        if self.pending.len() + self.queued.len() >= self.slots
            || frame.len() > self.capacity - self.bytes
        {
            return Err(Error::Full);
        }
        let serial = self.next.checked_add(1).ok_or(Error::Exhausted)?;
        self.pending.insert(serial, (frame.len(), value));
        self.bytes += frame.len();
        self.next = serial;
        Ok(Ticket {
            owner: self.owner.clone(),
            serial,
        })
    }
    fn verify(&self, t: &Ticket) -> Result<(), Error> {
        if !Arc::ptr_eq(&self.owner, &t.owner) || !self.pending.contains_key(&t.serial) {
            return Err(Error::Ticket);
        }
        Ok(())
    }
    pub fn commit(&mut self, t: &Ticket) -> Result<(), Error> {
        if self.closed {
            return Err(Error::Closed);
        }
        self.verify(t)?;
        self.queued.reserve(1);
        let (n, value) = self.pending.remove(&t.serial).expect("verified ticket");
        self.queued.push_back((t.serial, n, value));
        Ok(())
    }
    pub fn rollback(&mut self, t: &Ticket) -> Result<(), Error> {
        self.verify(t)?;
        self.bytes -= self.pending.remove(&t.serial).expect("verified ticket").0;
        Ok(())
    }
    pub fn poll(&mut self) -> PollOutcome {
        if let Some((_, n, v)) = self.queued.pop_front() {
            self.bytes -= n;
            PollOutcome::Message(v)
        } else if self.closed {
            PollOutcome::ClosedDrained
        } else {
            PollOutcome::OpenEmpty
        }
    }
    pub fn receive(&mut self) -> Option<Value> {
        match self.poll() {
            PollOutcome::Message(value) => Some(value),
            PollOutcome::OpenEmpty | PollOutcome::ClosedDrained => None,
        }
    }
    /// Terminal forced discard, distinct from close() (graceful drain).
    /// Returns a count, not a per-message settlement receipt.
    pub fn abort(&mut self) -> usize {
        self.close();
        let discarded = self.queued.len();
        self.queued.clear();
        self.bytes = 0;
        discarded
    }
    pub fn close(&mut self) {
        self.closed = true;
        self.bytes -= self.pending.values().map(|(n, _)| *n).sum::<usize>();
        self.pending.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor_adt_data_wire_v1::encode;
    #[test]
    fn transactional_fifo_snapshot_and_authority() {
        let mut a = Mailbox::new(2, 30).unwrap();
        let mut b = Mailbox::new(2, 30).unwrap();
        let mut wire = encode(&Value::SomeOk(42)).unwrap();
        let t = a.reserve(&wire).unwrap();
        wire.fill(0);
        let u = a.reserve(&encode(&Value::SomeOk(-1)).unwrap()).unwrap();
        let before = a.stats();
        assert_eq!(
            a.reserve(&encode(&Value::None).unwrap()).unwrap_err(),
            Error::Full
        );
        assert_eq!(b.commit(&t), Err(Error::Ticket));
        assert_eq!(a.stats(), before);
        a.commit(&u).unwrap();
        assert_eq!(a.commit(&u), Err(Error::Ticket));
        assert_eq!(a.rollback(&u), Err(Error::Ticket));
        a.commit(&t).unwrap();
        assert_eq!(a.stats().bytes, 30);
        assert_eq!(a.receive(), Some(Value::SomeOk(-1)));
        assert_eq!(a.receive(), Some(Value::SomeOk(42)));
        assert_eq!(a.stats().bytes, 0);
    }
    #[test]
    fn close_refunds_pending_and_drains_committed() {
        let mut m = Mailbox::new(3, 22).unwrap();
        let none = encode(&Value::None).unwrap();
        let a = m.reserve(&none).unwrap();
        let b = m.reserve(&none).unwrap();
        let c = m.reserve(&none).unwrap();
        m.commit(&a).unwrap();
        let before = m.stats();
        assert!(matches!(m.reserve(b"bad"), Err(Error::Invalid(_))));
        assert_eq!(m.stats(), before);
        m.rollback(&b).unwrap();
        assert_eq!(m.rollback(&b), Err(Error::Ticket));
        m.close();
        m.close();
        assert_eq!(
            m.stats(),
            Stats {
                reserved: 0,
                queued: 1,
                bytes: 7,
                closed: true
            }
        );
        assert_eq!(m.commit(&c), Err(Error::Closed));
        assert_eq!(m.rollback(&c), Err(Error::Ticket));
        assert_eq!(m.reserve(&none).unwrap_err(), Error::Closed);
        assert_eq!(m.receive(), Some(Value::None));
        assert_eq!(m.receive(), None);
        assert_eq!(m.stats().bytes, 0);
    }
    #[test]
    fn exhaustive_short_action_traces() {
        let frame = encode(&Value::None).unwrap();
        // Six actions over six turns: 46,656 traces with a two-slot/14-byte bound.
        for mut code in 0..46656 {
            let mut m = Mailbox::new(2, 14).unwrap();
            let mut tickets = Vec::new();
            let mut pending = Vec::new();
            let mut queued = 0;
            let mut closed = false;
            for _ in 0..6 {
                let op = code % 6;
                code /= 6;
                match op {
                    0 => {
                        let r = m.reserve(&frame);
                        if !closed && pending.len() + queued < 2 {
                            tickets.push(r.unwrap());
                            pending.push(tickets.len() - 1);
                        } else {
                            assert!(r.is_err());
                        }
                    }
                    1 | 2 => {
                        if let Some(t) = tickets.last() {
                            let index = tickets.len() - 1;
                            let live = pending.iter().position(|i| *i == index);
                            let r = if op == 1 { m.commit(t) } else { m.rollback(t) };
                            if let Some(i) = live {
                                assert!(r.is_ok());
                                pending.remove(i);
                                if op == 1 {
                                    queued += 1;
                                }
                            } else {
                                assert!(r.is_err());
                            }
                        }
                    }
                    3 => {
                        assert_eq!(m.receive().is_some(), queued > 0);
                        queued = queued.saturating_sub(1);
                    }
                    4 => {
                        m.close();
                        closed = true;
                        pending.clear();
                    }
                    _ => {
                        assert!(m.reserve(b"invalid").is_err());
                    }
                }
                assert_eq!(
                    m.stats(),
                    Stats {
                        reserved: pending.len(),
                        queued,
                        bytes: (pending.len() + queued) * 7,
                        closed
                    }
                );
            }
        }
    }
}

#[cfg(test)]
mod mixed_trace_tests {
    use super::*;
    use crate::actor_adt_data_wire_v1::encode;
    #[test]
    fn mixed_size_fifo_and_old_ticket_traces() {
        let vals = [Value::None, Value::SomeOk(-42), Value::SomeErr("é".into())];
        let sizes = [7usize, 15, 11];
        let frames: Vec<_> = vals.iter().map(|v| encode(v).unwrap()).collect();
        for (slots, cap) in [(2, 22), (3, 21)] {
            for start in 0..100000 {
                let mut code = start;
                let mut m = Mailbox::new(slots, cap).unwrap();
                let mut tickets = Vec::new();
                let mut pending: Vec<(usize, usize)> = Vec::new();
                let mut queue: VecDeque<usize> = VecDeque::new();
                let mut closed = false;
                for _ in 0..5 {
                    let op = code % 10;
                    code /= 10;
                    let bytes = pending.iter().map(|(_, k)| sizes[*k]).sum::<usize>()
                        + queue.iter().map(|k| sizes[*k]).sum::<usize>();
                    match op {
                        0..=2 => {
                            let r = m.reserve(&frames[op]);
                            if !closed
                                && pending.len() + queue.len() < slots
                                && bytes + sizes[op] <= cap
                            {
                                tickets.push(r.unwrap());
                                pending.push((tickets.len() - 1, op));
                            } else {
                                assert!(r.is_err());
                            }
                        }
                        3..=5 => {
                            if !tickets.is_empty() {
                                let i = if op == 4 { tickets.len() - 1 } else { 0 };
                                let pos = pending.iter().position(|(j, _)| *j == i);
                                let r = if op == 5 {
                                    m.rollback(&tickets[i])
                                } else {
                                    m.commit(&tickets[i])
                                };
                                if let Some(p) = pos {
                                    assert!(r.is_ok());
                                    let (_, k) = pending.remove(p);
                                    if op != 5 {
                                        queue.push_back(k);
                                    }
                                } else {
                                    assert!(r.is_err());
                                }
                            }
                        }
                        6 => {
                            let expected = match queue.pop_front() {
                                Some(k) => PollOutcome::Message(vals[k].clone()),
                                None if closed => PollOutcome::ClosedDrained,
                                None => PollOutcome::OpenEmpty,
                            };
                            assert_eq!(m.poll(), expected);
                        }
                        7 => {
                            m.close();
                            closed = true;
                            pending.clear();
                        }
                        8 => {
                            assert_eq!(m.abort(), queue.len());
                            queue.clear();
                            pending.clear();
                            closed = true;
                            assert_eq!(m.poll(), PollOutcome::ClosedDrained);
                        }
                        _ => assert!(m.reserve(b"bad").is_err()),
                    }
                    let used = pending.iter().map(|(_, k)| sizes[*k]).sum::<usize>()
                        + queue.iter().map(|k| sizes[*k]).sum::<usize>();
                    assert_eq!(
                        m.stats(),
                        Stats {
                            reserved: pending.len(),
                            queued: queue.len(),
                            bytes: used,
                            closed
                        }
                    );
                }
            }
        }
        println!("MIXED_ADT_TRACE_PASS|traces=200000|transitions=1000000");
    }
}

#[cfg(test)]
mod typed_lifecycle_tests {
    use super::*;
    use crate::actor_adt_data_wire_v1::encode;

    #[test]
    fn bounded_lifecycle_conservation() {
        let frame = encode(&Value::None).unwrap();
        for start in 0..117649 {
            let mut code = start;
            let mut m = Mailbox::new(2, 14).unwrap();
            let mut tickets = Vec::new();
            let mut pending = Vec::new();
            let (mut queued, mut accepted, mut delivered, mut discarded) = (0, 0, 0, 0);
            let mut closed = false;
            for _ in 0..6 {
                let op = code % 7;
                code /= 7;
                match op {
                    0 => {
                        let result = m.reserve(&frame);
                        if !closed && pending.len() + queued < 2 {
                            tickets.push(result.unwrap());
                            pending.push(tickets.len() - 1);
                        } else {
                            assert!(result.is_err());
                        }
                    }
                    1 | 2 => {
                        if let Some(ticket) = tickets.last() {
                            let index = tickets.len() - 1;
                            let pos = pending.iter().position(|i| *i == index);
                            let result = if op == 1 {
                                m.commit(ticket)
                            } else {
                                m.rollback(ticket)
                            };
                            if let Some(pos) = pos {
                                assert!(result.is_ok());
                                pending.remove(pos);
                                if op == 1 {
                                    queued += 1;
                                    accepted += 1;
                                }
                            } else {
                                assert!(result.is_err());
                            }
                        }
                    }
                    3 => {
                        let expected = if queued > 0 {
                            queued -= 1;
                            delivered += 1;
                            PollOutcome::Message(Value::None)
                        } else if closed {
                            PollOutcome::ClosedDrained
                        } else {
                            PollOutcome::OpenEmpty
                        };
                        assert_eq!(m.poll(), expected);
                    }
                    4 => {
                        m.close();
                        closed = true;
                        pending.clear();
                    }
                    5 => {
                        assert_eq!(m.abort(), queued);
                        discarded += queued;
                        queued = 0;
                        closed = true;
                        pending.clear();
                    }
                    _ => assert!(m.reserve(b"bad").is_err()),
                }
                assert_eq!(
                    m.stats(),
                    Stats {
                        reserved: pending.len(),
                        queued,
                        bytes: 7 * (pending.len() + queued),
                        closed,
                    }
                );
                assert_eq!(accepted, delivered + discarded + queued);
            }
        }
    }
}

#[cfg(test)]
mod terminal_ticket_tests {
    use super::*;
    use crate::actor_adt_data_wire_v1::encode;

    #[test]
    fn last_ticket_does_not_wrap_or_reuse_identity() {
        let frame = encode(&Value::None).unwrap();
        let mut mailbox = Mailbox::new(2, 14).unwrap();
        mailbox.next = u64::MAX - 1;
        let last = mailbox.reserve(&frame).unwrap();
        assert_eq!(last.serial, u64::MAX);
        let before = mailbox.stats();
        assert_eq!(mailbox.reserve(&frame).unwrap_err(), Error::Exhausted);
        assert_eq!(mailbox.stats(), before);
        mailbox.rollback(&last).unwrap();
        let before = mailbox.stats();
        assert_eq!(mailbox.reserve(&frame).unwrap_err(), Error::Exhausted);
        assert_eq!(mailbox.stats(), before);
        assert_eq!(mailbox.commit(&last), Err(Error::Ticket));
        let mut replacement = Mailbox::new(2, 14).unwrap();
        let fresh = replacement.reserve(&frame).unwrap();
        assert_eq!(replacement.commit(&last), Err(Error::Ticket));
        assert_eq!(replacement.rollback(&last), Err(Error::Ticket));
        replacement.commit(&fresh).unwrap();
        assert_eq!(replacement.poll(), PollOutcome::Message(Value::None));
        mailbox.close();
        assert_eq!(mailbox.poll(), PollOutcome::ClosedDrained);
    }
}

/// Mailbox-local reservation identity plus actual committed value.
/// The outer adapter must independently bind the mailbox and actor incarnation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayHead<'a> {
    Message { serial: u64, value: &'a Value },
    OpenEmpty,
    ClosedDrained,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReplayMismatch;

impl Mailbox {
    /// Observe commit order without consuming or granting dispatch authority.
    pub fn replay_head(&self) -> ReplayHead<'_> {
        match self.queued.front() {
            Some((serial, _, value)) => ReplayHead::Message {
                serial: *serial,
                value,
            },
            None if self.closed => ReplayHead::ClosedDrained,
            None => ReplayHead::OpenEmpty,
        }
    }

    /// Compare the full expected head before changing any state.
    /// This is a serialized host dequeue, not handler completion.
    pub fn replay_poll(&mut self, expected: ReplayHead<'_>) -> Result<PollOutcome, ReplayMismatch> {
        if self.replay_head() != expected {
            return Err(ReplayMismatch);
        }
        Ok(self.poll())
    }
}

#[cfg(test)]
mod replay_tests {
    use super::*;
    use crate::actor_adt_data_wire_v1::encode;

    #[test]
    fn replay_retains_commit_order_and_distinguishes_equal_values() {
        let value = Value::SomeOk(7);
        let wrong = Value::SomeOk(8);
        let frame = encode(&value).unwrap();
        for reverse in [false, true] {
            let mut m = Mailbox::new(3, 45).unwrap();
            let a = m.reserve(&frame).unwrap();
            let b = m.reserve(&frame).unwrap();
            let c = m.reserve(&frame).unwrap();
            assert_eq!(m.replay_head(), ReplayHead::OpenEmpty);
            let order = if reverse { [&b, &a] } else { [&a, &b] };
            for ticket in order {
                m.commit(ticket).unwrap();
            }
            m.close();
            assert_eq!(m.rollback(&c), Err(Error::Ticket));
            for ticket in order {
                let serial = ticket.serial;
                let expected = ReplayHead::Message {
                    serial,
                    value: &value,
                };
                assert_eq!(m.replay_head(), expected);
                let before = m.stats();
                for incorrect in [
                    ReplayHead::Message {
                        serial: serial + 1,
                        value: &value,
                    },
                    ReplayHead::Message {
                        serial,
                        value: &wrong,
                    },
                    ReplayHead::OpenEmpty,
                    ReplayHead::ClosedDrained,
                ] {
                    assert_eq!(m.replay_poll(incorrect), Err(ReplayMismatch));
                    assert_eq!(m.stats(), before);
                    assert_eq!(m.replay_head(), expected);
                }
                assert_eq!(
                    m.replay_poll(expected),
                    Ok(PollOutcome::Message(value.clone()))
                );
                assert_eq!(m.stats().bytes, before.bytes - frame.len());
            }
            assert_eq!(m.replay_head(), ReplayHead::ClosedDrained);
            assert_eq!(m.replay_poll(ReplayHead::OpenEmpty), Err(ReplayMismatch));
            assert_eq!(
                m.replay_poll(ReplayHead::ClosedDrained),
                Ok(PollOutcome::ClosedDrained)
            );
        }
    }

    #[test]
    fn abort_never_replays_discarded_message() {
        let mut m = Mailbox::new(1, 7).unwrap();
        let ticket = m.reserve(&encode(&Value::None).unwrap()).unwrap();
        m.commit(&ticket).unwrap();
        assert_eq!(m.abort(), 1);
        let before = m.stats();
        assert_eq!(
            m.replay_poll(ReplayHead::Message {
                serial: ticket.serial,
                value: &Value::None,
            }),
            Err(ReplayMismatch)
        );
        assert_eq!(m.stats(), before);
        assert_eq!(m.replay_head(), ReplayHead::ClosedDrained);
    }
}

/// Portable identity from a trusted runtime send admission, never from the replay trace.
/// This host adapter is serialized and deliberately lifetime-bounded; it is not a
/// concurrent scheduler, authorization mechanism, or production reclamation policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LogicalSendId {
    pub sender: u64,
    pub sender_incarnation: u64,
    pub sequence: u64,
    pub receiver: u64,
    pub receiver_incarnation: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopedError {
    Mailbox,
    Identity,
    Budget,
    Replay,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogicalHead<'a> {
    Message { id: LogicalSendId, value: &'a Value },
    OpenEmpty,
    ClosedDrained,
}
pub struct ScopedMailbox {
    inner: Mailbox,
    receiver: u64,
    incarnation: u64,
    budget: usize,
    // Retain bounded tombstones even after rollback, dequeue or abort.
    seen: std::collections::BTreeSet<LogicalSendId>,
    // All live reservations and committed messages; bool denotes commit.
    active: BTreeMap<u64, (LogicalSendId, bool)>,
}
impl ScopedMailbox {
    pub fn new(
        receiver: u64,
        incarnation: u64,
        slots: usize,
        capacity: usize,
        budget: usize,
    ) -> Result<Self, ScopedError> {
        if receiver == 0 || incarnation == 0 || budget == 0 || budget > 65536 {
            return Err(ScopedError::Identity);
        }
        Ok(Self {
            inner: Mailbox::new(slots, capacity).map_err(|_| ScopedError::Mailbox)?,
            receiver,
            incarnation,
            budget,
            seen: Default::default(),
            active: Default::default(),
        })
    }
    pub fn stats(&self) -> Stats {
        self.inner.stats()
    }
    pub fn reserve(&mut self, id: LogicalSendId, frame: &[u8]) -> Result<Ticket, ScopedError> {
        if id.sender == 0
            || id.sender_incarnation == 0
            || id.sequence == 0
            || id.receiver != self.receiver
            || id.receiver_incarnation != self.incarnation
            || self.seen.contains(&id)
        {
            return Err(ScopedError::Identity);
        }
        if self.seen.len() >= self.budget {
            return Err(ScopedError::Budget);
        }
        let ticket = self
            .inner
            .reserve(frame)
            .map_err(|_| ScopedError::Mailbox)?;
        self.seen.insert(id);
        self.active.insert(ticket.serial, (id, false));
        Ok(ticket)
    }
    pub fn commit(&mut self, ticket: &Ticket) -> Result<(), ScopedError> {
        self.inner
            .verify(ticket)
            .map_err(|_| ScopedError::Mailbox)?;
        let entry = self
            .active
            .get_mut(&ticket.serial)
            .ok_or(ScopedError::Identity)?;
        self.inner
            .commit(ticket)
            .map_err(|_| ScopedError::Mailbox)?;
        entry.1 = true;
        Ok(())
    }
    pub fn rollback(&mut self, ticket: &Ticket) -> Result<(), ScopedError> {
        self.inner
            .rollback(ticket)
            .map_err(|_| ScopedError::Mailbox)?;
        self.active.remove(&ticket.serial);
        Ok(())
    }
    pub fn replay_head(&self) -> Result<LogicalHead<'_>, ScopedError> {
        match self.inner.replay_head() {
            ReplayHead::Message { serial, value } => {
                let (id, committed) = self.active.get(&serial).ok_or(ScopedError::Identity)?;
                if !committed {
                    return Err(ScopedError::Identity);
                }
                Ok(LogicalHead::Message { id: *id, value })
            }
            ReplayHead::OpenEmpty => Ok(LogicalHead::OpenEmpty),
            ReplayHead::ClosedDrained => Ok(LogicalHead::ClosedDrained),
        }
    }
    pub fn replay_poll(&mut self, expected: LogicalHead<'_>) -> Result<PollOutcome, ScopedError> {
        if self.replay_head()? != expected {
            return Err(ScopedError::Replay);
        }
        let serial = match self.inner.replay_head() {
            ReplayHead::Message { serial, .. } => Some(serial),
            _ => None,
        };
        let outcome = self.inner.poll();
        if let Some(serial) = serial {
            self.active.remove(&serial);
        }
        Ok(outcome)
    }
    pub fn close(&mut self) {
        self.inner.close();
        self.active.retain(|_, (_, committed)| *committed);
    }
    pub fn abort(&mut self) -> usize {
        let discarded = self.inner.abort();
        self.active.clear();
        discarded
    }
}
#[cfg(test)]
mod scoped_replay_tests {
    use super::*;
    use crate::actor_adt_data_wire_v1::encode;
    fn id(sequence: u64) -> LogicalSendId {
        LogicalSendId {
            sender: 1,
            sender_incarnation: 1,
            sequence,
            receiver: 2,
            receiver_incarnation: 1,
        }
    }
    #[test]
    fn scoped_commit_order_and_full_identity() {
        let value = Value::None;
        let frame = encode(&value).unwrap();
        let mut m = ScopedMailbox::new(2, 1, 3, 21, 8).unwrap();
        let a = m.reserve(id(1), &frame).unwrap();
        let b = m.reserve(id(2), &frame).unwrap();
        let c = m.reserve(id(3), &frame).unwrap();
        assert_eq!(m.replay_head(), Ok(LogicalHead::OpenEmpty));
        assert_eq!(m.reserve(id(1), &frame).unwrap_err(), ScopedError::Identity);
        m.commit(&b).unwrap();
        m.rollback(&c).unwrap();
        m.commit(&a).unwrap();
        let before = m.stats();
        for wrong in [
            id(1),
            id(3),
            LogicalSendId { sender: 9, ..id(2) },
            LogicalSendId {
                sender_incarnation: 9,
                ..id(2)
            },
            LogicalSendId {
                receiver: 9,
                ..id(2)
            },
            LogicalSendId {
                receiver_incarnation: 9,
                ..id(2)
            },
        ] {
            assert_eq!(
                m.replay_poll(LogicalHead::Message {
                    id: wrong,
                    value: &value
                }),
                Err(ScopedError::Replay)
            );
            assert_eq!(m.stats(), before);
        }
        assert_eq!(
            m.replay_poll(LogicalHead::Message {
                id: id(2),
                value: &Value::SomeOk(1)
            }),
            Err(ScopedError::Replay)
        );
        for sequence in [2, 1] {
            assert_eq!(
                m.replay_poll(LogicalHead::Message {
                    id: id(sequence),
                    value: &value
                }),
                Ok(PollOutcome::Message(value.clone()))
            );
            assert_eq!(
                m.reserve(id(sequence), &frame).unwrap_err(),
                ScopedError::Identity
            );
        }
        assert_eq!(m.reserve(id(3), &frame).unwrap_err(), ScopedError::Identity);
        assert!(m.active.is_empty());
        assert_eq!(m.stats().bytes, 0);
    }
    #[test]
    fn scoped_close_abort_restart_and_budget() {
        let frame = encode(&Value::None).unwrap();
        let mut m = ScopedMailbox::new(2, 1, 2, 14, 2).unwrap();
        let a = m.reserve(id(1), &frame).unwrap();
        let b = m.reserve(id(2), &frame).unwrap();
        m.commit(&a).unwrap();
        m.close();
        assert_eq!(m.commit(&b), Err(ScopedError::Mailbox));
        assert_eq!(m.active.len(), 1);
        assert_eq!(m.abort(), 1);
        assert!(m.active.is_empty());
        assert_eq!(m.replay_head(), Ok(LogicalHead::ClosedDrained));
        let mut replacement = ScopedMailbox::new(2, 2, 1, 7, 1).unwrap();
        assert_eq!(
            replacement.reserve(id(1), &frame).unwrap_err(),
            ScopedError::Identity
        );
        let fresh = LogicalSendId {
            receiver_incarnation: 2,
            ..id(1)
        };
        let t = replacement.reserve(fresh, &frame).unwrap();
        assert_eq!(replacement.commit(&a), Err(ScopedError::Mailbox));
        replacement.rollback(&t).unwrap();
        assert_eq!(
            replacement.reserve(fresh, &frame).unwrap_err(),
            ScopedError::Identity
        );
        assert_eq!(
            replacement
                .reserve(
                    LogicalSendId {
                        sequence: 2,
                        ..fresh
                    },
                    &frame
                )
                .unwrap_err(),
            ScopedError::Budget
        );
        assert_eq!(replacement.stats().bytes, 0);
    }
    #[test]
    fn scoped_failed_reservation_does_not_burn_identity() {
        let frame = encode(&Value::None).unwrap();
        let mut m = ScopedMailbox::new(2, 1, 1, 7, 2).unwrap();
        let a = m.reserve(id(1), &frame).unwrap();
        assert_eq!(m.reserve(id(2), &frame).unwrap_err(), ScopedError::Mailbox);
        assert_eq!(m.seen.len(), 1);
        m.rollback(&a).unwrap();
        let b = m.reserve(id(2), &frame).unwrap();
        m.commit(&b).unwrap();
        assert_eq!(
            m.replay_head(),
            Ok(LogicalHead::Message {
                id: id(2),
                value: &Value::None
            })
        );
    }
}

/// Bounded, serialized, preloaded host mailbox scheduler. Owns the mailboxes
/// exclusively; the trace supplies neither eligibility nor runtime authority.
/// This is a DATA dispatch boundary only, not a compiled guest scheduler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScheduleError {
    Bounds,
    Diverged,
    Poisoned,
    Finished,
}

pub struct ScopedReplayScheduler {
    mailboxes: Vec<ScopedMailbox>,
    expected_steps: usize,
    consumed: usize,
    failed: bool,
    finished: bool,
}

impl ScopedReplayScheduler {
    pub fn new(
        mut mailboxes: Vec<ScopedMailbox>,
        expected_steps: usize,
    ) -> Result<Self, ScheduleError> {
        if mailboxes.is_empty() || mailboxes.len() > 64 || expected_steps > 65_536 {
            return Err(ScheduleError::Bounds);
        }
        mailboxes.sort_by_key(|m| (m.receiver, m.incarnation));
        if mailboxes.windows(2).any(|w| w[0].receiver == w[1].receiver) {
            return Err(ScheduleError::Bounds);
        }
        Ok(Self {
            mailboxes,
            expected_steps,
            consumed: 0,
            failed: false,
            finished: false,
        })
    }

    /// Canonical order is lexicographic LogicalSendId field order, not
    /// allocation order or mailbox-local reservation serial.
    pub fn enabled(&self) -> Result<Vec<LogicalSendId>, ScheduleError> {
        if self.failed {
            return Err(ScheduleError::Poisoned);
        }
        if self.finished {
            return Err(ScheduleError::Finished);
        }
        let mut ids = Vec::with_capacity(self.mailboxes.len());
        for mailbox in &self.mailboxes {
            if let LogicalHead::Message { id, .. } =
                mailbox.replay_head().map_err(|_| ScheduleError::Diverged)?
            {
                ids.push(id);
            }
        }
        ids.sort_unstable();
        Ok(ids)
    }

    pub fn consumed(&self) -> usize {
        self.consumed
    }

    fn fail<T>(&mut self) -> Result<T, ScheduleError> {
        self.failed = true;
        Err(ScheduleError::Diverged)
    }

    /// A trace step must match the complete actual enabled set, select one
    /// member and match its payload. Failure is sticky. No fallback selection.
    pub fn step(
        &mut self,
        ordinal: usize,
        expected_enabled: &[LogicalSendId],
        chosen: LogicalSendId,
        expected_value: &Value,
    ) -> Result<PollOutcome, ScheduleError> {
        if self.failed {
            return Err(ScheduleError::Poisoned);
        }
        if self.finished {
            return Err(ScheduleError::Finished);
        }
        if ordinal != self.consumed
            || self.consumed >= self.expected_steps
            || expected_enabled.len() > self.mailboxes.len()
        {
            return self.fail();
        }
        let actual = match self.enabled() {
            Ok(ids) => ids,
            Err(_) => return self.fail(),
        };
        if actual != expected_enabled || actual.binary_search(&chosen).is_err() {
            return self.fail();
        }
        let Some(mailbox) = self.mailboxes.iter_mut().find(|m| {
            m.receiver == chosen.receiver && m.incarnation == chosen.receiver_incarnation
        }) else {
            return self.fail();
        };
        match mailbox.replay_poll(LogicalHead::Message {
            id: chosen,
            value: expected_value,
        }) {
            Ok(PollOutcome::Message(value)) => {
                self.consumed += 1;
                Ok(PollOutcome::Message(value))
            }
            _ => self.fail(),
        }
    }

    /// Complete a preloaded drain campaign only, not arbitrary guest progress.
    /// Empty but reserved work is incomplete, as are truncated and extra steps.
    pub fn finish(&mut self) -> Result<(), ScheduleError> {
        if self.failed {
            return Err(ScheduleError::Poisoned);
        }
        if self.finished {
            return Err(ScheduleError::Finished);
        }
        if self.consumed != self.expected_steps
            || self.mailboxes.iter().any(|m| {
                let s = m.stats();
                s.queued != 0 || s.reserved != 0 || s.bytes != 0
            })
        {
            return self.fail();
        }
        self.finished = true;
        Ok(())
    }
}

#[cfg(test)]
mod schedule_gate_tests {
    use super::*;
    use crate::actor_adt_data_wire_v1::encode;

    fn id(receiver: u64, sequence: u64) -> LogicalSendId {
        LogicalSendId {
            sender: 1,
            sender_incarnation: 1,
            sequence,
            receiver,
            receiver_incarnation: 1,
        }
    }

    fn mailbox(receiver: u64, sequence: u64, commit: bool) -> ScopedMailbox {
        let mut m = ScopedMailbox::new(receiver, 1, 2, 30, 4).unwrap();
        let t = m
            .reserve(id(receiver, sequence), &encode(&Value::SomeOk(7)).unwrap())
            .unwrap();
        if commit {
            m.commit(&t).unwrap();
        }
        m
    }

    fn session() -> ScopedReplayScheduler {
        ScopedReplayScheduler::new(vec![mailbox(3, 1, true), mailbox(2, 2, true)], 2).unwrap()
    }

    #[test]
    fn both_legal_mailbox_orders_use_actual_dispatch() {
        let a = id(3, 1);
        let b = id(2, 2);
        for order in [[a, b], [b, a]] {
            let mut s = session();
            assert_eq!(s.enabled(), Ok(vec![a, b]));
            for (i, choice) in order.into_iter().enumerate() {
                let expected = if i == 0 { vec![a, b] } else { vec![choice] };
                assert_eq!(
                    s.step(i, &expected, choice, &Value::SomeOk(7)),
                    Ok(PollOutcome::Message(Value::SomeOk(7)))
                );
            }
            assert_eq!(s.enabled(), Ok(vec![]));
            assert_eq!(s.finish(), Ok(()));
            assert_eq!(s.finish(), Err(ScheduleError::Finished));
            assert_eq!(s.consumed(), 2);
        }
    }

    #[test]
    fn mismatch_is_sticky_and_preserves_all_mailboxes() {
        let a = id(3, 1);
        let b = id(2, 2);
        for (ordinal, set, chosen, value) in [
            (0, vec![a], a, Value::SomeOk(7)),
            (0, vec![b, a], a, Value::SomeOk(7)),
            (0, vec![a, a], a, Value::SomeOk(7)),
            (0, vec![a, b], id(3, 9), Value::SomeOk(7)),
            (0, vec![a, b], a, Value::SomeOk(8)),
            (1, vec![a, b], a, Value::SomeOk(7)),
        ] {
            let mut s = session();
            let before: Vec<_> = s.mailboxes.iter().map(|m| m.stats()).collect();
            assert_eq!(
                s.step(ordinal, &set, chosen, &value),
                Err(ScheduleError::Diverged)
            );
            assert_eq!(s.consumed(), 0);
            assert_eq!(
                s.mailboxes.iter().map(|m| m.stats()).collect::<Vec<_>>(),
                before
            );
            assert_eq!(
                s.step(0, &[a, b], a, &Value::SomeOk(7)),
                Err(ScheduleError::Poisoned)
            );
            assert_eq!(s.finish(), Err(ScheduleError::Poisoned));
        }
    }

    #[test]
    fn incomplete_or_overlong_trace_cannot_pass() {
        let a = id(3, 1);
        let b = id(2, 2);
        let mut s = session();
        s.step(0, &[a, b], a, &Value::SomeOk(7)).unwrap();
        assert_eq!(s.finish(), Err(ScheduleError::Diverged));
        assert_eq!(
            s.step(1, &[b], b, &Value::SomeOk(7)),
            Err(ScheduleError::Poisoned)
        );
        let mut s = ScopedReplayScheduler::new(vec![mailbox(2, 1, false)], 0).unwrap();
        assert_eq!(s.enabled(), Ok(vec![]));
        assert_eq!(s.finish(), Err(ScheduleError::Diverged));
        let mut s = ScopedReplayScheduler::new(vec![mailbox(2, 1, true)], 0).unwrap();
        assert_eq!(
            s.step(0, &[id(2, 1)], id(2, 1), &Value::SomeOk(7)),
            Err(ScheduleError::Diverged)
        );
        assert_eq!(s.consumed(), 0);
        assert!(matches!(
            ScopedReplayScheduler::new(vec![mailbox(2, 1, true), mailbox(2, 2, true)], 2),
            Err(ScheduleError::Bounds)
        ));
    }
}

/// Trusted, non-cloneable host session issuer. One registration per sender
/// incarnation for the lifetime of this issuer. Never reconstruct this
/// authority from replay input. Globally unique production incarnation
/// allocation and authenticated caller ownership are separate obligations.
pub struct HostSendIssuer {
    streams: BTreeMap<(u64, u64), u64>,
    max_streams: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueError {
    Bounds,
    Duplicate,
    UnknownSender,
    Exhausted,
    Admission(ScopedError),
}

impl HostSendIssuer {
    pub fn new(max_streams: usize) -> Result<Self, IssueError> {
        if !(1..=4096).contains(&max_streams) {
            return Err(IssueError::Bounds);
        }
        Ok(Self {
            streams: BTreeMap::new(),
            max_streams,
        })
    }

    pub fn register(&mut self, sender: u64, incarnation: u64) -> Result<(), IssueError> {
        if sender == 0 || incarnation == 0 {
            return Err(IssueError::Bounds);
        }
        let scope = (sender, incarnation);
        if self.streams.contains_key(&scope) {
            return Err(IssueError::Duplicate);
        }
        if self.streams.len() >= self.max_streams {
            return Err(IssueError::Bounds);
        }
        self.streams.insert(scope, 0);
        Ok(())
    }

    /// Issue from the actual sender and target mailbox, not a replay ID.
    /// Commit the sequence only after reservation succeeds. Rollback after
    /// successful reservation never rewinds the issuer. No wrap at u64::MAX.
    pub fn reserve(
        &mut self,
        sender: u64,
        sender_incarnation: u64,
        mailbox: &mut ScopedMailbox,
        frame: &[u8],
    ) -> Result<(LogicalSendId, Ticket), IssueError> {
        let last = self
            .streams
            .get_mut(&(sender, sender_incarnation))
            .ok_or(IssueError::UnknownSender)?;
        let sequence = last.checked_add(1).ok_or(IssueError::Exhausted)?;
        let id = LogicalSendId {
            sender,
            sender_incarnation,
            sequence,
            receiver: mailbox.receiver,
            receiver_incarnation: mailbox.incarnation,
        };
        let ticket = mailbox.reserve(id, frame).map_err(IssueError::Admission)?;
        *last = sequence;
        Ok((id, ticket))
    }
}

#[cfg(test)]
mod issuer_tests {
    use super::*;
    use crate::actor_adt_data_wire_v1::encode;

    #[test]
    fn actual_target_scope_and_monotone_sender_identity() {
        let frame = encode(&Value::None).unwrap();
        let mut issuer = HostSendIssuer::new(2).unwrap();
        issuer.register(9, 1).unwrap();
        assert_eq!(issuer.register(9, 1), Err(IssueError::Duplicate));
        issuer.register(9, 2).unwrap();
        assert_eq!(issuer.register(9, 3), Err(IssueError::Bounds));
        let mut a = ScopedMailbox::new(2, 1, 1, 7, 4).unwrap();
        let mut b = ScopedMailbox::new(3, 7, 1, 7, 4).unwrap();
        let (first, t) = issuer.reserve(9, 1, &mut a, &frame).unwrap();
        assert_eq!(
            (first.sequence, first.receiver, first.receiver_incarnation),
            (1, 2, 1)
        );
        assert!(matches!(
            issuer.reserve(9, 1, &mut a, &frame),
            Err(IssueError::Admission(_))
        ));
        a.rollback(&t).unwrap();
        let (second, t) = issuer.reserve(9, 1, &mut b, &frame).unwrap();
        assert_eq!(
            (
                second.sequence,
                second.receiver,
                second.receiver_incarnation
            ),
            (2, 3, 7)
        );
        b.commit(&t).unwrap();
        assert_eq!(
            b.replay_head(),
            Ok(LogicalHead::Message {
                id: second,
                value: &Value::None
            })
        );
        let (replacement, t) = issuer.reserve(9, 2, &mut a, &frame).unwrap();
        assert_eq!(
            (replacement.sender_incarnation, replacement.sequence),
            (2, 1)
        );
        a.rollback(&t).unwrap();
        assert!(matches!(
            issuer.reserve(8, 1, &mut a, &frame),
            Err(IssueError::UnknownSender)
        ));
    }

    #[test]
    fn final_sequence_is_issued_once_then_exhaustion_stutters() {
        let mut issuer = HostSendIssuer::new(1).unwrap();
        issuer.register(1, 1).unwrap();
        *issuer.streams.get_mut(&(1, 1)).unwrap() = u64::MAX - 1;
        let mut a = ScopedMailbox::new(2, 1, 1, 7, 3).unwrap();
        let frame = encode(&Value::None).unwrap();
        let (last, ticket) = issuer.reserve(1, 1, &mut a, &frame).unwrap();
        assert_eq!(last.sequence, u64::MAX);
        a.rollback(&ticket).unwrap();
        let before = a.stats();
        assert!(matches!(
            issuer.reserve(1, 1, &mut a, &frame),
            Err(IssueError::Exhausted)
        ));
        assert_eq!(a.stats(), before);
        assert_eq!(issuer.streams[&(1, 1)], u64::MAX);
    }
}
