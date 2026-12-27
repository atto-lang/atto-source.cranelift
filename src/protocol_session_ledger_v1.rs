//! Host-only session authority ledger. Not connected to compiler or mailbox.
#[cfg(feature = "loom")]
use loom::sync::Mutex;
use std::collections::BTreeMap;
use std::sync::Arc;
#[cfg(not(feature = "loom"))]
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub from: String,
    pub request: String,
    pub to: String,
    pub reply: String,
}
#[derive(Debug)]
pub struct Handle {
    session: u64,
    generation: u64,
    state: String,
}
impl Handle {
    pub fn state(&self) -> &str {
        &self.state
    }
}
#[derive(Debug)]
pub struct Pending {
    session: u64,
    generation: u64,
    ordinal: u64,
    rule: Rule,
    arbitrated: bool,
}
/// Classification at the prepare linearization point, not a guarantee that
/// authority remains live after concurrent operations. Unavailable is
/// fail-closed; neither it nor InvalidAuthority authorizes cleanup/refund.
#[derive(Debug)]
pub enum Preparation {
    Prepared(Arc<Pending>),
    InvalidAuthority,
    InvalidTransition,
    RetiredOrdinal,
    Unavailable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Prepared,
    Admitted,
    Committed,
    ReplyReady,
}
/// Host outcome arbiter. ReplyReady retains logical capacity and does not
/// mint a successor until a consumer claims it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageReply {
    Staged,
    AlreadyStaged,
    NotCommitted,
    WrongReply,
    InvalidAuthority,
    Unavailable,
}
#[derive(Debug)]
pub enum ClaimReply {
    Claimed(Arc<Handle>),
    Pending,
    InvalidAuthority,
    Unavailable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AwaitSettlement {
    NotAdmitted,
    OutcomeUnknown,
    Committed,
    DiscardedReply,
    InvalidAuthority,
    Unavailable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cancellation {
    Rejected,
    NotAdmitted,
    OutcomeUnknown,
    Committed,
}
enum Authority {
    Owned(Arc<Handle>),
    Pending(Arc<Pending>, Phase),
}
struct Slot {
    ordinal: u64,
    authority: Authority,
}
struct Inner {
    generation: u64,
    last_session: u64,
    retired: bool,
    slots: BTreeMap<u64, Slot>,
}
/// Arc copies do not duplicate authority: every operation validates allocation
/// identity under a single lock. Reply names are trusted host descriptors,
/// not authentication or compiler-resolved nominal types.
pub struct Ledger {
    initial: String,
    terminal: String,
    capacity: usize,
    limit: u64,
    rules: BTreeMap<(String, String), Rule>,
    inner: Mutex<Inner>,
}
impl Ledger {
    pub fn new(
        initial: &str,
        terminal: &str,
        capacity: usize,
        limit: u64,
        graph: Vec<Rule>,
    ) -> Result<Self, &'static str> {
        if initial.is_empty()
            || terminal.is_empty()
            || initial == terminal
            || capacity == 0
            || capacity > 256
            || limit == 0
            || graph.len() > 256
        {
            return Err("invalid bounds");
        }
        let mut rules = BTreeMap::new();
        for r in graph {
            if r.from.is_empty()
                || r.request.is_empty()
                || r.to.is_empty()
                || r.reply.is_empty()
                || r.from == terminal
            {
                return Err("invalid transition");
            }
            if rules
                .insert((r.from.clone(), r.request.clone()), r)
                .is_some()
            {
                return Err("duplicate transition");
            }
        }
        Ok(Self {
            initial: initial.into(),
            terminal: terminal.into(),
            capacity,
            limit,
            rules,
            inner: Mutex::new(Inner {
                generation: 1,
                last_session: 0,
                retired: false,
                slots: BTreeMap::new(),
            }),
        })
    }
    // A poisoned mutex is fail-closed; never recover possibly invalid authority.
    pub fn open(&self) -> Option<Arc<Handle>> {
        let mut i = self.inner.lock().ok()?;
        if i.retired || i.slots.len() >= self.capacity || i.last_session >= self.limit {
            return None;
        }
        let session = i.last_session.checked_add(1)?;
        let h = Arc::new(Handle {
            session,
            generation: i.generation,
            state: self.initial.clone(),
        });
        i.slots.insert(
            session,
            Slot {
                ordinal: 0,
                authority: Authority::Owned(h.clone()),
            },
        );
        i.last_session = session;
        Some(h)
    }
    fn owns(i: &Inner, h: &Arc<Handle>) -> bool {
        !i.retired
            && h.generation == i.generation
            && matches!(i.slots.get(&h.session), Some(Slot {authority: Authority::Owned(current), ..})
                if Arc::ptr_eq(h, current))
    }
    fn pending_phase(i: &Inner, p: &Arc<Pending>) -> Option<Phase> {
        if i.retired || p.generation != i.generation {
            return None;
        }
        let s = i.slots.get(&p.session)?;
        match &s.authority {
            Authority::Pending(current, phase)
                if s.ordinal == p.ordinal && Arc::ptr_eq(current, p) =>
            {
                Some(*phase)
            }
            _ => None,
        }
    }
    /// Compatibility projection. Callers needing ownership disposition must
    /// use prepare_outcome rather than interpreting None as retained ownership.
    pub fn prepare(&self, h: &Arc<Handle>, request: &str) -> Option<Arc<Pending>> {
        match self.prepare_outcome(h, request) {
            Preparation::Prepared(p) => Some(p),
            _ => None,
        }
    }
    pub fn prepare_outcome(&self, h: &Arc<Handle>, request: &str) -> Preparation {
        self.prepare_mode(h, request, false)
    }
    /// Select the staged-reply protocol atomically with preparation.
    /// Legacy reply/cancel cannot consume a ticket issued in this mode.
    pub fn prepare_arbitrated(&self, h: &Arc<Handle>, request: &str) -> Preparation {
        self.prepare_mode(h, request, true)
    }
    fn prepare_mode(&self, h: &Arc<Handle>, request: &str, arbitrated: bool) -> Preparation {
        let Ok(mut i) = self.inner.lock() else {
            return Preparation::Unavailable;
        };
        if !Self::owns(&i, h) {
            return Preparation::InvalidAuthority;
        }
        let Some(rule) = self
            .rules
            .get(&(h.state.clone(), request.to_owned()))
            .cloned()
        else {
            return Preparation::InvalidTransition;
        };
        let Some(ordinal) = i.slots.get(&h.session).map(|s| s.ordinal) else {
            return Preparation::Unavailable;
        };
        if ordinal >= self.limit {
            i.slots.remove(&h.session);
            return Preparation::RetiredOrdinal;
        }
        let Some(ordinal) = ordinal.checked_add(1) else {
            return Preparation::Unavailable;
        };
        let p = Arc::new(Pending {
            session: h.session,
            generation: i.generation,
            ordinal,
            rule,
            arbitrated,
        });
        let Some(s) = i.slots.get_mut(&h.session) else {
            return Preparation::Unavailable;
        };
        s.ordinal = ordinal;
        s.authority = Authority::Pending(p.clone(), Phase::Prepared);
        Preparation::Prepared(p)
    }
    fn advance(&self, p: &Arc<Pending>, from: Phase, to: Phase) -> bool {
        let Ok(mut i) = self.inner.lock() else {
            return false;
        };
        if Self::pending_phase(&i, p) != Some(from) {
            return false;
        }
        if let Some(s) = i.slots.get_mut(&p.session) {
            s.authority = Authority::Pending(p.clone(), to);
            true
        } else {
            false
        }
    }
    pub fn admit(&self, p: &Arc<Pending>) -> bool {
        self.advance(p, Phase::Prepared, Phase::Admitted)
    }
    pub fn commit(&self, p: &Arc<Pending>) -> bool {
        self.advance(p, Phase::Admitted, Phase::Committed)
    }
    pub fn reply(&self, p: &Arc<Pending>, reply_type: &str) -> Option<Arc<Handle>> {
        if p.arbitrated {
            return None;
        }
        let mut i = self.inner.lock().ok()?;
        if Self::pending_phase(&i, p) != Some(Phase::Committed) || p.rule.reply != reply_type {
            return None;
        }
        let h = Arc::new(Handle {
            session: p.session,
            generation: i.generation,
            state: p.rule.to.clone(),
        });
        i.slots.get_mut(&p.session)?.authority = Authority::Owned(h.clone());
        Some(h)
    }
    pub fn cancel_outcome(&self, p: &Arc<Pending>) -> Cancellation {
        if p.arbitrated {
            return Cancellation::Rejected;
        }
        let Ok(mut i) = self.inner.lock() else {
            return Cancellation::Rejected;
        };
        let outcome = match Self::pending_phase(&i, p) {
            None | Some(Phase::ReplyReady) => return Cancellation::Rejected,
            Some(Phase::Prepared) => Cancellation::NotAdmitted,
            Some(Phase::Admitted) => Cancellation::OutcomeUnknown,
            Some(Phase::Committed) => Cancellation::Committed,
        };
        i.slots.remove(&p.session);
        outcome
    }
    /// Stage a trusted host reply descriptor. No payload/authentication or
    /// physical settlement is implied. Duplicate descriptors do not mint owners.
    pub fn stage_reply(&self, p: &Arc<Pending>, reply_type: &str) -> StageReply {
        let Ok(mut i) = self.inner.lock() else {
            return StageReply::Unavailable;
        };
        if !p.arbitrated {
            return StageReply::InvalidAuthority;
        }
        let Some(phase) = Self::pending_phase(&i, p) else {
            return StageReply::InvalidAuthority;
        };
        if p.rule.reply != reply_type {
            return StageReply::WrongReply;
        }
        match phase {
            Phase::Prepared | Phase::Admitted => StageReply::NotCommitted,
            Phase::ReplyReady => StageReply::AlreadyStaged,
            Phase::Committed => {
                let Some(slot) = i.slots.get_mut(&p.session) else {
                    return StageReply::Unavailable;
                };
                slot.authority = Authority::Pending(p.clone(), Phase::ReplyReady);
                StageReply::Staged
            }
        }
    }
    /// Exactly one successful claim can mint the successor. A failure path
    /// must not treat InvalidAuthority as proof of settlement after a claim.
    pub fn claim_reply(&self, p: &Arc<Pending>) -> ClaimReply {
        let Ok(mut i) = self.inner.lock() else {
            return ClaimReply::Unavailable;
        };
        if !p.arbitrated {
            return ClaimReply::InvalidAuthority;
        }
        match Self::pending_phase(&i, p) {
            None => ClaimReply::InvalidAuthority,
            Some(Phase::Prepared | Phase::Admitted | Phase::Committed) => ClaimReply::Pending,
            Some(Phase::ReplyReady) => {
                let h = Arc::new(Handle {
                    session: p.session,
                    generation: i.generation,
                    state: p.rule.to.clone(),
                });
                let Some(slot) = i.slots.get_mut(&p.session) else {
                    return ClaimReply::Unavailable;
                };
                slot.authority = Authority::Owned(h.clone());
                ClaimReply::Claimed(h)
            }
        }
    }
    /// Settle an unclaimed await, including a staged reply, without minting
    /// or losing a successor. After claim, the actual successor owns cleanup.
    /// These outcomes concern logical authority only, not physical resources.
    pub fn settle_await(&self, p: &Arc<Pending>) -> AwaitSettlement {
        let Ok(mut i) = self.inner.lock() else {
            return AwaitSettlement::Unavailable;
        };
        if !p.arbitrated {
            return AwaitSettlement::InvalidAuthority;
        }
        let outcome = match Self::pending_phase(&i, p) {
            None => return AwaitSettlement::InvalidAuthority,
            Some(Phase::Prepared) => AwaitSettlement::NotAdmitted,
            Some(Phase::Admitted) => AwaitSettlement::OutcomeUnknown,
            Some(Phase::Committed) => AwaitSettlement::Committed,
            Some(Phase::ReplyReady) => AwaitSettlement::DiscardedReply,
        };
        i.slots.remove(&p.session);
        outcome
    }
    pub fn cancel(&self, p: &Arc<Pending>) -> bool {
        self.cancel_outcome(p) != Cancellation::Rejected
    }
    pub fn abort(&self, h: &Arc<Handle>) -> bool {
        let Ok(mut i) = self.inner.lock() else {
            return false;
        };
        if !Self::owns(&i, h) {
            return false;
        }
        i.slots.remove(&h.session);
        true
    }
    pub fn complete(&self, h: &Arc<Handle>) -> bool {
        if h.state != self.terminal {
            return false;
        }
        self.abort(h)
    }
    /// Counts live logical session slots (owned or pending, including staged
    /// replies). None means accounting unavailable, never an empty ledger.
    /// This is only a snapshot; stable drain requires external admission sealing.
    pub fn outstanding(&self) -> Option<usize> {
        Some(self.inner.lock().ok()?.slots.len())
    }
    pub fn restart(&self) -> bool {
        let Ok(mut i) = self.inner.lock() else {
            return false;
        };
        i.slots.clear();
        if i.retired || i.generation >= self.limit {
            i.retired = true;
            return false;
        }
        i.generation += 1;
        i.last_session = 0;
        true
    }
}

#[cfg(all(test, not(feature = "loom")))]
mod machine_width_boundary_tests {
    use super::*;

