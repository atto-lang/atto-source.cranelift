//! Experimental compiler-internal delegation certificate contract.
//! A terminal has rank zero; every sibling edge decreases rank by exactly one.
//! The caller must separately authenticate nominal owner and exact signature,
//! prove terminal initialization, and preserve argument evaluation during lowering.

pub const MAX_CONSTRUCTORS: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RankError {
    Size,
    Edge,
    Cycle,
    Rank,
}

/// Independent linear validator. None means a non-delegating terminal.
pub fn validate(edges: &[Option<usize>], ranks: &[u8]) -> Result<(), RankError> {
    let n = edges.len();
    if n == 0 || n > MAX_CONSTRUCTORS || ranks.len() != n {
        return Err(RankError::Size);
    }
    for (i, edge) in edges.iter().enumerate() {
        let rank = usize::from(ranks[i]);
        if rank >= n {
            return Err(RankError::Rank);
        }
        match *edge {
            None if rank != 0 => return Err(RankError::Rank),
            None => {}
            Some(j) => {
                let target = ranks.get(j).ok_or(RankError::Edge)?;
                if rank != usize::from(*target) + 1 {
                    return Err(RankError::Rank);
                }
            }
        }
    }
    Ok(())
}

/// Generate exact distance-to-terminal ranks with a bounded iterative walk.
/// O(n^2) time and O(n) storage, with n <= 64. No recursion or wraparound.
pub fn certify(edges: &[Option<usize>]) -> Result<Vec<u8>, RankError> {
    let n = edges.len();
    if n == 0 || n > MAX_CONSTRUCTORS {
        return Err(RankError::Size);
    }
    if edges.iter().flatten().any(|&j| j >= n) {
        return Err(RankError::Edge);
    }
    let mut ranks = Vec::with_capacity(n);
    for start in 0..n {
        let mut current = start;
        let mut distance = 0usize;
        while let Some(next) = edges[current] {
            distance += 1;
            if distance >= n {
                return Err(RankError::Cycle);
            }
            current = next;
        }
        ranks.push(distance as u8);
    }
    validate(edges, &ranks)?;
    Ok(ranks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_small_graphs_and_corrupted_certificates() {
        let (mut accepted, mut rejected, mut mutated) = (0, 0, 0);
        for n in 1usize..=4 {
            for mut mask in 0..(n + 1).pow(n as u32) {
                let edges: Vec<_> = (0..n)
                    .map(|_| {
                        let digit = mask % (n + 1);
                        mask /= n + 1;
                        digit.checked_sub(1)
                    })
                    .collect();
                // Independent oracle: repeatedly remove terminals from the graph.
                let mut oracle = vec![None; n];
                for _ in 0..n {
                    for i in 0..n {
                        if oracle[i].is_some() {
                            continue;
                        }
                        match edges[i] {
                            None => oracle[i] = Some(0u8),
                            Some(j) => {
                                if let Some(r) = oracle[j] {
                                    oracle[i] = Some(r + 1);
                                }
                            }
                        }
                    }
                }
                match oracle.into_iter().collect::<Option<Vec<_>>>() {
                    Some(expected) => {
                        let ranks = certify(&edges).expect("acyclic graph");
                        assert_eq!(ranks, expected);
                        assert_eq!(validate(&edges, &ranks), Ok(()));
                        accepted += 1;
                        for i in 0..n {
                            let mut bad = ranks.clone();
                            bad[i] = if n == 1 { 1 } else { (bad[i] + 1) % n as u8 };
                            assert!(validate(&edges, &bad).is_err());
                            mutated += 1;
                        }
                    }
                    None => {
                        assert_eq!(certify(&edges), Err(RankError::Cycle));
                        rejected += 1;
                    }
                }
            }
        }
        assert_eq!((accepted, rejected, mutated), (145, 555, 555));
    }

    #[test]
    fn every_small_rank_vector_matches_independent_distance_oracle() {
        for n in 1usize..=4 {
            for mut graph in 0..(n + 1).pow(n as u32) {
                let edges: Vec<_> = (0..n)
                    .map(|_| {
                        let digit = graph % (n + 1);
                        graph /= n + 1;
                        digit.checked_sub(1)
                    })
                    .collect();
                let expected: Option<Vec<u8>> = (0..n)
                    .map(|start| {
                        let mut current = start;
                        for distance in 0..n {
                            match edges[current] {
                                None => return Some(distance as u8),
                                Some(next) => current = next,
                            }
                        }
                        None
                    })
                    .collect();
                for mut encoded in 0..n.pow(n as u32) {
                    let ranks: Vec<_> = (0..n)
                        .map(|_| {
                            let rank = (encoded % n) as u8;
                            encoded /= n;
                            rank
                        })
                        .collect();
                    assert_eq!(
                        validate(&edges, &ranks).is_ok(),
                        expected.as_ref() == Some(&ranks)
                    );
                }
            }
        }
    }

    #[test]
    fn chains_and_bounds() {
        for n in 1..=MAX_CONSTRUCTORS {
            let edges: Vec<_> = (0..n).map(|i| i.checked_sub(1)).collect();
            let expected: Vec<_> = (0..n).map(|i| i as u8).collect();
            assert_eq!(certify(&edges), Ok(expected));
        }
        assert_eq!(certify(&[]), Err(RankError::Size));
        assert_eq!(certify(&[None; MAX_CONSTRUCTORS + 1]), Err(RankError::Size));
        assert_eq!(certify(&[Some(1)]), Err(RankError::Edge));
        assert_eq!(certify(&[Some(0)]), Err(RankError::Cycle));
        assert_eq!(validate(&[None], &[]), Err(RankError::Size));
        assert_eq!(validate(&[None], &[1]), Err(RankError::Rank));
        assert_eq!(validate(&[None, Some(0)], &[0, 0]), Err(RankError::Rank));
        assert_eq!(validate(&[Some(2)], &[0]), Err(RankError::Edge));
    }
}
