//! Model-check actual session ledger operations with the Loom mutex.
//! Immutable authority tokens retain std::sync::Arc; their reference counts are
//! not part of the modeled synchronization. No scheduler/guest proof.
#[path = "../../../src/protocol_session_ledger_v1.rs"]
mod ledger;
use ledger::{AwaitSettlement, Cancellation, ClaimReply, Ledger, Preparation, Rule, StageReply};
use loom::{sync::Arc, thread};

fn make(limit: u64, capacity: usize) -> Arc<Ledger> {
    Arc::new(Ledger::new("Start", "End", capacity, limit, vec![
        Rule { from: "Start".into(), request: "Read".into(), to: "Start".into(), reply: "Ack".into() },
        Rule { from: "Start".into(), request: "Close".into(), to: "End".into(), reply: "Closed".into() },
    ]).unwrap())
}

#[test]
fn final_slot_and_final_identity() {
    for (limit, capacity) in [(2,1),(1,2)] {
        loom::model(move || {
            let l = make(limit,capacity);
            let a = l.clone(); let b = l.clone();
            let a = thread::spawn(move || a.open());
            let b = thread::spawn(move || b.open());
            let a = a.join().unwrap(); let b = b.join().unwrap();
            assert_ne!(a.is_some(), b.is_some());
            assert!(l.open().is_none());
            assert!(l.abort(&a.or(b).unwrap()));
            if limit == 2 { assert!(l.abort(&l.open().unwrap())); }
            assert!(l.open().is_none());
        });
    }
}

#[test]
fn duplicate_prepare_and_cancel_admission() {
    loom::model(|| {
        let l = make(3,1); let h = l.open().unwrap();
        let a = l.clone(); let b = l.clone();
        let x = h.clone(); let y = h.clone();
        let a = thread::spawn(move || a.prepare(&x,"Read"));
        let b = thread::spawn(move || b.prepare(&y,"Read"));
        let a = a.join().unwrap(); let b = b.join().unwrap();
        assert_ne!(a.is_some(), b.is_some());
        let p = a.or(b).unwrap();
        assert!(!l.abort(&h) && l.open().is_none());
        let a = l.clone(); let b = l.clone();
        let x = p.clone(); let y = p.clone();
        let a = thread::spawn(move || a.admit(&x));
        let b = thread::spawn(move || b.cancel_outcome(&y));
        let admitted = a.join().unwrap(); let outcome = b.join().unwrap();
        assert_eq!(outcome,if admitted { Cancellation::OutcomeUnknown } else { Cancellation::NotAdmitted });
        assert!(!l.admit(&p) && !l.commit(&p) && !l.cancel(&p));
        assert!(l.abort(&l.open().unwrap()));
    });
}

#[test]
fn prepare_vs_abort() {
    loom::model(|| {
        let l = make(2,1); let h = l.open().unwrap();
        let a = l.clone(); let b = l.clone();
        let x = h.clone(); let y = h.clone();
        let a = thread::spawn(move || a.prepare(&x,"Read"));
        let b = thread::spawn(move || b.abort(&y));
        let p = a.join().unwrap(); let aborted = b.join().unwrap();
        assert_ne!(p.is_some(),aborted);
        if let Some(p) = p { assert!(l.cancel(&p)); }
        assert!(l.abort(&l.open().unwrap()) && l.open().is_none());
    });
}

#[test]
fn reply_vs_cancel() {
    loom::model(|| {
        let l = make(2,1);
        let p = l.prepare(&l.open().unwrap(),"Close").unwrap();
        assert!(l.admit(&p) && l.commit(&p));
        let a = l.clone(); let b = l.clone();
        let x = p.clone(); let y = p.clone();
        let a = thread::spawn(move || a.reply(&x,"Closed"));
        let b = thread::spawn(move || b.cancel_outcome(&y));
        let reply = a.join().unwrap(); let outcome = b.join().unwrap();
        if let Some(h) = reply {
            assert_eq!(outcome,Cancellation::Rejected);
            assert_eq!(h.state(),"End");
            assert!(l.complete(&h) && !l.complete(&h));
        } else { assert_eq!(outcome,Cancellation::Committed); }
        assert!(!l.cancel(&p) && l.reply(&p,"Closed").is_none());
        assert!(l.abort(&l.open().unwrap()));
    });
}

#[test]
fn final_restart_and_stale_pending() {
    loom::model(|| {
        let l = make(2,1); let p = l.prepare(&l.open().unwrap(),"Read").unwrap();
        let a = l.clone(); let b = l.clone();
        let a = thread::spawn(move || a.restart());
        let b = thread::spawn(move || b.restart());
        assert_ne!(a.join().unwrap(), b.join().unwrap());
        assert!(l.open().is_none() && !l.restart() && !l.admit(&p) && !l.cancel(&p));
    });
}