    fn ledger(limit: u64) -> Ledger {
        Ledger::new(
            "Start",
            "End",
            1,
            limit,
            vec![Rule {
                from: "Start".into(),
                request: "Read".into(),
                to: "Start".into(),
                reply: "Read".into(),
            }],
        )
        .unwrap()
    }

    #[test]
    fn typed_prepare_preserves_distinctions_and_rule_precedence() {
        for limit in [1, 2, u64::MAX] {
            let l = ledger(limit);
            let foreign = ledger(limit);
            let h = l.open().unwrap();
            let other = foreign.open().unwrap();
            assert!(matches!(
                l.prepare_outcome(&other, "Read"),
                Preparation::InvalidAuthority
            ));
            l.inner
                .lock()
                .unwrap()
                .slots
                .get_mut(&h.session)
                .unwrap()
                .ordinal = limit - 1;
            let Preparation::Prepared(p) = l.prepare_outcome(&h, "Read") else {
                panic!("last ordinal");
            };
            assert_eq!(p.ordinal, limit);
            assert!(matches!(
                l.prepare_outcome(&h, "Wrong"),
                Preparation::InvalidAuthority
            ));
            assert!(l.admit(&p) && l.commit(&p));
            let next = l.reply(&p, "Read").unwrap();
            assert!(matches!(
                l.prepare_outcome(&next, "Wrong"),
                Preparation::InvalidTransition
            ));
            assert!(l.open().is_none());
            assert!(matches!(
                l.prepare_outcome(&next, "Read"),
                Preparation::RetiredOrdinal
            ));
            assert!(matches!(
                l.prepare_outcome(&next, "Read"),
                Preparation::InvalidAuthority
            ));
            assert!(!l.abort(&next) && !l.cancel(&p));
            assert!(foreign.abort(&other));
            assert!(l.inner.lock().unwrap().slots.is_empty());
        }
    }

