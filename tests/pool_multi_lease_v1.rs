// HOST_ONLY regression against the existing registry, not a second implementation.
#[path = "../src/pool_retirement_registry_v1.rs"]
#[allow(dead_code)] // each test binary exercises a subset of the shared module
mod registry;
use registry::{Error, Registry};

#[test]
fn exhaustive_four_lease_orders_and_faults() {
    let mut cases = 0;
    let mut settlements = 0;
    for a in 0usize..4 {
        for b in 0usize..4 {
            for c in 0usize..4 {
                for d in 0usize..4 {
                    let order = [a, b, c, d];
                    if (0..4).any(|i| (0..i).any(|j| order[i] == order[j])) {
                        continue;
                    }
                    for worker_mask in 0u32..16 {
                        for callback_mask in 0u32..16 {
                            let r = Registry::new(3, 32, 5, 32).unwrap();
                            let p = r.register(3, 8).unwrap();
                            let q = r.register(1, 8).unwrap();
                            let h = r.begin_handler().unwrap();
                            let mut work = Vec::new();
                            for i in 0..4 {
                                let mut w = r.launch(if i < 3 { &p } else { &q }, &h).unwrap();
                                w.run(|buf| {
                                    assert!(buf.iter().all(|b| *b == 0));
                                    buf[0] = i as u8 + 1;
                                    if worker_mask & (1 << i) != 0 {
                                        panic!("worker fault");
                                    }
                                })
                                .unwrap();
                                work.push(w);
                            }
                            assert!(matches!(r.launch(&p, &h), Err(Error::Full)));
                            assert!(r.close().unwrap());
                            assert!(matches!(r.register(1, 1), Err(Error::Closed)));
                            r.finish_handler(&h).unwrap();
                            assert_eq!(r.finish_handler(&h), Err(Error::Obligation));
                            let mut left = [3, 1];
                            for (turn, i) in order.into_iter().enumerate() {
                                assert!(!r.try_retire().unwrap());
                                let s = r.snapshot().unwrap();
                                assert_eq!(s.work, 4 - turn);
                                assert_eq!(s.io_bytes, 8 * (4 - turn));
                                assert_eq!(s.pools[0].leased, left[0]);
                                assert_eq!(s.pools[1].leased, left[1]);
                                assert_eq!(
                                    s.pools[0].storage_bytes,
                                    if left[0] > 0 { 24 } else { 0 }
                                );
                                assert_eq!(
                                    s.pools[1].storage_bytes,
                                    if left[1] > 0 { 8 } else { 0 }
                                );
                                let worker_fault = worker_mask & (1 << i) != 0;
                                let callback_fault = callback_mask & (1 << i) != 0;
                                let result = work[i]
                                    .settle(|buf, outcome| {
                                        assert_eq!(buf[0], i as u8 + 1);
                                        assert_eq!(outcome.is_err(), worker_fault);
                                        if let Err(e) = outcome {
                                            assert_eq!(
                                                e.downcast_ref::<&str>(),
                                                Some(&"worker fault")
                                            );
                                        }
                                        assert!(!r.try_retire().unwrap());
                                        if callback_fault {
                                            panic!("callback fault");
                                        }
                                    })
                                    .unwrap();
                                assert_eq!(result.is_err(), callback_fault);
                                if let Err(e) = result {
                                    assert_eq!(e.downcast_ref::<&str>(), Some(&"callback fault"));
                                }
                                assert!(matches!(work[i].settle(|_, _| {}), Err(Error::Stage)));
                                left[if i < 3 { 0 } else { 1 }] -= 1;
                                settlements += 1;
                            }
                            assert!(r.try_retire().unwrap());
                            let s = r.snapshot().unwrap();
                            assert_eq!((s.work, s.io_bytes, s.handlers), (0, 0, 0));
                            assert!(s.pools.iter().all(|p| p.storage_bytes == 0
                                && p.leased == 0
                                && p.quarantined == 0));
                            cases += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!((cases, settlements), (6144, 24576));
    println!("RUST_MULTI_LEASE_PASS cases=6144 settlements=24576");
}

#[test]
fn abandoned_slot_never_refunded_or_reused() {
    for mode in 0..64 {
        let r = Registry::new(2, 24, 5, 32).unwrap();
        let p = r.register(2, 8).unwrap();
        let q = r.register(1, 8).unwrap();
        let h = r.begin_handler().unwrap();
        let mut a = r.launch(&p, &h).unwrap();
        let mut b = r.launch(&p, &h).unwrap();
        let mut peer = r.launch(&q, &h).unwrap();
        if mode & 1 != 0 {
            a.run(|buf| buf[0] = 23).unwrap();
        }
        drop(a);
        // Byte and obligation headroom remains; only pool capacity denies reuse.
        // Capacity remains at one quarantined plus one live; neither is reusable.
        assert!(matches!(r.launch(&p, &h), Err(Error::Full)));
        let s = r.snapshot().unwrap();
        assert_eq!(
            (
                s.work,
                s.io_bytes,
                s.pools[0].leased,
                s.pools[0].quarantined,
                s.pools[0].available
            ),
            (3, 24, 1, 1, 0)
        );
        r.close().unwrap();
        r.finish_handler(&h).unwrap();
        b.run(|buf| buf[0] = 7).unwrap();
        peer.run(|buf| buf[0] = 9).unwrap();
        if mode & 2 == 0 {
            b.settle(|buf, e| {
                assert!(e.is_ok());
                assert_eq!(buf[0], 7)
            })
            .unwrap()
            .unwrap();
            assert!(!r.try_retire().unwrap());
            peer.settle(|buf, e| {
                assert!(e.is_ok());
                assert_eq!(buf[0], 9)
            })
            .unwrap()
            .unwrap();
        } else {
            peer.settle(|buf, e| {
                assert!(e.is_ok());
                assert_eq!(buf[0], 9)
            })
            .unwrap()
            .unwrap();
            assert!(!r.try_retire().unwrap());
            b.settle(|buf, e| {
                assert!(e.is_ok());
                assert_eq!(buf[0], 7)
            })
            .unwrap()
            .unwrap();
        }
        assert!(!r.try_retire().unwrap());
        let s = r.snapshot().unwrap();
        assert_eq!(
            (
                s.work,
                s.io_bytes,
                s.pools[0].leased,
                s.pools[0].quarantined
            ),
            (1, 8, 0, 1)
        );
        assert_eq!(
            (
                s.pools[0].available,
                s.pools[0].storage_bytes,
                s.pools[1].storage_bytes
            ),
            (1, 8, 0)
        );
        assert!(!s.retired);
    }
    println!("RUST_MULTI_LEASE_QUARANTINE_PASS cases=64");
}

#[test]
fn independent_physical_slots_survive_neighbor_cancellation() {
    let registry = Registry::new_with_physical_capacity(1, 32, 5, 32, 2).unwrap();
    let a = registry.enroll_physical().unwrap().unwrap();
    let b = registry.enroll_physical().unwrap().unwrap();
    assert!(registry.cancel_physical(&a).unwrap());
    assert!(registry.settle_physical(&b).unwrap());
    let snapshot = registry.physical_snapshot().unwrap();
    assert_eq!((snapshot.cancelled, snapshot.available), (1, 1));
    assert!(registry.quarantine_physical(&a).unwrap());
    assert!(registry.physical_snapshot().unwrap().failed);
}
