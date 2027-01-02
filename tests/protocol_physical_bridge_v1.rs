//! Direct actual-module host tests, not a substitute protocol/receipt model.
#[path = "../src/physical_receipt_registry_v1.rs"]
mod physical_receipt_registry_v1;
#[path = "../src/protocol_physical_bridge_v1.rs"]
mod protocol_physical_bridge_v1;
#[path = "../src/protocol_session_ledger_v1.rs"]
#[allow(dead_code)] // each test binary exercises a subset of the shared module
mod protocol_session_ledger_v1;
use protocol_physical_bridge_v1::{
    Begin, Bridge, CancelIntent, Drain, Refusal, Request, WorkerReceipt,
};
use protocol_session_ledger_v1::{AwaitSettlement, ClaimReply, Rule, StageReply};
use std::sync::Barrier;
fn make(cap: usize, limit: u64) -> Bridge {
    Bridge::new(
        "Start",
        "End",
        2,
        limit,
        vec![
            Rule {
                from: "Start".into(),
                request: "Read".into(),
                to: "Start".into(),
                reply: "Ack".into(),
            },
            Rule {
                from: "Start".into(),
                request: "Close".into(),
                to: "End".into(),
                reply: "Closed".into(),
            },
        ],
        cap,
    )
    .unwrap()
}
fn begin(
    b: &Bridge,
    h: &std::sync::Arc<protocol_session_ledger_v1::Handle>,
    name: &str,
) -> (Request, WorkerReceipt) {
    let Begin::Started { request, receipt } = b.prepare(h, name).unwrap() else {
        panic!("start");
    };
    (request, receipt)
}
#[test]
fn logical_settlement_never_refunds_physical_obligation() {
    for phase in 0..4 {
        let b = make(1, 8);
        let (r, receipt) = begin(&b, &b.open().unwrap(), "Close");
        if phase >= 1 {
            assert!(b.admit(&r));
        }
        if phase >= 2 {
            assert!(b.commit(&r));
        }
        if phase == 3 {
            assert_eq!(b.stage_reply(&r, "Closed"), StageReply::Staged);
        }
        let s = b.settle_await(&r);
        assert_eq!(
            s.logical,
            [
                AwaitSettlement::NotAdmitted,
                AwaitSettlement::OutcomeUnknown,
                AwaitSettlement::Committed,
                AwaitSettlement::DiscardedReply
            ][phase]
        );
        assert_eq!(s.physical_intent, CancelIntent::Marked);
        let h = b.open().unwrap();
        assert!(matches!(
            b.prepare(&h, "Close").unwrap(),
            Begin::PhysicalDenied
        ));
        assert!(b.abort(&h));
        assert_eq!(b.physical_snapshot().unwrap().cancelled, 1);
        b.seal().unwrap();
        assert!(b.open().is_none() && !b.try_retire_physical().unwrap());
        assert!(b.acknowledge_join(&receipt).unwrap());
        assert!(!b.acknowledge_join(&receipt).unwrap());
        assert!(b.try_retire_physical().unwrap());
        assert_eq!(
            b.settle_await(&r).physical_intent,
            CancelIntent::NotAttempted
        );
    }
}
#[test]
fn claim_and_physical_join_are_independent_and_foreign_receipts_denied() {
    let b = make(1, 8);
    let peer = make(1, 8);
    let (r, receipt) = begin(&b, &b.open().unwrap(), "Close");
    let (q, other) = begin(&peer, &peer.open().unwrap(), "Close");
    assert!(!b.acknowledge_join(&other).unwrap());
    assert_eq!(
        b.settle_await(&q).logical,
        AwaitSettlement::InvalidAuthority
    );
    assert_eq!(peer.physical_snapshot().unwrap().live, 1);
    assert!(b.admit(&r) && b.commit(&r));
    assert_eq!(b.stage_reply(&r, "Closed"), StageReply::Staged);
    let ClaimReply::Claimed(h) = b.claim_reply(&r) else {
        panic!("claim");
    };
    assert!(b.complete(&h));
    assert_eq!(b.physical_snapshot().unwrap().live, 1);
    assert!(b.acknowledge_join(&receipt).unwrap());
    let (next, next_receipt) = begin(&b, &b.open().unwrap(), "Read");
    assert!(!b.acknowledge_join(&receipt).unwrap());
    assert_eq!(b.physical_snapshot().unwrap().live, 1);
    assert_eq!(b.settle_await(&next).physical_intent, CancelIntent::Marked);
    assert!(b.acknowledge_join(&next_receipt).unwrap());
    assert_eq!(peer.settle_await(&q).physical_intent, CancelIntent::Marked);
    assert!(peer.acknowledge_join(&other).unwrap());
}
#[test]
fn nonstart_refusal_and_retirement_do_not_leak_physical_slots() {
    let b = make(1, 1);
    let h = b.open().unwrap();
    assert!(matches!(
        b.prepare(&h, "Wrong").unwrap(),
        Begin::Rejected {
            reason: Refusal::InvalidTransition,
            nonstart_acknowledged: true
        }
    ));
    assert_eq!(b.physical_snapshot().unwrap().available, 1);
    let (r, receipt) = begin(&b, &h, "Read");
    assert!(b.admit(&r) && b.commit(&r));
    assert_eq!(b.stage_reply(&r, "Ack"), StageReply::Staged);
    let ClaimReply::Claimed(h) = b.claim_reply(&r) else {
        panic!("claim");
    };
    assert!(b.acknowledge_join(&receipt).unwrap());
    assert!(matches!(
        b.prepare(&h, "Read").unwrap(),
        Begin::Rejected {
            reason: Refusal::RetiredOrdinal,
            nonstart_acknowledged: true
        }
    ));
    assert!(!b.abort(&h));
    assert!(matches!(
        b.prepare(&h, "Read").unwrap(),
        Begin::Rejected {
            reason: Refusal::InvalidAuthority,
            nonstart_acknowledged: true
        }
    ));
    assert_eq!(b.physical_snapshot().unwrap().available, 1);
}
#[test]
fn worker_join_and_cancel_races_preserve_new_generation() {
    for _ in 0..128 {
        let b = make(1, 8);
        let (r, receipt) = begin(&b, &b.open().unwrap(), "Read");
        assert!(b.admit(&r) && b.commit(&r));
        let gate = Barrier::new(2);
        std::thread::scope(|s| {
            let worker = s.spawn(|| {
                gate.wait();
                let mut data = vec![0u8; 8];
                data[0] = 42;
                data
            });
            gate.wait();
            // Actual worker join precedes physical acknowledgment; cancel
            // races the trusted observer, never the physical release itself.
            let (settled, joined) = std::thread::scope(|t| {
                let x = t.spawn(|| b.settle_await(&r));
                let bridge = &b;
                let y = t.spawn(move || {
                    let data = worker.join().unwrap();
                    assert_eq!(data[0], 42);
                    drop(data);
                    bridge.acknowledge_join(&receipt).unwrap()
                });
                (x.join().unwrap(), y.join().unwrap())
            });
            assert!(joined);
            assert_eq!(settled.logical, AwaitSettlement::Committed);
            assert!(matches!(
                settled.physical_intent,
                CancelIntent::Marked | CancelIntent::NotMarked
            ));
        });
        assert_eq!(b.physical_snapshot().unwrap().available, 1);
        let (q, next) = begin(&b, &b.open().unwrap(), "Read");
        assert_eq!(
            b.settle_await(&r).physical_intent,
            CancelIntent::NotAttempted
        );
        assert_eq!(b.physical_snapshot().unwrap().live, 1);
        assert_eq!(b.settle_await(&q).physical_intent, CancelIntent::Marked);
        assert!(b.acknowledge_join(&next).unwrap());
    }
    println!("PASS protocol physical join/cancel races=128 HOST_ONLY");
}
#[test]
fn quarantine_and_abandonment_block_physical_retirement() {
    for quarantine in [false, true] {
        let b = make(1, 8);
        let (r, receipt) = begin(&b, &b.open().unwrap(), "Read");
        assert_eq!(b.settle_await(&r).physical_intent, CancelIntent::Marked);
        if quarantine {
            assert!(b.quarantine(&receipt).unwrap());
            assert!(!b.acknowledge_join(&receipt).unwrap());
        }
        drop(receipt);
        b.seal().unwrap();
        assert!(!b.try_retire_physical().unwrap());
        let s = b.physical_snapshot().unwrap();
        assert_eq!(s.available, 0);
        assert_eq!(s.quarantine, usize::from(quarantine));
        assert_eq!(s.cancelled, usize::from(!quarantine));
    }
}
#[test]
fn seal_and_prepare_are_serialized() {
    for _ in 0..128 {
        let b = make(1, 8);
        let h = b.open().unwrap();
        let gate = Barrier::new(2);
        let start = std::thread::scope(|s| {
            let a = s.spawn(|| {
                gate.wait();
                b.prepare(&h, "Read").unwrap()
            });
            gate.wait();
            b.seal().unwrap();
            a.join().unwrap()
        });
        match start {
            Begin::Started { request, receipt } => {
                assert!(!b.try_retire_physical().unwrap());
                assert_eq!(
                    b.settle_await(&request).logical,
                    AwaitSettlement::NotAdmitted
                );
                assert!(b.acknowledge_join(&receipt).unwrap());
            }
            Begin::PhysicalDenied => assert!(b.abort(&h)),
            _ => panic!("unexpected refusal"),
        }
        assert!(b.try_retire_physical().unwrap());
        assert!(b.open().is_none());
    }
    println!("PASS protocol physical admission/seal races=128 HOST_ONLY");
}