    #[test]
    fn typed_prepare_poison_is_unavailable_not_retirement() {
        let l = ledger(2);
        let h = l.open().unwrap();
        let result = std::panic::catch_unwind(|| {
            let _guard = l.inner.lock().unwrap();
            panic!("test poison");
        });
        assert!(result.is_err());
        assert!(matches!(
            l.prepare_outcome(&h, "Read"),
            Preparation::Unavailable
        ));
        assert!(l.prepare(&h, "Read").is_none());
        assert!(!l.abort(&h));
        assert!(l.open().is_none());
    }

    #[test]
    fn arbitrated_reply_mode_isolation_and_exact_claim() {
        let l = ledger(8);
        let foreign = ledger(8);
        let old = l.open().unwrap();
        let Preparation::Prepared(p) = l.prepare_arbitrated(&old, "Read") else {
            panic!("prepare");
        };
        assert!(!l.abort(&old) && !l.cancel(&p));
        assert!(matches!(l.claim_reply(&p), ClaimReply::Pending));
        assert_eq!(l.stage_reply(&p, "Read"), StageReply::NotCommitted);
        assert!(l.admit(&p));
        assert_eq!(l.stage_reply(&p, "Read"), StageReply::NotCommitted);
        assert!(l.commit(&p));
        let Preparation::Prepared(q) = foreign.prepare_arbitrated(&foreign.open().unwrap(), "Read")
        else {
            panic!("foreign");
        };
        assert!(foreign.admit(&q) && foreign.commit(&q));
        assert_eq!(l.stage_reply(&q, "Read"), StageReply::InvalidAuthority);
        assert_eq!(l.settle_await(&q), AwaitSettlement::InvalidAuthority);
        assert_eq!(l.stage_reply(&p, "Wrong"), StageReply::WrongReply);
        assert_eq!(l.stage_reply(&p, "Read"), StageReply::Staged);
        assert_eq!(l.stage_reply(&p, "Read"), StageReply::AlreadyStaged);
        assert_eq!(l.stage_reply(&p, "Wrong"), StageReply::WrongReply);
        assert!(l.open().is_none() && l.reply(&p, "Read").is_none() && !l.cancel(&p));
        assert!(!l.admit(&p) && !l.commit(&p));
        let ClaimReply::Claimed(h) = l.claim_reply(&p) else {
            panic!("claim");
        };
        assert_eq!(h.state(), "Start");
        assert!(matches!(l.claim_reply(&p), ClaimReply::InvalidAuthority));
        assert_eq!(l.settle_await(&p), AwaitSettlement::InvalidAuthority);
        assert!(l.open().is_none() && l.abort(&h) && !l.abort(&h));
        assert_eq!(foreign.settle_await(&q), AwaitSettlement::Committed);
        let legacy = l.prepare(&l.open().unwrap(), "Read").unwrap();
        assert_eq!(l.stage_reply(&legacy, "Read"), StageReply::InvalidAuthority);
        assert!(matches!(
            l.claim_reply(&legacy),
            ClaimReply::InvalidAuthority
        ));
        assert_eq!(l.settle_await(&legacy), AwaitSettlement::InvalidAuthority);
        assert!(l.cancel(&legacy));
    }

