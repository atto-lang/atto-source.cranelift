#[path = "../src/physical_reservation_ledger_v1.rs"]
mod physical_reservation_ledger_v1;
use physical_reservation_ledger_v1::{LedgerError, ReservationLedger};
#[test]
fn full_width_boundaries() {
    let v = [
        0,
        1,
        2,
        (1u64 << 63) - 1,
        1u64 << 63,
        (1u64 << 63) + 1,
        u64::MAX - 1,
        u64::MAX,
    ];
    let (mut cases, mut admit, mut deny) = (0, 0, 0);
    for cap in v {
        for a in &v[1..] {
            for b in &v[1..] {
                for order in 0..2 {
                    let l = ReservationLedger::<2>::new(cap);
                    let mut used = 0u128;
                    let mut receipts = [None, None];
                    for (i, n) in [*a, *b].into_iter().enumerate() {
                        let expected = used + u128::from(n) <= u128::from(cap);
                        match l.reserve(n) {
                            Ok(r) => {
                                assert!(expected);
                                used += u128::from(n);
                                receipts[i] = Some((r, n));
                                admit += 1;
                            }
                            Err(e) => {
                                assert!(!expected);
                                assert_eq!(e, LedgerError::Exhausted);
                                deny += 1;
                            }
                        }
                        assert_eq!(u128::from(l.used().unwrap()), used);
                    }
                    for i in [order, 1 - order] {
                        if let Some((r, n)) = receipts[i].take() {
                            l.acknowledge_reclaim(r).unwrap();
                            used -= u128::from(n);
                            assert_eq!(u128::from(l.used().unwrap()), used);
                        }
                    }
                    assert_eq!(l.used(), Ok(0));
                    cases += 1;
                }
            }
        }
    }
    assert_eq!((cases, admit, deny), (784, 622, 946));
    println!("LEDGER_U64_PASS cases=784 admits=622 denies=946");
}