#[test]
fn combined_drain_requires_seal_and_both_domains() {
    let b = make(1, 8);
    assert_eq!(b.try_drain().unwrap(), Drain::Open);
    let h = b.open().unwrap();
    let (r, receipt) = begin(&b, &h, "Close");
    assert!(b.admit(&r) && b.commit(&r));
    assert_eq!(b.stage_reply(&r, "Closed"), StageReply::Staged);
    b.seal().unwrap();
    assert_eq!(b.try_drain().unwrap(), Drain::LogicalOutstanding(1));
    // Physical worker joined before the reply is consumed.
    assert!(b.acknowledge_join(&receipt).unwrap());
    assert!(b.try_retire_physical().unwrap());
    assert_eq!(b.try_drain().unwrap(), Drain::LogicalOutstanding(1));
    let ClaimReply::Claimed(h) = b.claim_reply(&r) else {
        panic!("claim");
    };
    assert_eq!(b.try_drain().unwrap(), Drain::LogicalOutstanding(1));
    assert!(matches!(
        b.prepare(&h, "Close").unwrap(),
        Begin::PhysicalDenied
    ));
    assert!(b.complete(&h));
    assert_eq!(b.try_drain().unwrap(), Drain::Drained);
    assert_eq!(b.try_drain().unwrap(), Drain::Drained);
    assert!(b.open().is_none());
    assert!(!b.abort(&h));
    assert_eq!(
        b.settle_await(&r).logical,
        AwaitSettlement::InvalidAuthority
    );
}
#[test]
fn combined_drain_blocks_unjoined_cancelled_and_quarantined_work() {
    for quarantine in [false, true] {
        let b = make(1, 8);
        let (r, receipt) = begin(&b, &b.open().unwrap(), "Read");
        let peer = b.open().unwrap();
        b.seal().unwrap();
        assert_eq!(b.try_drain().unwrap(), Drain::LogicalOutstanding(2));
        assert_eq!(b.settle_await(&r).logical, AwaitSettlement::NotAdmitted);
        assert_eq!(b.try_drain().unwrap(), Drain::LogicalOutstanding(1));
        assert!(b.abort(&peer));
        assert_eq!(b.try_drain().unwrap(), Drain::PhysicalOutstanding);
        if quarantine {
            assert!(b.quarantine(&receipt).unwrap());
            assert!(!b.acknowledge_join(&receipt).unwrap());
            assert_eq!(b.try_drain().unwrap(), Drain::PhysicalOutstanding);
        } else {
            assert!(b.acknowledge_join(&receipt).unwrap());
            assert_eq!(b.try_drain().unwrap(), Drain::Drained);
        }
    }
}
#[test]
fn drain_races_claim_and_join_without_premature_success() {
    for _ in 0..128 {
        let b = make(1, 8);
        let (r, receipt) = begin(&b, &b.open().unwrap(), "Close");
        assert!(b.admit(&r) && b.commit(&r));
        assert_eq!(b.stage_reply(&r, "Closed"), StageReply::Staged);
        b.seal().unwrap();
        let gate = Barrier::new(2);
        let claimed = std::thread::scope(|s| {
            let worker = s.spawn(|| {
                gate.wait();
                b.claim_reply(&r)
            });
            gate.wait();
            assert!(b.acknowledge_join(&receipt).unwrap());
            assert_eq!(b.try_drain().unwrap(), Drain::LogicalOutstanding(1));
            worker.join().unwrap()
        });
        let ClaimReply::Claimed(h) = claimed else {
            panic!("claim");
        };
        assert_eq!(b.try_drain().unwrap(), Drain::LogicalOutstanding(1));
        assert!(b.complete(&h));
        assert_eq!(b.try_drain().unwrap(), Drain::Drained);
    }
    println!("PASS combined drain claim/join races=128 HOST_ONLY");
}
#[test]
fn drain_races_seal_and_admission_then_settlement() {
    for _ in 0..128 {
        let b = make(1, 8);
        let h = b.open().unwrap();
        let gate = Barrier::new(2);
        let start = std::thread::scope(|s| {
            let a = s.spawn(|| {
                gate.wait();
                b.prepare(&h, "Read").unwrap()
            });
            gate.wait();
            b.seal().unwrap();
            assert_eq!(b.try_drain().unwrap(), Drain::LogicalOutstanding(1));
            a.join().unwrap()
        });
        match start {
            Begin::Started { request, receipt } => {
                let gate = Barrier::new(2);
                let observed = std::thread::scope(|s| {
                    let a = s.spawn(|| {
                        gate.wait();
                        b.settle_await(&request)
                    });
                    gate.wait();
                    let d = b.try_drain().unwrap();
                    assert!(matches!(
                        d,
                        Drain::LogicalOutstanding(1) | Drain::PhysicalOutstanding
                    ));
                    assert_eq!(a.join().unwrap().logical, AwaitSettlement::NotAdmitted);
                    d
                });
                assert_ne!(observed, Drain::Drained);
                assert_eq!(b.try_drain().unwrap(), Drain::PhysicalOutstanding);
                assert!(b.acknowledge_join(&receipt).unwrap());
            }
            Begin::PhysicalDenied => assert!(b.abort(&h)),
            _ => panic!("unexpected refusal"),
        }
        assert_eq!(b.try_drain().unwrap(), Drain::Drained);
        assert!(b.open().is_none());
    }
    println!("PASS combined drain admission/settlement races=128 HOST_ONLY");
}

