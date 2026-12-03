//! Bounded host lifetime solver. No parser, MIR, or guest admission authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionError {
    InvalidInput,
    Infeasible,
    NonConvergent,
}

/// (longer, shorter): the shorter region must be contained in the longer.
/// The least solution contains only required points reachable via outlives edges.
pub fn solve(points: u32, required: &[u64], allowed: &[u64], edges: &[(usize, usize)])
    -> Result<Vec<u64>, RegionError>
{
    let n = required.len();
    if !(1..=64).contains(&points) || !(1..=64).contains(&n)
        || allowed.len() != n || edges.len() > 4096 {
        return Err(RegionError::InvalidInput);
    }
    let mask = u64::MAX >> (64 - points);
    if required.iter().chain(allowed).any(|x| x & !mask != 0)
        || edges.iter().any(|&(a, b)| a >= n || b >= n) {
        return Err(RegionError::InvalidInput);
    }
    let mut regions = required.to_vec();
    if regions.iter().zip(allowed).any(|(r, u)| r & !u != 0) {
        return Err(RegionError::Infeasible);
    }
    for _ in 0..n {
        let mut changed = false;
        for &(a, b) in edges {
            let next = regions[a] | regions[b];
            if next != regions[a] {
                if next & !allowed[a] != 0 { return Err(RegionError::Infeasible); }
                regions[a] = next;
                changed = true;
            }
        }
        if !changed { return Ok(regions); }
    }
    Err(RegionError::NonConvergent)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sub(a: u64, b: u64) -> bool { a & b == a }
    #[test]
    fn exhaustive_assignment_oracle() {
        let pairs = [(0,1),(0,2),(1,0),(1,2),(2,0),(2,1)];
        let masks: Vec<[u64;3]> = (0..64).map(|i| [i&3,(i>>2)&3,(i>>4)&3]).collect();
        let (mut cases,mut feasible,mut assignments) = (0,0,0);
        for g in 0..64 {
            let edges: Vec<_> = pairs.iter().enumerate().filter(|(i,_)| g & (1<<i)!=0).map(|(_,e)| *e).collect();
            let candidates: Vec<_> = masks.iter().filter(|a| edges.iter().all(|&(x,y)|sub(a[y],a[x]))).collect();
            for r in &masks {
                for u in &masks {
                    let mut least: Option<[u64;3]> = None;
                    for a in &candidates {
                        assignments += 1;
                        if (0..3).all(|i| sub(r[i],a[i]) && sub(a[i],u[i])) {
                            least = Some(match least { None => **a, Some(v) => [v[0]&a[0],v[1]&a[1],v[2]&a[2]] });
                        }
                    }
                    let expected = least.map(|x|x.to_vec()).ok_or(RegionError::Infeasible);
                    assert_eq!(solve(2,r,u,&edges),expected);
                    cases += 1;
                    feasible += usize::from(least.is_some());
                }
            }
        }
        assert_eq!((cases,feasible,cases-feasible,assignments),(262144,23094,239050,3702784));
        println!("cases={cases} feasible={feasible} rejected={} assignments={assignments}",cases-feasible);
    }
    #[test]
    fn full_width_cycle_and_malformed() {
        let mut r=[0;64]; let mut u=[u64::MAX;64]; r[63]=1<<63;
        let mut e:Vec<_>=(0..63).map(|i|(i,i+1)).collect();
        assert_eq!(solve(64,&r,&u,&e),Ok(vec![1<<63;64]));
        e.push((63,0));
        assert_eq!(solve(64,&r,&u,&e),Ok(vec![1<<63;64]));
        u[0]=0;
        assert_eq!(solve(64,&r,&u,&e),Err(RegionError::Infeasible));
        assert_eq!(r[0],0);
        for (p,r,u,e) in [(0,&[0][..],&[0][..],&[][..]),(65,&[0],&[0],&[]),(1,&[],&[],&[]),(1,&[2],&[3],&[]),(1,&[1],&[0],&[(0,1)])] {
            assert_eq!(solve(p,r,u,e),Err(RegionError::InvalidInput));
        }
        assert_eq!(solve(1,&[0;65],&[1;65],&[]),Err(RegionError::InvalidInput));
        assert_eq!(solve(1,&[0],&[1],&[(0,0);4097]),Err(RegionError::InvalidInput));
    }
    #[test]
    fn full_width_reachability_oracle() {
        let mut seed=0x37b3_9d17_d21c_34b1u64;
        let mut next=|| {seed^=seed<<13;seed^=seed>>7;seed^=seed<<17;seed};
        for trial in 0..512 {
            let n=1+trial%64;
            let r:Vec<_>=(0..n).map(|_|next()).collect();
            let mut reach:Vec<u64>=(0..n).map(|i|1u64<<i).collect();
            let mut edges=Vec::new();
            for (i,row) in reach.iter_mut().enumerate() {
                for j in 0..n {
                    if next()%7==0 { *row|=1u64<<j; edges.push((i,j)); }
                }
            }
            for k in 0..n { for i in 0..n { if reach[i]&(1u64<<k)!=0 {reach[i]|=reach[k];} } }
            let expected:Vec<_>=reach.iter().map(|bits|r.iter().enumerate().filter(|(j,_)|bits&(1u64<<j)!=0).fold(0,|a,(_,b)|a|b)).collect();
            assert_eq!(solve(64,&r,&expected,&edges),Ok(expected.clone()));
            let mut upper=expected.clone();
            if let Some(i)=upper.iter().position(|x|*x!=0) {
                upper[i]&=upper[i]-1;
                assert_eq!(solve(64,&r,&upper,&edges),Err(RegionError::Infeasible));
            }
            edges.reverse();
            assert_eq!(solve(64,&r,&expected,&edges),Ok(expected));
        }
        println!("512 seeded full-width reachability systems; reversed edge ordering and upper-bound negative controls");
    }
}
