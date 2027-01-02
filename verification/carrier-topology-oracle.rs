// Actual production Plan entry points, compared with an independent oracle.
// This is implementation qualification, not a proof of scheduler fairness.
#[path = "../src/carrier_topology.rs"]
mod carrier_topology;
use carrier_topology::{Location, Plan};

fn oracle_tier(a: Location, b: Location) -> usize {
    let shared_package = a.package != -1 && a.package == b.package;
    for (i, (x,y)) in [(a.core,b.core),(a.l2,b.l2),(a.llc,b.llc)].into_iter().enumerate() {
        if shared_package && x != -1 && x == y { return i; }
    }
    if a.numa != -1 && a.numa == b.numa { 3 } else { 4 }
}
fn expected(groups: &[Vec<usize>;5], rank: usize, rotation: i32) -> usize {
    let mut rank = rank;
    for group in groups {
        if rank < group.len() {
            let m = group.len() as i128;
            // Independent arithmetic: signed remainder, normalize before addition.
            let r = i128::from(rotation) % m;
            let s = if r < 0 { r + m } else { r };
            let x = s + rank as i128;
            return group[if x >= m { x - m } else { x } as usize];
        }
        rank -= group.len();
    }
    unreachable!("oracle rank outside peer set")
}
fn main() {
    let rotations = [i32::MIN, i32::MIN+1, -513, -1, 0, 1, 513, i32::MAX-1, i32::MAX];
    let mut checks = 0u64;
    for n in (1usize..=64).chain([127,256,512]) {
        for mixed in [false,true] {
            let loc: Vec<_> = (0..n).map(|i| {
                let i = i as i32;
                if !mixed || i % 7 == 0 { Location::UNKNOWN }
                else { Location {cpu:i,package:i/32,core:i/2,l2:i/4,llc:i/16,numa:i/64} }
            }).collect();
            let plan = Plan::new(&loc).expect("valid topology");
            for thief in 0..n {
                let mut groups: [Vec<usize>;5] = std::array::from_fn(|_| Vec::new());
                let mut global: [Vec<usize>;5] = std::array::from_fn(|_| Vec::new());
                for j in 0..n {
                    if j != thief {
                        groups[oracle_tier(loc[thief],loc[j])].push(j);
                        global[0].push(j);
                    }
                }
                for rotation in rotations {
                    for rank in 0..n-1 {
                        assert_eq!(plan.victim(thief,rank,rotation),Some(expected(&groups,rank,rotation)));
                        assert_eq!(plan.global_victim(thief,rank,rotation),Some(expected(&global,rank,rotation)));
                        checks += 2;
                    }
                    assert_eq!(plan.victim(thief,n-1,rotation),None);
                    assert_eq!(plan.global_victim(thief,n-1,rotation),None);
                    assert_eq!(plan.victim(n,0,rotation),None);
                    assert_eq!(plan.global_victim(n,0,rotation),None);
                    checks += 4;
                }
            }
        }
    }
    assert_eq!(checks, 15704064);
    println!("CARRIER_TOPOLOGY_ACTUAL_PASS checks={checks}");
}