    #[test]
    fn arbitrated_settlement_phase_and_restart() {
        for phase in 0..4 {
            let l = ledger(8);
            let Preparation::Prepared(p) = l.prepare_arbitrated(&l.open().unwrap(), "Read") else {
                panic!("prepare");
            };
            if phase >= 1 {
                assert!(l.admit(&p));
            }
            if phase >= 2 {
                assert!(l.commit(&p));
            }
            if phase == 3 {
                assert_eq!(l.stage_reply(&p, "Read"), StageReply::Staged);
            }
            assert_eq!(
                l.settle_await(&p),
                [
                    AwaitSettlement::NotAdmitted,
                    AwaitSettlement::OutcomeUnknown,
                    AwaitSettlement::Committed,
                    AwaitSettlement::DiscardedReply
                ][phase]
            );
            assert_eq!(l.settle_await(&p), AwaitSettlement::InvalidAuthority);
            assert!(matches!(l.claim_reply(&p), ClaimReply::InvalidAuthority));
            assert_eq!(l.stage_reply(&p, "Read"), StageReply::InvalidAuthority);
            assert!(l.abort(&l.open().unwrap()));
        }
        let l = ledger(8);
        let Preparation::Prepared(p) = l.prepare_arbitrated(&l.open().unwrap(), "Read") else {
            panic!("prepare");
        };
        assert!(l.admit(&p) && l.commit(&p));
        assert_eq!(l.stage_reply(&p, "Read"), StageReply::Staged);
        assert!(l.restart());
        let fresh = l.open().unwrap();
        assert_eq!(l.settle_await(&p), AwaitSettlement::InvalidAuthority);
        assert!(matches!(l.claim_reply(&p), ClaimReply::InvalidAuthority));
        assert!(l.abort(&fresh));
    }

