//! Model-check actual bridge and both actual ledger mutexes.
//! Immutable std Arc identity/refcounts and OS joins are outside the model.
#[path = "../../../src/protocol_session_ledger_v1.rs"]
mod protocol_session_ledger_v1;
#[path = "../../../src/physical_receipt_registry_v1.rs"]
mod physical_receipt_registry_v1;
#[path = "../../../src/protocol_physical_bridge_v1.rs"]
mod protocol_physical_bridge_v1;
use protocol_physical_bridge_v1::{Begin, Bridge, Drain};
use protocol_session_ledger_v1::{AwaitSettlement, ClaimReply, Rule, StageReply};
use loom::{sync::Arc, thread};
fn make() -> Arc<Bridge> {
    Arc::new(Bridge::new("Start", "End", 2, 8, vec![
        Rule { from: "Start".into(), request: "Close".into(), to: "End".into(), reply: "Closed".into() }
    ], 1).unwrap())
}
#[test]
fn seal_vs_prepare_never_falsely_drains() {
    loom::model(|| {
        let b = make();
        let h = b.open().unwrap();
        let a = b.clone(); let x = h.clone();
        let t = thread::spawn(move || a.prepare(&x, "Close").unwrap());
        b.seal().unwrap();
        assert_eq!(b.try_drain().unwrap(), Drain::LogicalOutstanding(1));
        match t.join().unwrap() {
            Begin::Started { request, receipt } => {
                assert_eq!(b.settle_await(&request).logical, AwaitSettlement::NotAdmitted);
                assert_eq!(b.try_drain().unwrap(), Drain::PhysicalOutstanding);
                assert!(b.acknowledge_join(&receipt).unwrap());
            }
            Begin::PhysicalDenied => assert!(b.abort(&h)),
            _ => panic!("unexpected refusal"),
        }
        assert_eq!(b.try_drain().unwrap(), Drain::Drained);
        assert!(b.open().is_none());
        assert!(matches!(b.prepare(&h, "Close").unwrap(), Begin::PhysicalDenied));
    });
}
#[test]
fn join_and_logical_cleanup_in_both_orders() {
    for ready in [false, true] {
        loom::model(move || {
            let b = make();
            let Begin::Started { request, receipt } = b.prepare(&b.open().unwrap(), "Close").unwrap() else { panic!("prepare"); };
            assert!(b.admit(&request) && b.commit(&request));
            if ready { assert_eq!(b.stage_reply(&request, "Closed"), StageReply::Staged); }
            b.seal().unwrap();
            let a = b.clone(); let c = b.clone();
            let cleanup = thread::spawn(move || a.settle_await(&request).logical);
            let join = thread::spawn(move || c.acknowledge_join(&receipt).unwrap());
            let observed = b.try_drain().unwrap();
            // A drained observation must imply the physical registry is
            // retired already, even before either test thread is joined.
            if observed == Drain::Drained {
                let s = b.physical_snapshot().unwrap();
                assert!(s.retired && s.live == 0 && s.cancelled == 0 && s.quarantine == 0);
            }
            assert_eq!(cleanup.join().unwrap(), if ready { AwaitSettlement::DiscardedReply } else { AwaitSettlement::Committed });
            assert!(join.join().unwrap());
            assert_eq!(b.try_drain().unwrap(), Drain::Drained);
            assert_eq!(b.try_drain().unwrap(), Drain::Drained);
            assert!(b.open().is_none());
        });
    }
}
#[test]
fn claim_keeps_logical_authority_until_explicit_completion() {
    loom::model(|| {
        let b = make();
        let Begin::Started { request, receipt } = b.prepare(&b.open().unwrap(), "Close").unwrap() else { panic!("prepare"); };
        assert!(b.admit(&request) && b.commit(&request));
        assert_eq!(b.stage_reply(&request, "Closed"), StageReply::Staged);
        b.seal().unwrap();
        let a = b.clone();
        let t = thread::spawn(move || a.claim_reply(&request));
        assert!(b.acknowledge_join(&receipt).unwrap());
        assert_eq!(b.try_drain().unwrap(), Drain::LogicalOutstanding(1));
        let ClaimReply::Claimed(h) = t.join().unwrap() else { panic!("claim"); };
        assert_eq!(b.try_drain().unwrap(), Drain::LogicalOutstanding(1));
        assert!(b.complete(&h));
        assert_eq!(b.try_drain().unwrap(), Drain::Drained);
    });
}
#[test]
fn quarantine_prevents_drain_even_after_logical_settlement() {
    loom::model(|| {
        let b = make();
        let Begin::Started { request, receipt } = b.prepare(&b.open().unwrap(), "Close").unwrap() else { panic!("prepare"); };
        b.seal().unwrap();
        let a = b.clone();
        let t = thread::spawn(move || a.settle_await(&request).logical);
        assert!(b.quarantine(&receipt).unwrap());
        assert!(!b.acknowledge_join(&receipt).unwrap());
        assert_ne!(b.try_drain().unwrap(), Drain::Drained);
        assert_eq!(t.join().unwrap(), AwaitSettlement::NotAdmitted);
        assert_eq!(b.try_drain().unwrap(), Drain::PhysicalOutstanding);
    });
    println!("PASS modeled combined drain scenarios=5 HOST_ONLY");
}