#[test]
fn owned_worker_blocks_drain_until_real_join() {
    use protocol_physical_bridge_v1::{WorkerBegin, WorkerExit};
    use std::sync::{Arc, mpsc};
    use std::time::Duration;
    for panic_worker in [false, true] {
        let b = Arc::new(make(1, 8));
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let WorkerBegin::Started { request, worker } = b
            .spawn_worker(&b.open().unwrap(), "Read", move |_| {
                let data = [42u8; 8];
                entered_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                assert_eq!(data[0], 42);
                if panic_worker {
                    panic!("worker fault");
                }
            })
            .unwrap()
        else {
            panic!("worker start");
        };
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(b.admit(&request) && b.commit(&request));
        assert_eq!(b.settle_await(&request).logical, AwaitSettlement::Committed);
        b.seal().unwrap();
        assert_eq!(b.try_drain().unwrap(), Drain::PhysicalOutstanding);
        release_tx.send(()).unwrap();
        let joined = worker.join().unwrap();
        assert!(joined.acknowledged);
        assert_eq!(
            joined.exit,
            if panic_worker {
                WorkerExit::Panicked
            } else {
                WorkerExit::Returned
            }
        );
        assert_eq!(b.try_drain().unwrap(), Drain::Drained);
    }
    println!("PASS owned worker joins=2 HOST_ONLY");
}
#[test]
fn dropping_owned_worker_quarantines_and_thread_pins_bridge() {
    use protocol_physical_bridge_v1::WorkerBegin;
    use std::sync::{Arc, mpsc};
    use std::time::Duration;
    let b = Arc::new(make(1, 8));
    let weak = Arc::downgrade(&b);
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let WorkerBegin::Started { request, worker } = b
        .spawn_worker(&b.open().unwrap(), "Read", move |_| {
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            done_tx.send(()).unwrap();
        })
        .unwrap()
    else {
        panic!("worker start");
    };
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(
        b.settle_await(&request).logical,
        AwaitSettlement::NotAdmitted
    );
    drop(worker);
    b.seal().unwrap();
    assert_eq!(b.try_drain().unwrap(), Drain::PhysicalOutstanding);
    assert_eq!(b.physical_snapshot().unwrap().quarantine, 1);
    drop(b);
    let retained = weak.upgrade().expect("running thread pins bridge");
    release_tx.send(()).unwrap();
    done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(retained.try_drain().unwrap(), Drain::PhysicalOutstanding);
}
#[test]
fn denied_worker_never_calls_task() {
    use protocol_physical_bridge_v1::WorkerBegin;
    use std::sync::Arc;
    let b = Arc::new(make(1, 8));
    let h = b.open().unwrap();
    assert!(matches!(
        b.spawn_worker(&h, "Wrong", |_| panic!("not started"))
            .unwrap(),
        WorkerBegin::Rejected {
            reason: Refusal::InvalidTransition,
            nonstart_acknowledged: true
        }
    ));
    b.seal().unwrap();
    assert!(matches!(
        b.spawn_worker(&h, "Read", |_| panic!("not started"))
            .unwrap(),
        WorkerBegin::PhysicalDenied
    ));
    assert!(b.abort(&h));
    assert_eq!(b.try_drain().unwrap(), Drain::Drained);
}