    #[test]
    fn arbitrated_poison_is_not_settlement() {
        let l = ledger(8);
        let Preparation::Prepared(p) = l.prepare_arbitrated(&l.open().unwrap(), "Read") else {
            panic!("prepare");
        };
        assert!(l.admit(&p) && l.commit(&p));
        assert_eq!(l.stage_reply(&p, "Read"), StageReply::Staged);
        assert!(
            std::panic::catch_unwind(|| {
                let _guard = l.inner.lock().unwrap();
                panic!("test poison");
            })
            .is_err()
        );
        assert_eq!(l.stage_reply(&p, "Read"), StageReply::Unavailable);
        assert!(matches!(l.claim_reply(&p), ClaimReply::Unavailable));
        assert_eq!(l.settle_await(&p), AwaitSettlement::Unavailable);
    }

    // Seed reachable counter projections under the ordinary lock. No production
    // setter, unsafe code, or replacement of the actual ledger transitions.
    #[test]
    fn issuance_reaches_last_id_without_refund_or_wrap() {
        for limit in [u64::MAX - 1, u64::MAX] {
            let l = ledger(limit);
            l.inner.lock().unwrap().last_session = limit - 1;
            let h = l.open().unwrap();
            assert_eq!(h.session, limit);
            assert!(l.open().is_none());
            assert!(l.abort(&h));
            assert!(!l.abort(&h) && l.open().is_none());
            assert_eq!(l.inner.lock().unwrap().last_session, limit);
        }
    }

