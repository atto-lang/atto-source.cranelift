//! HOST_ONLY: actual owner completion pump, independent of guest lowering.
#[path = "../src/owner_completion_pump.rs"]
mod owner_completion_pump;
use owner_completion_pump::{OwnerCompletionPump, Outcome};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

#[test]
fn immediate_and_sealed_wait_predicates() {
    let p = OwnerCompletionPump::new(2).unwrap();
    assert_eq!(p.run_one(Duration::ZERO, |_| panic!("empty")).unwrap(), Outcome::Timeout);
    let a = p.reserve().unwrap().unwrap();
    assert_eq!(p.run_one(Duration::ZERO, |_| panic!("reserved")).unwrap(), Outcome::Timeout);
    assert!(p.complete(&a, 42).unwrap());
    assert_eq!(p.run_one(Duration::MAX, |v| {
        assert_eq!(v, 42);
        assert!(!p.can_dispatch_here().unwrap());
        assert_eq!(p.run_one(Duration::MAX, |_| panic!("nested")).unwrap(), Outcome::Busy);
    }).unwrap(), Outcome::Ran);
    assert!(p.can_dispatch_here().unwrap());
    p.seal().unwrap();
    assert!(p.sealed_and_drained().unwrap());
    assert_eq!(p.run_one(Duration::MAX, |_| panic!("drained")).unwrap(), Outcome::Drained);
}

#[test]
fn completion_and_final_cancel_around_wait() {
    let mut cases = 0;
    for mode in 0..4 {
        for round in 0..128u64 {
            let p = Arc::new(OwnerCompletionPump::new(1).unwrap());
            let t = p.reserve().unwrap().unwrap();
            let gate = Arc::new(Barrier::new(2));
            let producer = p.clone();
            let g = gate.clone();
            // Two cases publish after the main thread has sealed the pump;
            // two publish before it seals. Barrier races the predicate check.
            if mode < 2 {p.seal().unwrap();}
            let worker = thread::spawn(move || {
                g.wait();
                if mode % 2 == 0 {
                    assert!(producer.complete(&t, round).unwrap());
                    assert!(!producer.complete(&t, 999).unwrap());
                } else {
                    assert!(producer.cancel(&t).unwrap());
                    assert!(!producer.cancel(&t).unwrap());
                }
                if mode >= 2 {producer.seal().unwrap();}
            });
            gate.wait();
            let mut calls = 0;
            let outcome = p.run_one(Duration::from_secs(3), |v| {
                calls += 1; assert_eq!(v, round);
                assert!(!p.sealed_and_drained().unwrap());
            }).unwrap();
            worker.join().unwrap();
            if mode % 2 == 0 {
                assert_eq!((outcome,calls),(Outcome::Ran,1));
            } else {
                assert_eq!((outcome,calls),(Outcome::Drained,0));
            }
            assert!(p.sealed_and_drained().unwrap());
            assert_eq!(p.run_one(Duration::ZERO, |_| panic!("extra")).unwrap(), Outcome::Drained);
            assert!(p.reserve().unwrap().is_none());
            cases += 1;
        }
    }
    println!("OWNER_WAIT_PREDICATE_PASS|cases={cases}|guest=no");
}