#[test]
fn reply_vs_cleanup_with_live_peer() {
    // Bounded actual-ledger schedules: three target phases, owned/pending
    // peer, and either order of peer cleanup relative to target cancellation.
    // The test coordinator joins both operations before consuming a returned
    // successor; this is not an implementation of runtime outcome arbitration.
    for phase in 0..3 {
        for peer_pending in [false, true] {
            for peer_first in [false, true] {
                loom::model(move || {
                    let l = make(8, 3);
                    let sentinel = l.open().unwrap();
                    let peer = l.open().unwrap();
                    let peer_ticket = if peer_pending {
                        Some(l.prepare(&peer, "Read").unwrap())
                    } else { None };
                    let target = l.prepare(&l.open().unwrap(), "Close").unwrap();
                    if phase >= 1 { assert!(l.admit(&target)); }
                    if phase == 2 { assert!(l.commit(&target)); }
                    assert!(l.open().is_none());
                    let a = l.clone(); let x = target.clone();
                    let b = l.clone(); let y = target.clone();
                    let reply = thread::spawn(move || a.reply(&x, "Closed"));
                    let cleanup = thread::spawn(move || {
                        let settle_peer = || {
                            if let Some(p) = &peer_ticket {
                                assert_eq!(b.cancel_outcome(p), Cancellation::NotAdmitted);
                                assert_eq!(b.cancel_outcome(p), Cancellation::Rejected);
                            } else {
                                assert!(b.abort(&peer) && !b.abort(&peer));
                            }
                        };
                        if peer_first { settle_peer(); }
                        let outcome = b.cancel_outcome(&y);
                        if !peer_first { settle_peer(); }
                        outcome
                    });
                    let h = reply.join().unwrap();
                    let outcome = cleanup.join().unwrap();
                    if let Some(h) = h {
                        assert_eq!(phase, 2);
                        assert_eq!(outcome, Cancellation::Rejected);
                        assert_eq!(h.state(), "End");
                        assert!(l.abort(&h) && !l.abort(&h));
                    } else {
                        assert_eq!(outcome, [Cancellation::NotAdmitted,
                            Cancellation::OutcomeUnknown, Cancellation::Committed][phase]);
                    }
                    assert_eq!(l.cancel_outcome(&target), Cancellation::Rejected);
                    assert!(l.reply(&target, "Closed").is_none());
                    let x = l.open().unwrap(); let y = l.open().unwrap();
                    assert!(l.open().is_none());
                    assert!(l.abort(&sentinel) && !l.abort(&sentinel));
                    let z = l.open().unwrap();
                    assert!(l.open().is_none());
                    assert!(l.abort(&x) && l.abort(&y) && l.abort(&z));
                });
            }
        }
    }
    println!("PASS modeled reply cleanup peer scenarios=12 HOST_ONLY");
}

#[test]
fn typed_prepare_last_ordinal_and_retirement_races() {
    for exhausted in [false, true] {
        loom::model(move || {
            let l = make(2, 1);
            let mut h = l.open().unwrap();
            for _ in 0..if exhausted { 2 } else { 1 } {
                let Preparation::Prepared(p) = l.prepare_outcome(&h, "Read") else { panic!("prepare"); };
                assert!(l.admit(&p) && l.commit(&p));
                h = l.reply(&p, "Ack").unwrap();
            }
            let a = l.clone(); let x = h.clone();
            let b = l.clone(); let y = h.clone();
            let a = thread::spawn(move || a.prepare_outcome(&x, "Read"));
            let b = thread::spawn(move || b.prepare_outcome(&y, "Read"));
            let a = a.join().unwrap(); let b = b.join().unwrap();
            let winner = match (a, b) {
                (Preparation::InvalidAuthority, winner) | (winner, Preparation::InvalidAuthority) => winner,
                _ => panic!("expected exactly one authority winner"),
            };
            match (exhausted, winner) {
                (false, Preparation::Prepared(p)) => assert_eq!(l.cancel_outcome(&p), Cancellation::NotAdmitted),
                (true, Preparation::RetiredOrdinal) => {}
                _ => panic!("wrong winning disposition"),
            }
            assert!(!l.abort(&h));
            assert!(l.abort(&l.open().unwrap()));
        });
    }
    println!("PASS modeled typed prepare scenarios=2 HOST_ONLY");
}

#[test]
fn arbitrated_stage_vs_settlement_and_claim_vs_settlement() {
    for ready in [false, true] {
        loom::model(move || {
            let l = make(8, 2);
            let peer = l.open().unwrap();
            let Preparation::Prepared(p) = l.prepare_arbitrated(&l.open().unwrap(), "Close") else { panic!("prepare"); };
            assert!(l.admit(&p) && l.commit(&p));
            if ready { assert_eq!(l.stage_reply(&p, "Closed"), StageReply::Staged); }
            let a = l.clone(); let x = p.clone();
            let b = l.clone(); let y = p.clone();
            let c = thread::spawn(move || b.settle_await(&y));
            if ready {
                let r = thread::spawn(move || a.claim_reply(&x));
                match (r.join().unwrap(), c.join().unwrap()) {
                    (ClaimReply::Claimed(h), AwaitSettlement::InvalidAuthority) => {
                        assert_eq!(h.state(), "End"); assert!(l.complete(&h) && !l.complete(&h));
                    }
                    (ClaimReply::InvalidAuthority, AwaitSettlement::DiscardedReply) => {}
                    _ => panic!("claim/settlement disposition"),
                }
            } else {
                let r = thread::spawn(move || a.stage_reply(&x, "Closed"));
                match (r.join().unwrap(), c.join().unwrap()) {
                    (StageReply::Staged, AwaitSettlement::DiscardedReply) |
                    (StageReply::InvalidAuthority, AwaitSettlement::Committed) => {}
                    _ => panic!("stage/settlement disposition"),
                }
            }
            assert_eq!(l.settle_await(&p), AwaitSettlement::InvalidAuthority);
            assert!(matches!(l.claim_reply(&p), ClaimReply::InvalidAuthority));
            assert_eq!(l.stage_reply(&p, "Closed"), StageReply::InvalidAuthority);
            let h = l.open().unwrap(); assert!(l.open().is_none());
            assert!(l.abort(&peer) && l.abort(&h));
        });
    }
    println!("PASS modeled await arbiter scenarios=2 HOST_ONLY");
}
