//! HOST_ONLY: actual registry retirement observer races, shared Rust/Cranelift.
#[path = "../src/pool_retirement_registry_v1.rs"]
#[allow(dead_code)] // each test binary exercises a subset of the shared module
mod registry;
use registry::Registry;
use std::sync::Barrier;

#[test]
fn blocked_callback_retains_debt_after_physical_settlement() {
    for _ in 0..128 {
        let r = Registry::new_with_physical_capacity(1, 8, 2, 8, 1).unwrap();
        let pool = r.register(1, 8).unwrap();
        let handler = r.begin_handler().unwrap();
        let ticket = r.enroll_physical().unwrap().unwrap();
        let mut work = r.launch(&pool, &handler).unwrap();
        work.run(|buf| buf[0] = 42).unwrap();
        r.close().unwrap();
        r.finish_handler(&handler).unwrap();
        let entered = Barrier::new(2);
        let release = Barrier::new(2);
        let (settled, before, snapshot, physical, callback) = std::thread::scope(|s| {
            let worker = s.spawn(|| {
                work.settle(|buf, outcome| {
                    entered.wait();
                    release.wait();
                    assert!(outcome.is_ok());
                    assert_eq!(buf[0], 42);
                })
            });
            entered.wait();
            let settled = r.settle_physical(&ticket);
            let before = r.try_retire();
            let snapshot = r.snapshot();
            let physical = r.physical_snapshot();
            // Always unblock the callback before inspecting results.
            release.wait();
            (settled, before, snapshot, physical, worker.join().unwrap())
        });
        assert!(settled.unwrap());
        assert!(!before.unwrap());
        let snapshot = snapshot.unwrap();
        let physical = physical.unwrap();
        assert_eq!(
            (snapshot.retired, snapshot.work, snapshot.io_bytes),
            (false, 1, 8)
        );
        assert_eq!(
            (snapshot.pools[0].leased, snapshot.pools[0].storage_bytes),
            (1, 8)
        );
        assert_eq!(
            (physical.live, physical.cancelled, physical.quarantine),
            (0, 0, 0)
        );
        assert!(callback.unwrap().is_ok());
        assert!(r.try_retire().unwrap());
        let final_state = r.snapshot().unwrap();
        assert_eq!(
            (
                final_state.work,
                final_state.io_bytes,
                final_state.pools[0].storage_bytes
            ),
            (0, 0, 0)
        );
        assert!(!r.settle_physical(&ticket).unwrap());
    }
    println!("CALLBACK_DEBT_RACE_PASS rounds=128");
}

#[test]
fn retirement_observer_races_last_receipt_or_quarantine() {
    for quarantine in [false, true] {
        for _ in 0..128 {
            let r = Registry::new_with_physical_capacity(1, 8, 2, 8, 1).unwrap();
            let ticket = r.enroll_physical().unwrap().unwrap();
            r.cancel_physical(&ticket).unwrap();
            r.close().unwrap();
            assert!(!r.try_retire().unwrap());
            let gate = Barrier::new(2);
            let (terminal, observation) = std::thread::scope(|s| {
                let terminal = s.spawn(|| {
                    gate.wait();
                    if quarantine {
                        r.quarantine_physical(&ticket).unwrap()
                    } else {
                        r.settle_physical(&ticket).unwrap()
                    }
                });
                let observer = s.spawn(|| {
                    gate.wait();
                    let done = r.try_retire().unwrap();
                    if done {
                        let p = r.physical_snapshot().unwrap();
                        assert_eq!(
                            (p.live, p.cancelled, p.quarantine, p.failed),
                            (0, 0, 0, false)
                        );
                    }
                    done
                });
                (terminal.join().unwrap(), observer.join().unwrap())
            });
            assert!(terminal);
            if quarantine {
                assert!(!observation);
            }
            assert_eq!(r.try_retire().unwrap(), !quarantine);
            assert_eq!(r.try_retire().unwrap(), !quarantine);
            assert_eq!(r.snapshot().unwrap().retired, !quarantine);
            assert!(!r.settle_physical(&ticket).unwrap());
            assert!(!r.quarantine_physical(&ticket).unwrap());
        }
    }
    println!("LAST_RECEIPT_RACE_PASS rounds=256");
}
