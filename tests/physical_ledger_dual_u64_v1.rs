#[path = "../src/physical_reservation_ledger_v1.rs"]
mod ledger;
use ledger::{LedgerError, ReservationLedger};
#[test]
fn dual_full_width_oracle() {
    let h = 1u64 << 63;
    let m = u64::MAX;
    let v = [0, 1, 2, h - 1, h, h + 1, m - 1, m];
    let pairs = [
        (1, 1),
        (1, 2),
        (2, h - 1),
        (h - 1, h),
        (h, h),
        (h, h + 1),
        (1, m),
        (m, m),
        (h - 1, m - 1),
    ];
    let (mut cases, mut admits, mut denies, mut physical, mut charged) = (0, 0, 0, 0, 0);
    for cap in v {
        for backing in v {
            for a in pairs {
                for b in pairs {
                    for order in 0..2 {
                        let l = ReservationLedger::<2>::new_dual(cap, backing);
                        let peer = ReservationLedger::<2>::new_dual(cap, backing);
                        let (mut u, mut p) = (0u128, 0u128);
                        let mut receipts = [None, None];
                        for (i, (x, y)) in [a, b].into_iter().enumerate() {
                            let c = u + u128::from(x) <= u128::from(cap);
                            let r = p + u128::from(y) <= u128::from(backing);
                            match l.reserve_dual(x, y) {
                                Ok(t) => {
                                    assert!(c && r);
                                    let (err, t) = peer.acknowledge_reclaim(t).unwrap_err();
                                    assert_eq!(err, LedgerError::InvalidReceipt);
                                    receipts[i] = Some((t, x, y));
                                    u += u128::from(x);
                                    p += u128::from(y);
                                    admits += 1;
                                }
                                Err(e) => {
                                    assert!(!(c && r));
                                    assert_eq!(e, LedgerError::Exhausted);
                                    denies += 1;
                                    physical += usize::from(c && !r);
                                    charged += usize::from(!c && r);
                                }
                            }
                            assert_eq!(l.usage(), Ok((u as u64, p as u64)));
                            assert_eq!(peer.usage(), Ok((0, 0)));
                            assert_eq!(l.reserve_dual(0, 1).unwrap_err(), LedgerError::InvalidSize);
                            assert_eq!(l.reserve_dual(2, 1).unwrap_err(), LedgerError::InvalidSize);
                            assert_eq!(l.usage(), Ok((u as u64, p as u64)));
                        }
                        for i in [order, 1 - order] {
                            if let Some((t, x, y)) = receipts[i].take() {
                                l.acknowledge_reclaim(t).unwrap();
                                u -= u128::from(x);
                                p -= u128::from(y);
                                assert_eq!(l.usage(), Ok((u as u64, p as u64)));
                            }
                        }
                        assert_eq!(l.usage(), Ok((0, 0)));
                        cases += 1;
                    }
                }
            }
        }
    }
    assert_eq!(
        (cases, admits, denies, physical, charged),
        (10368, 5442, 15294, 6910, 2710)
    );
    println!(
        "DUAL_U64_PASS cases=10368 admits=5442 denies=15294 physical_only=6910 charge_only=2710"
    );
}
#[test]
fn backing_only_contention() {
    use std::sync::Barrier;
    for _ in 0..64 {
        let l = ReservationLedger::<2>::new_dual(10, 7);
        let gate = Barrier::new(3);
        let hold = Barrier::new(3);
        std::thread::scope(|s| {
            let worker = || {
                gate.wait();
                let t = l.reserve_dual(1, 4);
                hold.wait();
                match t {
                    Ok(t) => {
                        l.acknowledge_reclaim(t).unwrap();
                        true
                    }
                    Err(e) => {
                        assert_eq!(e, LedgerError::Exhausted);
                        false
                    }
                }
            };
            let a = s.spawn(worker);
            let b = s.spawn(worker);
            gate.wait();
            hold.wait();
            assert_ne!(a.join().unwrap(), b.join().unwrap());
        });
        assert_eq!(l.usage(), Ok((0, 0)));
    }
    println!("BACKING_CONTENTION_PASS rounds=64");
}
