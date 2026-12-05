// Standalone weighted checkpoint reference. Not wired into guest lowering.
#[derive(Clone)]
struct Block { cost: u64, cut: bool, next: Vec<usize> }
fn certificate(blocks: &[Block], budget: u64) -> Option<Vec<u64>> {
    let n = blocks.len();
    if n == 0 || n > 4096 || budget == 0 { return None; }
    let mut indegree = vec![0usize; n];
    let mut rank = vec![0u64; n];
    let mut edges = 0usize;
    for b in blocks {
        if b.cost == 0 || b.cost > budget { return None; }
        for &w in &b.next {
            edges += 1;
            if w >= n || edges > 65536 { return None; }
            if !b.cut { indegree[w] += 1; }
        }
    }
    let mut ready: Vec<usize> = (0..n).filter(|&v| indegree[v] == 0).collect();
    let mut i = 0;
    while i < ready.len() {
        let v = ready[i]; i += 1;
        let b = &blocks[v];
        if b.cost > budget - rank[v] { return None; }
        let end = rank[v] + b.cost;
        if !b.cut {
            for &w in &b.next {
                rank[w] = rank[w].max(end);
                indegree[w] -= 1;
                if indegree[w] == 0 { ready.push(w); }
            }
        }
    }
    (ready.len() == n).then_some(rank)
}
fn oracle(blocks: &[Block], budget: u64) -> bool {
    fn visit(blocks: &[Block], budget: u64, v: usize, spent: u64, seen: u32) -> bool {
        if seen & (1 << v) != 0 { return false; }
        let b = &blocks[v];
        let end = spent + b.cost;
        if end > budget { return false; }
        b.cut || b.next.iter().all(|&w| visit(blocks,budget,w,end,seen | (1 << v)))
    }
    (0..blocks.len()).all(|v| visit(blocks,budget,v,0,0))
}
fn block(cost: u64, cut: bool, next: &[usize]) -> Block {
    Block { cost, cut, next: next.to_vec() }
}
fn main() {
    let (mut cases, mut accepted) = (0,0);
    for g in 0..512 { for cut in 0..8 { for cost in 0..8 {
        let blocks: Vec<_> = (0..3).map(|v| Block {
            cost: 1 + ((cost >> v) & 1), cut: cut & (1 << v) != 0,
            next: (0..3).filter(|&w| g & (1 << (3*v+w)) != 0).collect()
        }).collect();
        for budget in 1..=6 {
            let result = certificate(&blocks,budget);
            assert_eq!(result.is_some(),oracle(&blocks,budget));
            if let Some(rank) = result {
                accepted += 1;
                for (v,b) in blocks.iter().enumerate() {
                    assert!(rank[v]+b.cost <= budget);
                    if !b.cut { for &w in &b.next { assert!(rank[w]>=rank[v]+b.cost); } }
                }
            }
            cases += 1;
        }
    }}}
    assert_eq!(cases,196608);
    assert!(certificate(&[block(1,false,&[0])],6).is_none());
    assert_eq!(certificate(&[block(1,true,&[0])],1),Some(vec![0]));
    assert!(certificate(&[block(2,false,&[1]),block(2,true,&[])],3).is_none());
    assert_eq!(certificate(&[block(2,false,&[1,1]),block(2,true,&[])],4),Some(vec![0,2]));
    assert!(certificate(&[block(1,true,&[1])],3).is_none());
    assert!(certificate(&[block(0,true,&[])],3).is_none());
    assert!(certificate(&[block(1,false,&[])],0).is_none());
    assert!(certificate(&[block(1,false,&[1]),block(1,false,&[1])],6).is_none());
    assert!(certificate(&[block(u64::MAX,false,&[1]),block(1,true,&[])],u64::MAX).is_none());
    println!("WEIGHTED_CERTIFICATE_PASS cases={cases} accepted={accepted} rejected={} controls=9",cases-accepted);
}
