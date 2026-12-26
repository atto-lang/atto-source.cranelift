//! HOST_ONLY actual registry terminal arbitration.
#[path = "../src/pool_retirement_registry_v1.rs"]
#[allow(dead_code)] // each test binary exercises a subset of the shared module
mod registry;
use registry::Registry;
use std::sync::Barrier;
#[test]
fn receipt_terminal_arbitration() {
    for _ in 0..256 {
        let r = Registry::new_with_physical_capacity(1, 8, 2, 8, 2).unwrap();
        let old = r.enroll_physical().unwrap().unwrap();
        assert!(r.settle_physical(&old).unwrap());
        let t = r.enroll_physical().unwrap().unwrap();
        let peer = r.enroll_physical().unwrap().unwrap();
        r.close().unwrap();
        let gate = Barrier::new(3);
        let (settled, quarantined) = std::thread::scope(|s| {
            let c = s.spawn(|| {
                gate.wait();
                r.cancel_physical(&t).unwrap()
            });
            let a = s.spawn(|| {
                gate.wait();
                r.settle_physical(&t).unwrap()
            });
            let b = s.spawn(|| {
                gate.wait();
                r.quarantine_physical(&t).unwrap()
            });
            c.join().unwrap();
            (a.join().unwrap(), b.join().unwrap())
        });
        assert_ne!(settled, quarantined);
        assert!(!r.settle_physical(&old).unwrap());
        assert!(!r.try_retire().unwrap());
        let snap = r.physical_snapshot().unwrap();
        assert_eq!(
            (snap.live, snap.cancelled, snap.quarantine, snap.failed),
            (1, 0, usize::from(quarantined), quarantined)
        );
        assert!(!r.cancel_physical(&t).unwrap());
        assert!(!r.settle_physical(&t).unwrap());
        assert!(!r.quarantine_physical(&t).unwrap());
        assert_eq!(r.settle_physical(&peer).unwrap(), settled);
        assert_eq!(r.try_retire().unwrap(), settled);
    }
    println!("PHYSICAL_RACE_PRODUCT_PASS races=256 stale=256 peer=256");
}
