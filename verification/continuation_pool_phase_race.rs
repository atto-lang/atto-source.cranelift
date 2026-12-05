//! Actual host primitives, test-only adapter with staged concurrent actors.
#[allow(dead_code)]
#[path = "../src/select_continuation_fence.rs"]
mod fence;
#[allow(dead_code)]
#[path = "../src/multi_pool_reservation_ledger_v1.rs"]
mod pool;
use fence::Fence;
use pool::Ledger;
use std::sync::Barrier;
use std::thread;

fn run(fail: bool) {
    let p = Ledger::<2, 3>::new([u64::MAX; 2]);
    let a = Fence::new(1, 1).unwrap();
    let b = Fence::new(1, 1).unwrap();
    let ra = p.reserve([Some(u64::MAX - 1), Some(2)]).unwrap();
    let rb = p.reserve([Some(1), Some(u64::MAX - 2)]).unwrap();
    let ta = a.register(1).unwrap();
    let tb = b.register(1).unwrap();
    let phases = Barrier::new(3);
    thread::scope(|s| {
        let x = s.spawn(|| {
            let e = a.claim(&ta).unwrap();
            phases.wait();
            phases.wait();
            drop(e);
            phases.wait();
            phases.wait();
            phases.wait(); // Subject reclaim waits for intermediate observation.
            assert!(a.retirement_ready());
            let refund = !fail && p.acknowledge_reclaim(&ra).is_ok();
            phases.wait();
            refund
        });
        let y = s.spawn(|| {
            let e = b.claim(&tb).unwrap();
            phases.wait();
            phases.wait();
            drop(e);
            phases.wait();
            assert!(b.retirement_ready());
            let refund = p.acknowledge_reclaim(&rb).is_ok();
            phases.wait();
            phases.wait();
            phases.wait();
            refund
        });
        phases.wait();
        assert!(a.close() && b.close());
        assert!(!a.retirement_ready() && !b.retirement_ready());
        assert_eq!(p.used(), Ok([u64::MAX; 2]));
        assert!(p.reserve([Some(1), None]).is_err());
        assert!(p.reserve([None, Some(1)]).is_err());
        phases.wait();
        phases.wait();
        phases.wait();
        assert_eq!(p.used(), Ok([u64::MAX - 1, 2]), "peer-only refund vector");
        assert!(a.retirement_ready() && b.retirement_ready());
        assert!(p.acknowledge_reclaim(&rb).is_err());
        let intermediate=p.reserve([Some(1), Some(u64::MAX - 2)]).unwrap();
        assert_eq!(p.used(), Ok([u64::MAX; 2]));
        p.acknowledge_reclaim(&intermediate).unwrap();
        assert_eq!(p.used(), Ok([u64::MAX - 1, 2]));
        phases.wait();
        phases.wait();
        assert_eq!(x.join().unwrap(), !fail);
        assert!(y.join().unwrap());
    });
    assert!(a.retirement_ready() && b.retirement_ready());
    assert!(p.acknowledge_reclaim(&rb).is_err());
    if !fail { assert!(p.acknowledge_reclaim(&ra).is_err()); }
    let expected = if fail { [u64::MAX - 1, 2] } else { [0, 0] };
    assert_eq!(p.used(), Ok(expected));
    let probe = p.reserve([Some(1), Some(u64::MAX - 2)]).unwrap();
    assert!(p.acknowledge_reclaim(&rb).is_err());
    p.acknowledge_reclaim(&probe).unwrap();
    assert_eq!(p.used(), Ok(expected));
}
fn main() {
    for _ in 0..128 { run(false); run(true); }
    println!("RUST_HOST_POOL_PHASE_RACE_PASS histories=256 successful=128 quarantined=128 actors=512 peer_only_observations=256");
}
