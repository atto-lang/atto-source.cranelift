// Tests the actual ledger with Loom synchronization, not a substituted state machine.
#[path = "../../../src/physical_reservation_ledger_v1.rs"]
mod ledger;
use ledger::{LedgerError,ReservationLedger};
use loom::sync::{Arc,mpsc};
use loom::thread;

#[test]
fn backing_only_contention_preserves_paired_snapshot() {
    loom::model(|| {
        let l=Arc::new(ReservationLedger::<2>::new_dual(10,7));
        let (report,results)=mpsc::channel();
        let (release_a,wait_a)=mpsc::channel();
        let (release_b,wait_b)=mpsc::channel();
        let spawn=|wait:mpsc::Receiver<()>,report:mpsc::Sender<bool>| {
            let l=l.clone();
            thread::spawn(move || {
                let result=l.reserve_dual(1,4);
                report.send(result.is_ok()).unwrap();
                wait.recv().unwrap();
                match result {
                    Ok(r)=>l.acknowledge_reclaim(r).unwrap(),
                    Err(e)=>assert_eq!(e,LedgerError::Exhausted),
                }
            })
        };
        let a=spawn(wait_a,report.clone());
        let b=spawn(wait_b,report);
        assert_ne!(results.recv().unwrap(),results.recv().unwrap());
        assert_eq!(l.usage(),Ok((1,4)));
        assert_eq!(l.reserve_dual(1,4).unwrap_err(),LedgerError::Exhausted);
        assert_eq!(l.usage(),Ok((1,4)));
        release_a.send(()).unwrap();release_b.send(()).unwrap();
        a.join().unwrap();b.join().unwrap();
        assert_eq!(l.usage(),Ok((0,0)));
    });
}

#[test]
fn paired_snapshot_is_never_torn() {
    loom::model(|| {
        let l=Arc::new(ReservationLedger::<2>::new_dual(4,9));
        let a=l.clone();
        let writer=thread::spawn(move || {
            let r=a.reserve_dual(2,5).unwrap();
            thread::yield_now();
            a.acknowledge_reclaim(r).unwrap();
        });
        let b=l.clone();
        let reader=thread::spawn(move || {
            for _ in 0..2 {
                let usage=b.usage().unwrap();
                assert!(usage==(0,0)||usage==(2,5));
                thread::yield_now();
            }
        });
        writer.join().unwrap();reader.join().unwrap();
        assert_eq!(l.usage(),Ok((0,0)));
    });
}

#[test]
fn dual_refund_races_with_backing_only_admission() {
    loom::model(|| {
        let l=Arc::new(ReservationLedger::<2>::new_dual(10,7));
        let (ready,wait)=mpsc::channel();
        let a=l.clone();
        let owner=thread::spawn(move || {
            let r=a.reserve_dual(1,7).unwrap();
            ready.send(()).unwrap();
            a.acknowledge_reclaim(r).unwrap();
        });
        let b=l.clone();
        let contender=thread::spawn(move || {
            wait.recv().unwrap();
            match b.reserve_dual(1,4) {
                Ok(r)=>{assert_eq!(b.usage(),Ok((1,4)));b.acknowledge_reclaim(r).unwrap();},
                Err(e)=>assert_eq!(e,LedgerError::Exhausted),
            }
        });
        owner.join().unwrap();contender.join().unwrap();
        assert_eq!(l.usage(),Ok((0,0)));
    });
}

#[test]
fn dropped_dual_receipt_does_not_refund_and_foreign_rejection_preserves_it() {
    loom::model(|| {
        let l=Arc::new(ReservationLedger::<2>::new_dual(8,7));
        let peer=Arc::new(ReservationLedger::<2>::new_dual(8,7));
        let (ready,wait)=mpsc::channel();
        let a=l.clone();let p=peer.clone();
        let owner=thread::spawn(move || {
            let r=a.reserve_dual(1,7).unwrap();
            let (e,r)=p.acknowledge_reclaim(r).unwrap_err();
            assert_eq!(e,LedgerError::InvalidReceipt);
            assert_eq!(p.usage(),Ok((0,0)));
            drop(r);ready.send(()).unwrap();
        });
        let b=l.clone();
        let observer=thread::spawn(move || {
            wait.recv().unwrap();
            assert_eq!(b.usage(),Ok((1,7)));
            assert_eq!(b.reserve_dual(1,1).unwrap_err(),LedgerError::Exhausted);
        });
        owner.join().unwrap();observer.join().unwrap();
        assert_eq!(l.usage(),Ok((1,7)));
    });
}
