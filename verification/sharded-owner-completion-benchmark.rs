// Standalone bounded multi-producer reference benchmark.
// Count Rust global allocation calls between warm and finish barriers.
// Includes timer and instrumentation overhead; no timing or fairness threshold.
#[allow(dead_code)]
#[path="../src/sharded_owner_completion.rs"]
mod sharded;
use sharded::{ShardedOwnerCompletion,Outcome};
use std::alloc::{GlobalAlloc,Layout,System};
use std::sync::{Barrier,atomic::{AtomicUsize,AtomicU64,Ordering}};
use std::thread;
use std::time::{Duration,Instant};
use std::hint::black_box;
struct Counting;
static CALLS:AtomicUsize=AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self,l:Layout)->*mut u8 {CALLS.fetch_add(1,Ordering::Relaxed);unsafe{System.alloc(l)}}
    unsafe fn alloc_zeroed(&self,l:Layout)->*mut u8 {CALLS.fetch_add(1,Ordering::Relaxed);unsafe{System.alloc_zeroed(l)}}
    unsafe fn realloc(&self,p:*mut u8,l:Layout,n:usize)->*mut u8 {CALLS.fetch_add(1,Ordering::Relaxed);unsafe{System.realloc(p,l,n)}}
    unsafe fn dealloc(&self,p:*mut u8,l:Layout){unsafe{System.dealloc(p,l)}}
}
#[global_allocator] static ALLOC:Counting=Counting;
const WARM:usize=1024;
const COUNT:usize=10000;
fn route(id:usize,producers:usize,shards:usize,skew:bool)->usize{
    if skew&&id<producers*3/4{0}else{id%shards.max(1)}
}
fn bench(producers:usize,shards:usize,skew:bool,mode:&str){
    let capacity=64;
    let mut weights=vec![0u32;shards];
    for id in 0..producers{weights[route(id,producers,shards,skew)]+=1;}
    let caps=sharded::weighted_capacities(capacity,&weights).unwrap();
    let hot_cap=caps[0];
    let p=ShardedOwnerCompletion::new(&caps).unwrap();
    let mut limits:Vec<usize>=caps.iter().map(|&c|if mode=="full"{c}else{c.min(4)}).collect();
    for (k,&limit) in limits.iter().enumerate(){assert!(p.set_admission_limit(k,limit).unwrap());}
    let mut sample_count=vec![0usize;shards];
    let mut sample_sum=vec![0u128;shards];
    let mut changes=0usize;let mut max_sampled_live=0usize;
    let mut selected=0usize;
    let barrier=Barrier::new(producers+1);
    let epoch=Instant::now();
    let ticks=||u64::try_from(epoch.elapsed().as_nanos()).unwrap();
    let stamps:Vec<AtomicU64>=(0..producers*COUNT).map(|_|AtomicU64::new(0)).collect();
    let retries:Vec<AtomicU64>=(0..producers).map(|_|AtomicU64::new(0)).collect();
    let mut seen=vec![0usize;producers];
    let mut latency=vec![0u64;producers*COUNT];
    let mut elapsed=0u128;
    let mut allocations=0usize;
    thread::scope(|scope|{
        for id in 0..producers{
            let (p,b,stamps,retries,ticks)=(&p,&barrier,&stamps,&retries,&ticks);
            scope.spawn(move||{
                for measured in [false,true]{
                    let mut rejected=0u64;
                    let count=if measured{COUNT}else{WARM};
                    for seq in 0..count{
                        let t=loop{
                            let route=route(id,producers,shards,skew);
                            if let Some(t)=p.reserve(route).unwrap(){break t}
                            rejected+=1;thread::yield_now();
                        };
                        if measured{stamps[id*COUNT+seq].store(ticks(),Ordering::Release);}
                        assert!(p.complete(&t,((id as u64)<<32)|seq as u64).unwrap());
                    }
                    if measured{retries[id].store(rejected,Ordering::Relaxed);}
                    b.wait();
                    if !measured{b.wait();}
                }
                // Keep all worker threads alive through allocation snapshot.
                b.wait();
            });
        }
        for _ in 0..producers*WARM{
            assert_eq!(p.run_one(Duration::from_secs(10),|v|{
                let id=(v>>32) as usize;let seq=(v as u32) as usize;
                assert_eq!(seen[id],seq);seen[id]+=1;
            }).unwrap(),Outcome::Ran);
        }
        assert!(seen.iter().all(|&v|v==WARM));seen.fill(0);
        barrier.wait();
        let before=CALLS.load(Ordering::Relaxed);
        let start=Instant::now();
        barrier.wait();
        for i in 0..producers*COUNT{
            assert_eq!(p.run_one(Duration::from_secs(10),|v|{
                let id=(v>>32) as usize;let seq=(v as u32) as usize;
                assert_eq!(seen[id],seq);seen[id]+=1;
                let t=stamps[id*COUNT+seq].load(Ordering::Acquire);
                assert!(t>0);latency[i]=ticks().checked_sub(t).unwrap();selected=route(id,producers,shards,skew);
            }).unwrap(),Outcome::Ran);
            let k=selected;
            sample_count[k]+=1;sample_sum[k]+=u128::from(latency[i]);
            if sample_count[k]==256{
                let (physical,old,live,_)=p.admission_snapshot(k).unwrap();
                assert_eq!(old,limits[k]);assert_eq!(physical,caps[k]);
                max_sampled_live=max_sampled_live.max(live);
                let mean=sample_sum[k]/256;
                if mode=="adaptive"{
                    let next=if mean>20_000{(old/2).max(1)}else if mean<10_000{(old+1).min(physical)}else{old};
                    if next!=old{assert!(p.set_admission_limit(k,next).unwrap());limits[k]=next;changes+=1;}
                }
                sample_count[k]=0;sample_sum[k]=0;
            }
        }
        barrier.wait();
        elapsed=start.elapsed().as_nanos();
        allocations=CALLS.load(Ordering::Relaxed)-before;
        barrier.wait();
    });
    assert!(seen.iter().all(|&v|v==COUNT));
    p.seal().unwrap();assert_eq!(p.run_one(Duration::ZERO,|_|panic!("extra")).unwrap(),Outcome::Drained);
    assert!(elapsed>0);
    latency.sort_unstable();
    let pctl=|q:usize|latency[(latency.len()*q).div_ceil(100)-1];
    let rejected:u64=retries.iter().map(|r|r.load(Ordering::Relaxed)).sum();
    println!("LIMIT_BENCH mode={mode} skew={skew} shards={shards} hot_cap={hot_cap} hot_final={} changes={changes} max_sampled_live={max_sampled_live} producers={producers} capacity={capacity} completions={} elapsed_ns={elapsed} retry_attempts={rejected} p50_ns={} p95_ns={} p99_ns={} allocator_calls={allocations}",limits[0],producers*COUNT,pctl(50),pctl(95),pctl(99));
    assert_eq!(allocations,0,"warmed global allocator entry calls");
}
fn main(){
    let before=CALLS.load(Ordering::Relaxed);
    let control=black_box(Box::new(black_box(123u64)));
    assert_eq!(*control,123);assert!(CALLS.load(Ordering::Relaxed)>before);drop(control);
    let modes=if std::env::var("ATTO_REVERSE").as_deref()==Ok("1"){["adaptive","fixed","full"]}else{["full","fixed","adaptive"]};
    for skew in [false,true]{for shards in [8,16,32]{for mode in modes{bench(16,shards,skew,mode);}}}
    println!("LIMIT_BENCH_PASS cases=18 completions=2880000 allocator_control=1");
}
