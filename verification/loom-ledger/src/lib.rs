// Verify the actual shared production ledger; do not substitute a model.
#[cfg(test)]
#[path="../../../src/physical_reservation_ledger_v1.rs"]
mod physical_reservation_ledger_v1;
#[cfg(test)]
mod tests {
    use super::physical_reservation_ledger_v1::{LedgerError,ReservationLedger};
    use loom::sync::{Arc,mpsc};
    use loom::thread;

    #[test]
    fn simultaneous_holds_never_exceed_cap() {
        loom::model(|| {
            let ledger=Arc::new(ReservationLedger::<2>::new(7));
            let (report,results)=mpsc::channel();
            let (release_a,wait_a)=mpsc::channel();
            let (release_b,wait_b)=mpsc::channel();
            let spawn=|wait:mpsc::Receiver<()>,report:mpsc::Sender<bool>|{
                let l=ledger.clone();
                thread::spawn(move || {
                    let reservation=l.reserve(4);
                    report.send(reservation.is_ok()).unwrap();
                    wait.recv().unwrap();
                    match reservation {
                        Ok(r)=>l.acknowledge_reclaim(r).unwrap(),
                        Err(e)=>assert_eq!(e,LedgerError::Exhausted),
                    }
                })
            };
            let a=spawn(wait_a,report.clone());
            let b=spawn(wait_b,report);
            let first=results.recv().unwrap();
            let second=results.recv().unwrap();
            assert_ne!(first,second);
            assert_eq!(ledger.used(),Ok(4));
            release_a.send(()).unwrap();
            release_b.send(()).unwrap();
            a.join().unwrap();b.join().unwrap();
            assert_eq!(ledger.used(),Ok(0));
        });
    }

    #[test]
    fn reclaim_racing_with_reservation_is_linearizable() {
        loom::model(|| {
            let ledger=Arc::new(ReservationLedger::<1>::new(u64::MAX));
            let (ready,wait)=mpsc::channel();
            let a=ledger.clone();
            let owner=thread::spawn(move || {
                let r=a.reserve(u64::MAX).unwrap();
                ready.send(()).unwrap();
                a.acknowledge_reclaim(r).unwrap();
            });
            let b=ledger.clone();
            let contender=thread::spawn(move || {
                wait.recv().unwrap();
                match b.reserve(1) {
                    Ok(r)=>b.acknowledge_reclaim(r).unwrap(),
                    Err(e)=>assert_eq!(e,LedgerError::Exhausted),
                }
            });
            owner.join().unwrap();contender.join().unwrap();
            assert_eq!(ledger.used(),Ok(0));
            let final_r=ledger.reserve(u64::MAX).unwrap();
            ledger.acknowledge_reclaim(final_r).unwrap();
            assert_eq!(ledger.used(),Ok(0));
        });
    }

    #[test]
    fn foreign_receipt_never_refunds_either_ledger() {
        loom::model(|| {
            let a=ReservationLedger::<1>::new(9);
            let b=ReservationLedger::<1>::new(9);
            let receipt=a.reserve(7).unwrap();
            let (error,receipt)=b.acknowledge_reclaim(receipt).unwrap_err();
            assert_eq!(error,LedgerError::InvalidReceipt);
            assert_eq!(a.used(),Ok(7));assert_eq!(b.used(),Ok(0));
            a.acknowledge_reclaim(receipt).unwrap();
            assert_eq!(a.used(),Ok(0));
        });
    }
    #[test]
    fn cancellation_drop_does_not_implicitly_refund() {
        loom::model(|| {
            let ledger=Arc::new(ReservationLedger::<2>::new(8));
            let (held,wait)=mpsc::channel();
            let owner_ledger=ledger.clone();
            let owner=thread::spawn(move || {
                let reservation=owner_ledger.reserve(4).unwrap();
                held.send(()).unwrap();
                thread::yield_now();
                drop(reservation);
            });
            let waiter_ledger=ledger.clone();
            let waiter=thread::spawn(move || {
                wait.recv().unwrap();
                // Drop is not a physical reclaim acknowledgement. Capacity remains charged.
                assert_eq!(waiter_ledger.used(),Ok(4));
                assert_eq!(waiter_ledger.reserve(5).unwrap_err(),LedgerError::Exhausted);
            });
            owner.join().unwrap();
            waiter.join().unwrap();
            assert_eq!(ledger.used(),Ok(4));
        });
    }
}

// Execute actual multi-pool ledger Loom tests with the same locked dependency.
#[cfg(test)]
#[path="../../../src/multi_pool_reservation_ledger_v1.rs"]
mod multi_pool_reservation_ledger_v1;
