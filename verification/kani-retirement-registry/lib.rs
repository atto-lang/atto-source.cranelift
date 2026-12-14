//! HOST_ONLY bounded sequential proof over the actual registry.
//! Loom and TSan separately exercise concurrent behavior; no driver proof.
//! The harnesses allocate at most two physical slots and no registered pools.
//! A smaller unwind limit is checked, not assumed: any failed unwinding assertion
//! is a failed proof. All symbolic branches and safety checks remain enabled.
#![allow(dead_code)]
#![allow(unexpected_cfgs)]
#[path = "../../src/pool_retirement_registry_v1.rs"]
mod registry;
use registry::Registry;

#[kani::proof]
#[kani::unwind(4)]
fn actual_physical_terminal_observer_two_slots() {
    let r = Registry::new_with_physical_capacity(1, 8, 2, 8, 2).unwrap();
    let a = r.enroll_physical().unwrap().unwrap();
    let b = r.enroll_physical().unwrap().unwrap();
    assert!(r.enroll_physical().unwrap().is_none());
    let cancel_a: bool = kani::any();
    let cancel_b: bool = kani::any();
    if cancel_a { assert!(r.cancel_physical(&a).unwrap()); }
    if cancel_b { assert!(r.cancel_physical(&b).unwrap()); }
    assert!(r.close().unwrap());
    assert!(!r.try_retire().unwrap());
    let snap = r.physical_snapshot().unwrap();
    assert_eq!(snap.live + snap.cancelled, 2);
    assert_eq!(snap.available, 0);
    let reverse: bool = kani::any();
    let (first, second) = if reverse { (&b, &a) } else { (&a, &b) };
    assert!(r.settle_physical(first).unwrap());
    assert!(!r.try_retire().unwrap());
    assert!(!r.settle_physical(first).unwrap());
    assert!(!r.quarantine_physical(first).unwrap());
    let quarantine: bool = kani::any();
    if quarantine {
        assert!(r.quarantine_physical(second).unwrap());
        assert!(!r.try_retire().unwrap());
        assert!(!r.settle_physical(second).unwrap());
        let s = r.physical_snapshot().unwrap();
        assert!(s.failed);
        assert_eq!(s.quarantine, 1);
    } else {
        assert!(r.settle_physical(second).unwrap());
        assert!(r.try_retire().unwrap());
        assert!(r.snapshot().unwrap().retired);
        assert!(r.try_retire().unwrap());
    }
    assert!(r.enroll_physical().unwrap().is_none());
    assert!(!r.settle_physical(second).unwrap());
}

#[kani::proof]
#[kani::unwind(4)]
fn actual_physical_stale_and_foreign_receipt_denial() {
    let r = Registry::new_with_physical_capacity(1, 8, 2, 8, 1).unwrap();
    let peer = Registry::new_with_physical_capacity(1, 8, 2, 8, 1).unwrap();
    let stale = r.enroll_physical().unwrap().unwrap();
    let foreign = peer.enroll_physical().unwrap().unwrap();
    assert!(r.settle_physical(&stale).unwrap());
    let current = r.enroll_physical().unwrap().unwrap();
    let before = r.physical_snapshot().unwrap();
    for bad in [&stale, &foreign] {
        assert!(!r.cancel_physical(bad).unwrap());
        assert!(!r.settle_physical(bad).unwrap());
        assert!(!r.quarantine_physical(bad).unwrap());
        assert_eq!(r.physical_snapshot().unwrap(), before);
    }
    r.close().unwrap();
    assert!(!r.try_retire().unwrap());
    assert!(r.settle_physical(&current).unwrap());
    assert!(r.try_retire().unwrap());
    assert_eq!(peer.physical_snapshot().unwrap().live, 1);
    assert!(peer.settle_physical(&foreign).unwrap());
}
