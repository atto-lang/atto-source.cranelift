//! Bounded host lifetime solver. No parser, MIR, or guest admission authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionError {
    InvalidInput,
    Infeasible,
    NonConvergent,
}

/// (longer, shorter): the shorter region must be contained in the longer.
/// The least solution contains only required points reachable via outlives edges.
pub fn solve(
    points: u32,
    required: &[u64],
    allowed: &[u64],
    edges: &[(usize, usize)],
) -> Result<Vec<u64>, RegionError> {
    let n = required.len();
    if !(1..=64).contains(&points)
        || !(1..=64).contains(&n)
        || allowed.len() != n
        || edges.len() > 4096
    {
        return Err(RegionError::InvalidInput);
    }
    let mask = u64::MAX >> (64 - points);
    if required.iter().chain(allowed).any(|x| x & !mask != 0)
        || edges.iter().any(|&(a, b)| a >= n || b >= n)
    {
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
                if next & !allowed[a] != 0 {
                    return Err(RegionError::Infeasible);
                }
                regions[a] = next;
                changed = true;
            }
        }
        if !changed {
            return Ok(regions);
        }
    }
    Err(RegionError::NonConvergent)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sub(a: u64, b: u64) -> bool {
        a & b == a
    }
    #[test]
    fn exhaustive_assignment_oracle() {
        let pairs = [(0, 1), (0, 2), (1, 0), (1, 2), (2, 0), (2, 1)];
        let masks: Vec<[u64; 3]> = (0..64)
            .map(|i| [i & 3, (i >> 2) & 3, (i >> 4) & 3])
            .collect();
        let (mut cases, mut feasible, mut assignments) = (0, 0, 0);
        for g in 0..64 {
            let edges: Vec<_> = pairs
                .iter()
                .enumerate()
                .filter(|(i, _)| g & (1 << i) != 0)
                .map(|(_, e)| *e)
                .collect();
            let candidates: Vec<_> = masks
                .iter()
                .filter(|a| edges.iter().all(|&(x, y)| sub(a[y], a[x])))
                .collect();
            for r in &masks {
                for u in &masks {
                    let mut least: Option<[u64; 3]> = None;
                    for a in &candidates {
                        assignments += 1;
                        if (0..3).all(|i| sub(r[i], a[i]) && sub(a[i], u[i])) {
                            least = Some(match least {
                                None => **a,
                                Some(v) => [v[0] & a[0], v[1] & a[1], v[2] & a[2]],
                            });
                        }
                    }
                    let expected = least.map(|x| x.to_vec()).ok_or(RegionError::Infeasible);
                    assert_eq!(solve(2, r, u, &edges), expected);
                    cases += 1;
                    feasible += usize::from(least.is_some());
                }
            }
        }
        assert_eq!(
            (cases, feasible, cases - feasible, assignments),
            (262144, 23094, 239050, 3702784)
        );
        println!(
            "cases={cases} feasible={feasible} rejected={} assignments={assignments}",
            cases - feasible
        );
    }
    #[test]
    fn full_width_cycle_and_malformed() {
        let mut r = [0; 64];
        let mut u = [u64::MAX; 64];
        r[63] = 1 << 63;
        let mut e: Vec<_> = (0..63).map(|i| (i, i + 1)).collect();
        assert_eq!(solve(64, &r, &u, &e), Ok(vec![1 << 63; 64]));
        e.push((63, 0));
        assert_eq!(solve(64, &r, &u, &e), Ok(vec![1 << 63; 64]));
        u[0] = 0;
        assert_eq!(solve(64, &r, &u, &e), Err(RegionError::Infeasible));
        assert_eq!(r[0], 0);
        for (p, r, u, e) in [
            (0, &[0][..], &[0][..], &[][..]),
            (65, &[0], &[0], &[]),
            (1, &[], &[], &[]),
            (1, &[2], &[3], &[]),
            (1, &[1], &[0], &[(0, 1)]),
        ] {
            assert_eq!(solve(p, r, u, e), Err(RegionError::InvalidInput));
        }
        assert_eq!(
            solve(1, &[0; 65], &[1; 65], &[]),
            Err(RegionError::InvalidInput)
        );
        assert_eq!(
            solve(1, &[0], &[1], &[(0, 0); 4097]),
            Err(RegionError::InvalidInput)
        );
    }
    #[test]
    fn full_width_reachability_oracle() {
        let mut seed = 0x37b3_9d17_d21c_34b1u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for trial in 0..512 {
            let n = 1 + trial % 64;
            let r: Vec<_> = (0..n).map(|_| next()).collect();
            let mut reach: Vec<u64> = (0..n).map(|i| 1u64 << i).collect();
            let mut edges = Vec::new();
            for (i, row) in reach.iter_mut().enumerate() {
                for j in 0..n {
                    if next() % 7 == 0 {
                        *row |= 1u64 << j;
                        edges.push((i, j));
                    }
                }
            }
            for k in 0..n {
                for i in 0..n {
                    if reach[i] & (1u64 << k) != 0 {
                        reach[i] |= reach[k];
                    }
                }
            }
            let expected: Vec<_> = reach
                .iter()
                .map(|bits| {
                    r.iter()
                        .enumerate()
                        .filter(|(j, _)| bits & (1u64 << j) != 0)
                        .fold(0, |a, (_, b)| a | b)
                })
                .collect();
            assert_eq!(solve(64, &r, &expected, &edges), Ok(expected.clone()));
            let mut upper = expected.clone();
            if let Some(i) = upper.iter().position(|x| *x != 0) {
                upper[i] &= upper[i] - 1;
                assert_eq!(solve(64, &r, &upper, &edges), Err(RegionError::Infeasible));
            }
            edges.reverse();
            assert_eq!(solve(64, &r, &expected, &edges), Ok(expected));
        }
        println!(
            "512 seeded full-width reachability systems; reversed edge ordering and upper-bound negative controls"
        );
    }
}

