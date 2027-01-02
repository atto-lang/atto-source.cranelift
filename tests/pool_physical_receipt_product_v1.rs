//! HOST_ONLY composition of independent real registry modules.
//! The AND gate here is a test observer, not production actor retirement.
#[path = "../src/physical_receipt_registry_v1.rs"]
mod physical_receipt_registry_v1;
#[path = "../src/pool_retirement_registry_v1.rs"]
#[allow(dead_code)] // each test binary exercises a subset of the shared module
mod pool_retirement_registry_v1;
use physical_receipt_registry_v1::PhysicalReceiptRegistry;
use pool_retirement_registry_v1::{Error, Registry};

#[test]
fn six_event_receipt_product() {
    let mut histories = 0;
    let mut leases = 0;
    let mut receipts = 0;
    for a in 0usize..6 {
        for b in 0usize..6 {
            for c in 0usize..6 {
                for d in 0usize..6 {
                    for e in 0usize..6 {
                        for f in 0usize..6 {
                            let order = [a, b, c, d, e, f];
                            if (0..6).any(|i| (0..i).any(|j| order[i] == order[j])) {
                                continue;
                            }
                            for mask in 0u32..16 {
                                let r = Registry::new(2, 32, 5, 32).unwrap();
                                let p = r.register(3, 8).unwrap();
                                let q = r.register(1, 8).unwrap();
                                let h = r.begin_handler().unwrap();
                                let physical = PhysicalReceiptRegistry::new(2).unwrap();
                                let peer = PhysicalReceiptRegistry::new(1).unwrap();
                                let old = physical.enroll().unwrap().unwrap();
                                assert!(physical.settle(&old).unwrap());
                                let tickets = [
                                    physical.enroll().unwrap().unwrap(),
                                    physical.enroll().unwrap().unwrap(),
                                ];
                                let foreign = peer.enroll().unwrap().unwrap();
                                assert!(physical.enroll().unwrap().is_none());
                                assert!(
                                    !physical.settle(&old).unwrap()
                                        && !physical.settle(&foreign).unwrap()
                                );
                                let mut work = Vec::new();
                                for i in 0..4 {
                                    let mut w = r.launch(if i < 3 { &p } else { &q }, &h).unwrap();
                                    w.run(|buf| buf[0] = i as u8 + 1).unwrap();
                                    work.push(w);
                                }
                                assert!(r.close().unwrap());
                                r.finish_handler(&h).unwrap();
                                physical.seal().unwrap();
                                peer.seal().unwrap();
                                let cancelled = (mask % 2) as usize;
                                assert!(physical.request_cancel(&tickets[cancelled]).unwrap());
                                assert!(!physical.request_cancel(&tickets[cancelled]).unwrap());
                                assert!(physical.enroll().unwrap().is_none());
                                let mut live = 4;
                                let mut driver = 2;
                                let mut cancellation = 1;
                                let mut left = [3, 1];
                                for event in order {
                                    let pool_done = r.try_retire().unwrap();
                                    let physical_done = physical.try_retire().unwrap();
                                    assert_eq!(pool_done, live == 0);
                                    assert_eq!(physical_done, driver == 0);
                                    assert!(!(pool_done && physical_done));
                                    let s = r.snapshot().unwrap();
                                    let t = physical.snapshot().unwrap();
                                    assert_eq!((s.work, s.io_bytes), (live, 8 * live));
                                    assert_eq!(
                                        (t.live + t.cancelled, t.cancelled),
                                        (driver, cancellation)
                                    );
                                    for (j, count) in left.iter().enumerate() {
                                        assert_eq!(s.pools[j].leased, *count);
                                        assert_eq!(
                                            s.pools[j].storage_bytes,
                                            if *count == 0 {
                                                0
                                            } else if j == 0 {
                                                24
                                            } else {
                                                8
                                            }
                                        );
                                    }
                                    if event < 4 {
                                        let fail = mask & (1 << event) != 0;
                                        let result = work[event]
                                            .settle(|buf, outcome| {
                                                assert!(outcome.is_ok());
                                                assert_eq!(buf[0], event as u8 + 1);
                                                assert!(!r.try_retire().unwrap());
                                                if fail {
                                                    panic!("callback fault");
                                                }
                                            })
                                            .unwrap();
                                        assert_eq!(result.is_err(), fail);
                                        if let Err(e) = result {
                                            assert_eq!(
                                                e.downcast_ref::<&str>(),
                                                Some(&"callback fault")
                                            );
                                        }
                                        assert!(matches!(
                                            work[event].settle(|_, _| {}),
                                            Err(Error::Stage)
                                        ));
                                        live -= 1;
                                        left[if event < 3 { 0 } else { 1 }] -= 1;
                                        leases += 1;
                                    } else {
                                        let i = event - 4;
                                        // Trusted abstract driver-return event, not a real OS join.
                                        assert!(physical.settle(&tickets[i]).unwrap());
                                        assert!(!physical.settle(&tickets[i]).unwrap());
                                        driver -= 1;
                                        if i == cancelled {
                                            cancellation -= 1;
                                        }
                                        receipts += 1;
                                    }
                                    let p_done = r.try_retire().unwrap();
                                    let d_done = physical.try_retire().unwrap();
                                    assert_eq!(p_done && d_done, live == 0 && driver == 0);
                                    assert!(!peer.try_retire().unwrap());
                                }
                                assert!(
                                    peer.settle(&foreign).unwrap() && peer.try_retire().unwrap()
                                );
                                histories += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!((histories, leases, receipts), (11520, 46080, 23040));
    println!("RUST_RECEIPT_PRODUCT_PASS histories=11520 leases=46080 receipts=23040");
}
#[test]
fn sticky_physical_quarantine_blocks_composed_gate() {
    for mode in 0..64 {
        let r = Registry::new(1, 16, 3, 16).unwrap();
        let p = r.register(2, 8).unwrap();
        let h = r.begin_handler().unwrap();
        let d = PhysicalReceiptRegistry::new(2).unwrap();
        let a = d.enroll().unwrap().unwrap();
        let b = d.enroll().unwrap().unwrap();
        let mut w = [r.launch(&p, &h).unwrap(), r.launch(&p, &h).unwrap()];
        r.close().unwrap();
        r.finish_handler(&h).unwrap();
        d.seal().unwrap();
        if mode & 1 != 0 {
            assert!(d.request_cancel(&a).unwrap());
        }
        assert!(d.quarantine(&a).unwrap());
        assert!(!d.settle(&a).unwrap() && !d.settle(&b).unwrap());
        for worker in &mut w {
            worker.run(|buf| buf[0] = 7).unwrap();
            worker
                .settle(|buf, outcome| {
                    assert!(outcome.is_ok());
                    assert_eq!(buf[0], 7);
                })
                .unwrap()
                .unwrap();
        }
        assert!(r.try_retire().unwrap());
        assert!(!d.try_retire().unwrap());
        let s = d.snapshot().unwrap();
        assert!(s.failed && !s.retired);
        assert_eq!((s.quarantine, s.live), (1, 1));
        assert_eq!(r.snapshot().unwrap().io_bytes, 0);
    }
    println!("RUST_RECEIPT_QUARANTINE_PASS cases=64");
}

#[test]
fn stale_completion_cannot_release_quarantined_replacement() {
    let registry = Registry::new_with_physical_capacity(1, 32, 5, 32, 1).unwrap();
    let first = registry.enroll_physical().unwrap().unwrap();
    assert!(registry.cancel_physical(&first).unwrap());
    assert!(registry.settle_physical(&first).unwrap());
    let next = registry.enroll_physical().unwrap().unwrap();
    assert!(!registry.settle_physical(&first).unwrap());
    assert!(registry.quarantine_physical(&next).unwrap());
    assert!(!registry.settle_physical(&first).unwrap());
    let snapshot = registry.physical_snapshot().unwrap();
    assert_eq!((snapshot.quarantine, snapshot.available), (1, 0));
}
