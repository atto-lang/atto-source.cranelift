#[path = "../src/physical_reservation_ledger_v1.rs"]
mod physical_reservation_ledger_v1;
use physical_reservation_ledger_v1::{LedgerError, ReservationLedger};
#[test]
fn common_trace_v1() {
    let (mut admits, mut denies, mut refunds, mut empty) = (0, 0, 0, 0);
    for cap in 0..=8u64 {
        for trace in 0..3125 {
            let l = ReservationLedger::<2>::new(cap);
            let foreign = ReservationLedger::<2>::new(cap);
            let mut slots = [None, None];
            let mut model = [0u64; 2];
            let mut q = trace;
            for _ in 0..5 {
                let op = q % 5;
                q /= 5;
                let used = model.iter().sum::<u64>();
                if op < 3 {
                    let n = 1u64 << op;
                    let index = model.iter().position(|x| *x == 0);
                    match (index.filter(|_| n <= cap - used), l.reserve(n)) {
                        (Some(i), Ok(r)) => {
                            let (e, r) = foreign.acknowledge_reclaim(r).unwrap_err();
                            assert_eq!(e, LedgerError::InvalidReceipt);
                            assert_eq!(foreign.used(), Ok(0));
                            slots[i] = Some(r);
                            model[i] = n;
                            admits += 1;
                        }
                        (None, Err(LedgerError::Exhausted)) => denies += 1,
                        _ => panic!("oracle mismatch"),
                    }
                } else {
                    let i = op - 3;
                    if let Some(r) = slots[i].take() {
                        l.acknowledge_reclaim(r).unwrap();
                        model[i] = 0;
                        refunds += 1;
                    } else {
                        assert_eq!(model[i], 0);
                        empty += 1;
                    }
                }
                assert_eq!(l.used(), Ok(model.iter().sum()));
            }
            for r in slots.into_iter().flatten() {
                l.acknowledge_reclaim(r).unwrap();
            }
            assert_eq!(l.used(), Ok(0));
        }
    }
    assert_eq!(
        (admits, denies, refunds, empty),
        (43613, 40762, 16651, 39599)
    );
    println!(
        "COMMON_LEDGER_PASS traces=28125 steps=140625 admits=43613 denies=40762 refunds=16651 empty=39599"
    );
}
