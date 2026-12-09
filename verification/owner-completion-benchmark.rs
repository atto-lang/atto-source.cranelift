// Same-owner round-trip benchmark; no timing threshold or contention claim.
#[allow(dead_code)]
#[path="../src/owner_completion_pump.rs"]
mod pump;
use pump::{OwnerCompletionPump,Outcome};
use std::time::{Duration,Instant};
fn cycle(p:&OwnerCompletionPump,value:u64){
    let t=p.reserve().unwrap().unwrap();
    assert!(p.complete(&t,value).unwrap());
    let mut observed=0;
    assert_eq!(p.run_one(Duration::ZERO,|v|observed=v).unwrap(),Outcome::Ran);
    assert_eq!(observed,value);
}
fn bench(capacity:usize){
    let p=OwnerCompletionPump::new(capacity).unwrap();
    const ROUNDS:u64=200000;
    const SAMPLES:usize=20000;
    for i in 0..32768{cycle(&p,i)}
    let start=Instant::now();
    for i in 0..ROUNDS{cycle(&p,i)}
    let elapsed=start.elapsed().as_nanos();
    let mut times=vec![0u128;SAMPLES];
    for (i,t) in times.iter_mut().enumerate(){
        let start=Instant::now();cycle(&p,i as u64);*t=start.elapsed().as_nanos();
    }
    times.sort_unstable();
    let percentile=|pctl:usize|times[(SAMPLES*pctl).div_ceil(100)-1];
    assert!(elapsed>0);
    p.seal().unwrap();
    assert_eq!(p.run_one(Duration::ZERO,|_|panic!("extra")).unwrap(),Outcome::Drained);
    println!("RUST_OWNER_BENCH capacity={capacity} rounds={ROUNDS} elapsed_ns={elapsed} samples={SAMPLES} p50_ns={} p95_ns={} p99_ns={} max_ns={}",percentile(50),percentile(95),percentile(99),times[SAMPLES-1]);
}
fn main(){for n in [1,8,64]{bench(n)}println!("RUST_OWNER_BENCH_PASS capacities=3 rounds=600000 samples=60000")}