    #[test]
    fn ordinal_exhaustion_retires_only_authorized_valid_edge() {
        for limit in [u64::MAX - 1, u64::MAX] {
            let l = ledger(limit);
            let h = l.open().unwrap();
            l.inner
                .lock()
                .unwrap()
                .slots
                .get_mut(&h.session)
                .unwrap()
                .ordinal = limit - 1;
            let p = l.prepare(&h, "Read").unwrap();
            assert_eq!(p.ordinal, limit);
            assert!(l.admit(&p) && l.commit(&p));
            let next = l.reply(&p, "Read").unwrap();
            assert!(l.prepare(&next, "Wrong").is_none() && l.open().is_none());
            assert!(l.prepare(&next, "Read").is_none());
            assert!(!l.abort(&next) && !l.admit(&p) && !l.commit(&p));
            assert_eq!(l.cancel_outcome(&p), Cancellation::Rejected);
            assert!(l.reply(&p, "Read").is_none());
            let fresh = l.open().unwrap();
            assert_eq!(fresh.session, 2);
            assert!(l.abort(&fresh));
        }
    }

    #[test]
    fn final_generation_rejects_stale_authority_and_is_absorbing() {
        for limit in [u64::MAX - 1, u64::MAX] {
            let l = ledger(limit);
            l.inner.lock().unwrap().generation = limit - 1;
            let h = l.open().unwrap();
            let p = l.prepare(&h, "Read").unwrap();
            assert!(l.restart());
            let fresh = l.open().unwrap();
            let q = l.prepare(&fresh, "Read").unwrap();
            assert_eq!(q.generation, limit);
            assert_eq!(q.session, p.session);
            assert_eq!(q.ordinal, p.ordinal);
            assert!(!l.admit(&p) && !l.commit(&p) && !l.cancel(&p));
            assert!(l.reply(&p, "Read").is_none());
            assert!(l.admit(&q) && l.commit(&q));
            assert!(!l.restart() && !l.restart() && l.open().is_none());
            assert!(l.reply(&q, "Read").is_none() && !l.cancel(&q));
            let i = l.inner.lock().unwrap();
            assert!(i.retired && i.slots.is_empty());
            assert_eq!(i.generation, limit);
        }
    }

    #[test]
    fn concurrent_machine_width_authority_boundaries() {
        for limit in [u64::MAX - 1, u64::MAX] {
            for _ in 0..100 {
                let l = ledger(limit);
                l.inner.lock().unwrap().last_session = limit - 1;
                let gate = std::sync::Barrier::new(2);
                let (a, b) = std::thread::scope(|scope| {
                    let a = scope.spawn(|| {
                        gate.wait();
                        l.open()
                    });
                    let b = scope.spawn(|| {
                        gate.wait();
                        l.open()
                    });
                    (a.join().unwrap(), b.join().unwrap())
                });
                assert_ne!(a.is_some(), b.is_some());
                let h = a.or(b).unwrap();
                assert_eq!(h.session, limit);
                assert!(l.abort(&h) && l.open().is_none());

                let m = ledger(limit);
                let h = m.open().unwrap();
                m.inner
                    .lock()
                    .unwrap()
                    .slots
                    .get_mut(&h.session)
                    .unwrap()
                    .ordinal = limit - 1;
                let gate = std::sync::Barrier::new(2);
                let (a, b) = std::thread::scope(|scope| {
                    let a = scope.spawn(|| {
                        gate.wait();
                        m.prepare(&h, "Read")
                    });
                    let b = scope.spawn(|| {
                        gate.wait();
                        m.prepare(&h, "Read")
                    });
                    (a.join().unwrap(), b.join().unwrap())
                });
                assert_ne!(a.is_some(), b.is_some());
                let p = a.or(b).unwrap();
                assert_eq!(p.ordinal, limit);
                assert!(m.admit(&p) && m.commit(&p));
                let h = m.reply(&p, "Read").unwrap();
                assert!(m.prepare(&h, "Read").is_none() && !m.abort(&h));
                assert!(!m.cancel(&p) && m.abort(&m.open().unwrap()));

                let n = ledger(limit);
                n.inner.lock().unwrap().generation = limit - 1;
                let p = n.prepare(&n.open().unwrap(), "Read").unwrap();
                let gate = std::sync::Barrier::new(2);
                let (a, b) = std::thread::scope(|scope| {
                    let a = scope.spawn(|| {
                        gate.wait();
                        n.restart()
                    });
                    let b = scope.spawn(|| {
                        gate.wait();
                        n.restart()
                    });
                    (a.join().unwrap(), b.join().unwrap())
                });
                assert_ne!(a, b);
                assert!(n.open().is_none() && !n.restart() && !n.admit(&p) && !n.cancel(&p));
                assert_eq!(n.inner.lock().unwrap().generation, limit);
            }
        }
        println!("PASS machine-width concurrent boundaries=600 HOST_ONLY");
    }
}
