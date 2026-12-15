//! Bounded exploration of the actual shared Rust host registry mutex paths.
//! The registry's internal std Arc lifetime machinery is not modeled by Loom.
use actor_pool_retirement_loom::Registry;
use loom::{model::Builder, sync::{Arc, atomic::{AtomicBool, Ordering}}, thread};

fn check(f: impl Fn() + Sync + Send + 'static) {
    let mut b = Builder::new();
    b.preemption_bound = Some(2);
    b.max_branches = 2000;
    b.check(f);
}

#[test]
fn two_acquirers_race_close() {
    check(|| {
        let r = Arc::new(Registry::new_with_physical_capacity(1, 8, 2, 8, 1).unwrap());
        let a = r.clone();
        let b = r.clone();
        let x = thread::spawn(move || a.enroll_physical().unwrap());
        let y = thread::spawn(move || b.enroll_physical().unwrap());
        assert!(r.close().unwrap());
        assert!(r.enroll_physical().unwrap().is_none());
        let tickets = [x.join().unwrap(), y.join().unwrap()];
        let count = tickets.iter().flatten().count();
        assert!(count <= 1);
        assert_eq!(r.physical_snapshot().unwrap().live, count);
        assert_eq!(r.try_retire().unwrap(), count == 0);
        for ticket in tickets.iter().flatten() {
            assert!(r.settle_physical(ticket).unwrap());
            assert!(!r.settle_physical(ticket).unwrap());
        }
        assert!(r.try_retire().unwrap());
    });
}

#[test]
fn reused_slot_rejects_stale_and_foreign_completion() {
    check(|| {
        let r = Arc::new(Registry::new_with_physical_capacity(1, 8, 2, 8, 1).unwrap());
        let other = Registry::new_with_physical_capacity(1, 8, 2, 8, 1).unwrap();
        let foreign = other.enroll_physical().unwrap().unwrap();
        let old = r.enroll_physical().unwrap().unwrap();
        assert!(r.settle_physical(&old).unwrap());
        let fresh = r.enroll_physical().unwrap().unwrap();
        let a = r.clone();
        let b = r.clone();
        let stale = thread::spawn(move || {
            assert!(!a.settle_physical(&old).unwrap());
            assert!(!a.settle_physical(&foreign).unwrap());
        });
        let exact = thread::spawn(move || {
            assert!(b.cancel_physical(&fresh).unwrap());
            assert!(b.settle_physical(&fresh).unwrap());
            assert!(!b.settle_physical(&fresh).unwrap());
        });
        r.close().unwrap();
        let _ = r.try_retire().unwrap();
        assert!(r.enroll_physical().unwrap().is_none());
        stale.join().unwrap();
        exact.join().unwrap();
        assert_eq!(r.physical_snapshot().unwrap().available, 1);
        assert!(r.try_retire().unwrap());
    });
}

#[test]
fn worker_payload_tail_blocks_observer_retirement() {
    struct Payload { registry: Arc<Registry>, done: Arc<AtomicBool> }
    impl Drop for Payload {
        fn drop(&mut self) {
            assert!(!self.registry.try_retire().unwrap());
            let s = self.registry.snapshot().unwrap();
            assert_eq!((s.work,s.io_bytes,s.pools[0].leased), (1,8,1));
            self.done.store(true, Ordering::Release);
        }
    }
    check(|| {
        let r = Arc::new(Registry::new(1,8,2,8).unwrap());
        let p = r.register(1,8).unwrap();
        let h = r.begin_handler().unwrap();
        let mut w = r.launch(&p,&h).unwrap();
        r.finish_handler(&h).unwrap();
        r.close().unwrap();
        let done = Arc::new(AtomicBool::new(false));
        let payload = Payload{registry:r.clone(),done:done.clone()};
        let worker = thread::spawn(move || {
            w.run(|_|std::panic::panic_any(payload)).unwrap();
            w.settle(|_,o|assert!(o.is_err())).unwrap().unwrap();
        });
        let observer = r.clone();
        let flag = done.clone();
        let probe = thread::spawn(move || {
            if observer.try_retire().unwrap() {
                assert!(flag.load(Ordering::Acquire));
            }
        });
        worker.join().unwrap();
        probe.join().unwrap();
        assert!(done.load(Ordering::Acquire));
        assert!(r.try_retire().unwrap());
    });
}

#[test]
fn quarantine_and_exact_settlement_are_mutually_exclusive() {
    check(|| {
        let r = Arc::new(Registry::new_with_physical_capacity(1, 8, 2, 8, 2).unwrap());
        let old = r.enroll_physical().unwrap().unwrap();
        assert!(r.settle_physical(&old).unwrap());
        let target = r.enroll_physical().unwrap().unwrap();
        let peer = r.enroll_physical().unwrap().unwrap();
        assert!(r.cancel_physical(&target).unwrap());
        r.close().unwrap();
        let a = r.clone();
        let b = r.clone();
        let x = target.clone();
        let y = target.clone();
        let quarantine = thread::spawn(move || a.quarantine_physical(&x).unwrap());
        let settle = thread::spawn(move || b.settle_physical(&y).unwrap());
        assert!(!r.settle_physical(&old).unwrap());
        assert!(!r.try_retire().unwrap()); // peer debt cannot disappear
        let q = quarantine.join().unwrap();
        let s = settle.join().unwrap();
        assert_ne!(q,s);
        let snap = r.physical_snapshot().unwrap();
        assert_eq!(snap.live,1);
        assert_eq!(snap.quarantine,usize::from(q));
        assert_eq!(snap.available,usize::from(s));
        assert_eq!(snap.failed,q);
        assert!(!r.settle_physical(&target).unwrap());
        assert_eq!(r.settle_physical(&peer).unwrap(),s);
        assert_eq!(r.try_retire().unwrap(),s);
        assert!(r.enroll_physical().unwrap().is_none());
    });
}

#[test]
fn peer_quarantine_preserves_own_credit_and_never_reopens_admission() {
    check(|| {
        let r = Arc::new(Registry::new_with_physical_capacity(1, 8, 2, 8, 2).unwrap());
        let own = r.enroll_physical().unwrap().unwrap();
        let peer = r.enroll_physical().unwrap().unwrap();
        let a = r.clone();
        let b = r.clone();
        let x = own.clone();
        let q = thread::spawn(move || a.quarantine_physical(&peer).unwrap());
        let s = thread::spawn(move || b.settle_physical(&x).unwrap());
        assert!(q.join().unwrap());
        let settled = s.join().unwrap();
        let snap = r.physical_snapshot().unwrap();
        assert_eq!(snap.quarantine,1);
        assert_eq!(snap.live,usize::from(!settled));
        assert!(snap.failed);
        assert!(r.enroll_physical().unwrap().is_none());
        assert!(!r.settle_physical(&own).unwrap());
        r.close().unwrap();
        assert!(!r.try_retire().unwrap());
    });
}
