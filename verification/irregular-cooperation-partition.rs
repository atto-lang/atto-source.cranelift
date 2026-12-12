extern crate cooperation_gate;
use cooperation_gate::AmortizedCooperation;

fn main() {
    let mut checks: u64 = 0;
    let mut polls: u64 = 0;
    let mut resets: u64 = 0;
    for seed in 1..=64u32 {
        let mut rng = seed;
        let mut meter = AmortizedCooperation::default();
        let mut logical = 0u64;
        for _ in 0..1024 {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            let size = rng % 1025;
            meter.begin_dispatch();
            resets += 1;
            assert_eq!(meter.completed_backedges(), 0, "dispatch reset mismatch");
            assert!(!meter.fairness_expired(), "fresh dispatch expired");
            for local in 1..=u64::from(size) {
                logical += 1;
                checks += 1;
                let due = meter.completed_backedge_needs_poll();
                assert_eq!(due, logical % 128 == 0, "poll phase mismatch");
                assert_eq!(meter.completed_backedges(), local, "charge mismatch");
                assert_eq!(meter.fairness_expired(), local >= 512, "fairness mismatch");
                if due { polls += 1; }
            }
        }
    }
    assert_eq!((checks, polls, resets), (33_664_219, 262_967, 65_536));
    println!("HOST_ONLY_IRREGULAR_PARTITION_PASS checks={checks} polls={polls} resets={resets}");
}