/// Typed signature facts from a trusted body verifier. This API does not
/// establish those facts itself and must not consume raw guest/index metadata.
#[derive(Debug)]
pub struct SharedReturnSignature<'a> {
    pub binders: usize,
    pub input_binders: &'a [usize],
    pub result_binder: usize,
    /// Complete possible original parameter slots, independent of region equality.
    pub result_origins: &'a [usize],
    pub outlives: &'a [(usize, usize)],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputLoanRegion {
    pub required: u64,
    pub allowed: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub struct InstantiatedSharedReturn {
    pub regions: Vec<u64>,
    pub original_parameter_slots: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallLifetimeError {
    Region(RegionError),
    UnprovenOrigin,
}

/// Fresh per-call inference for shared returned loans only. The signature must
/// justify every origin for every substitution; coincident caller masks are
/// never evidence for a missing universal bound. No unique/mutable, static,
/// actor or suspension authority is modeled by this interface.
pub fn instantiate_shared_return(
    points: u32,
    sig: &SharedReturnSignature<'_>,
    inputs: &[InputLoanRegion],
    result_uses: u64,
) -> Result<InstantiatedSharedReturn, CallLifetimeError> {
    let invalid = CallLifetimeError::Region(RegionError::InvalidInput);
    if !(1..=64).contains(&points)
        || !(1..=64).contains(&sig.binders)
        || inputs.is_empty()
        || inputs.len() > 64
        || inputs.len() != sig.input_binders.len()
        || sig.result_binder >= sig.binders
        || sig.result_origins.is_empty()
        || sig.result_origins.len() > inputs.len()
        || sig.outlives.len() > 4096
        || sig.input_binders.iter().any(|&x| x >= sig.binders)
        || sig.result_origins.iter().any(|&x| x >= inputs.len())
        || sig
            .outlives
            .iter()
            .any(|&(a, b)| a >= sig.binders || b >= sig.binders)
    {
        return Err(invalid);
    }
    let mask = u64::MAX >> (64 - points);
    if result_uses & !mask != 0 || inputs.iter().any(|x| (x.required | x.allowed) & !mask != 0) {
        return Err(invalid);
    }
    // Reverse traversal from result: precisely the binders that universally
    // outlive it under declared constraints, independent of caller masks.
    let mut reaches_result = 1u64 << sig.result_binder;
    for _ in 0..sig.binders {
        let prior = reaches_result;
        for &(a, b) in sig.outlives {
            if reaches_result & (1u64 << b) != 0 {
                reaches_result |= 1u64 << a;
            }
        }
        if reaches_result == prior {
            break;
        }
    }
    let mut origins = 0u64;
    for &slot in sig.result_origins {
        let bit = 1u64 << slot;
        if origins & bit != 0 {
            return Err(invalid);
        }
        origins |= bit;
    }
    // Validate the complete origin list before any semantic rejection. An
    // unrelated early slot must not hide a later duplicate malformed slot.
    for &slot in sig.result_origins {
        if reaches_result & (1u64 << sig.input_binders[slot]) == 0 {
            return Err(CallLifetimeError::UnprovenOrigin);
        }
    }
    // A binder shared by multiple input positions must satisfy all of them.
    let mut lower = vec![0; sig.binders];
    let mut upper = vec![mask; sig.binders];
    for (&binder, input) in sig.input_binders.iter().zip(inputs) {
        lower[binder] |= input.required;
        upper[binder] &= input.allowed;
    }
    lower[sig.result_binder] |= result_uses;
    let regions = solve(points, &lower, &upper, sig.outlives).map_err(CallLifetimeError::Region)?;
    Ok(InstantiatedSharedReturn {
        regions,
        original_parameter_slots: origins,
    })
}

#[cfg(test)]
mod call_tests {
    use super::*;
    fn loan(required: u64, allowed: u64) -> InputLoanRegion {
        InputLoanRegion { required, allowed }
    }
    #[test]
    fn same_binder_intersection_and_independent_origin() {
        let same = SharedReturnSignature {
            binders: 1,
            input_binders: &[0, 0],
            result_binder: 0,
            result_origins: &[0, 1],
            outlives: &[],
        };
        let args = [loan(1, 0b1111), loan(1, 0b0011)];
        assert_eq!(
            instantiate_shared_return(4, &same, &args, 0b0010),
            Ok(InstantiatedSharedReturn {
                regions: vec![3],
                original_parameter_slots: 3
            })
        );
        assert_eq!(
            instantiate_shared_return(4, &same, &args, 0b0100),
            Err(CallLifetimeError::Region(RegionError::Infeasible))
        );
        let first = SharedReturnSignature {
            binders: 2,
            input_binders: &[0, 1],
            result_binder: 0,
            result_origins: &[0],
            outlives: &[],
        };
        assert_eq!(
            instantiate_shared_return(4, &first, &args, 0b0100),
            Ok(InstantiatedSharedReturn {
                regions: vec![5, 1],
                original_parameter_slots: 1
            })
        );
        let wrong = SharedReturnSignature {
            result_origins: &[1],
            ..first
        };
        assert_eq!(
            instantiate_shared_return(4, &wrong, &[loan(1, 15), loan(1, 15)], 2),
            Err(CallLifetimeError::UnprovenOrigin)
        );
    }
    #[test]
    fn transitive_bounds_alpha_renaming_and_fresh_calls() {
        let signature = SharedReturnSignature {
            binders: 3,
            input_binders: &[0],
            result_binder: 2,
            result_origins: &[0],
            outlives: &[(0, 1), (1, 2)],
        };
        let renamed = SharedReturnSignature {
            binders: 3,
            input_binders: &[2],
            result_binder: 1,
            result_origins: &[0],
            outlives: &[(2, 0), (0, 1)],
        };
        for point in 0..64 {
            let bit = 1u64 << point;
            let a = instantiate_shared_return(64, &signature, &[loan(bit, bit)], bit).unwrap();
            let b = instantiate_shared_return(64, &renamed, &[loan(bit, bit)], bit).unwrap();
            assert_eq!(a.regions, vec![bit; 3]);
            assert_eq!(a, b);
        }
        let reverse = SharedReturnSignature {
            outlives: &[(2, 1), (1, 0)],
            ..signature
        };
        assert_eq!(
            instantiate_shared_return(4, &reverse, &[loan(1, 15)], 2),
            Err(CallLifetimeError::UnprovenOrigin)
        );
    }
    #[test]
    fn malformed_and_unsupported_origin_facts_fail_closed() {
        let sig = SharedReturnSignature {
            binders: 1,
            input_binders: &[0, 0],
            result_binder: 0,
            result_origins: &[1, 1],
            outlives: &[],
        };
        let args = [loan(1, 1), loan(1, 1)];
        assert_eq!(
            instantiate_shared_return(1, &sig, &args, 1),
            Err(CallLifetimeError::Region(RegionError::InvalidInput))
        );
        let sig = SharedReturnSignature {
            result_origins: &[],
            ..sig
        };
        assert_eq!(
            instantiate_shared_return(1, &sig, &args, 1),
            Err(CallLifetimeError::Region(RegionError::InvalidInput))
        );
        let sig = SharedReturnSignature {
            result_origins: &[0],
            ..sig
        };
        assert_eq!(
            instantiate_shared_return(1, &sig, &args, 2),
            Err(CallLifetimeError::Region(RegionError::InvalidInput))
        );
    }
}

#[cfg(test)]
mod malformed_precedence_tests {
    use super::*;
    #[test]
    fn duplicate_after_unproven_origin_is_always_invalid() {
        let inputs = [InputLoanRegion {
            required: 0,
            allowed: 1,
        }; 2];
        for origins in [&[0usize, 0][..], &[1usize, 1][..]] {
            let sig = SharedReturnSignature {
                binders: 2,
                input_binders: &[1, 1],
                result_binder: 0,
                result_origins: origins,
                outlives: &[],
            };
            assert_eq!(
                instantiate_shared_return(1, &sig, &inputs, 0),
                Err(CallLifetimeError::Region(RegionError::InvalidInput))
            );
        }
    }
}
