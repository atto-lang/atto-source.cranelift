//! Model-check actual session ledger operations with the Loom mutex.
//! Immutable authority tokens retain std::sync::Arc; their reference counts are
//! not part of the modeled synchronization. No scheduler/guest proof.
#[path = "../../../src/protocol_session_ledger_v1.rs"]
mod ledger;
use ledger::{Cancellation, Ledger, Rule};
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
