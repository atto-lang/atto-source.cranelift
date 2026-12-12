//! Internal effect closure over already-resolved callable IDs. No source
//! spelling recognition, guest admission, or continuation codegen here.
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParkingEffects {
    pub explicit_suspend: bool,
    pub runtime_park: bool,
    pub unresolved: bool,
}
impl ParkingEffects {
    pub fn requires_resumable_frame(self) -> bool {
        self.explicit_suspend || self.runtime_park || self.unresolved
    }
    pub fn requires_suspend_annotation(self) -> bool {
        self.explicit_suspend
    }
    pub fn safe_with_exclusive_loan(self) -> bool {
        !self.requires_resumable_frame()
    }
    fn union(self, other: Self) -> Self {
        Self {
            explicit_suspend: self.explicit_suspend || other.explicit_suspend,
            runtime_park: self.runtime_park || other.runtime_park,
            unresolved: self.unresolved || other.unresolved,
        }
    }
}

/// None denotes an unresolved/foreign/dynamic call; never proves nonparking.
/// The frontend is responsible for producing real resolved IDs, not names.
pub struct CallableParking {
    pub direct: ParkingEffects,
    pub calls: Vec<Option<usize>>,
}

pub fn infer_parking(nodes: &[CallableParking]) -> Result<Vec<ParkingEffects>, &'static str> {
    if nodes.len() > 1024 {
        return Err("parking graph callable budget exceeded");
    }
    let mut edges = 0usize;
    for node in nodes {
        if node.calls.len() > 1024 || node.calls.len() > 16384 - edges {
            return Err("parking graph edge budget exceeded");
        }
        edges += node.calls.len();
    }
    let mut reverse = vec![Vec::new(); nodes.len()];
    let mut effects: Vec<_> = nodes.iter().map(|n| n.direct).collect();
    for (caller, node) in nodes.iter().enumerate() {
        for target in &node.calls {
            match *target {
                Some(callee) if callee < nodes.len() => reverse[callee].push(caller),
                Some(_) => return Err("invalid resolved parking graph target"),
                None => effects[caller].unresolved = true,
            }
        }
    }
    // Monotonic 3-bit lattice: each row changes at most three times.
    let mut queue: VecDeque<_> = (0..nodes.len()).collect();
    let mut enqueued = vec![true; nodes.len()];
    while let Some(callee) = queue.pop_front() {
        enqueued[callee] = false;
        for &caller in &reverse[callee] {
            let next = effects[caller].union(effects[callee]);
            if next != effects[caller] {
                effects[caller] = next;
                if !enqueued[caller] {
                    queue.push_back(caller);
                    enqueued[caller] = true;
                }
            }
        }
    }
    Ok(effects)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn node(direct: ParkingEffects, calls: Vec<Option<usize>>) -> CallableParking {
        CallableParking { direct, calls }
    }
    #[test]
    fn runtime_parking_propagates_through_recursive_callers_without_annotation() {
        let empty = ParkingEffects::default();
        let park = ParkingEffects {
            runtime_park: true,
            ..empty
        };
        let rows = infer_parking(&[
            node(empty, vec![Some(1)]),
            node(empty, vec![Some(0), Some(2)]),
            node(park, vec![]),
            node(empty, vec![]),
        ])
        .unwrap();
        for row in &rows[..3] {
            assert!(row.requires_resumable_frame());
            assert!(!row.requires_suspend_annotation());
            assert!(!row.safe_with_exclusive_loan());
        }
        assert!(rows[3].safe_with_exclusive_loan());
    }
    #[test]
    fn explicit_and_unresolved_are_not_laundered() {
        let empty = ParkingEffects::default();
        let rows = infer_parking(&[
            node(
                ParkingEffects {
                    explicit_suspend: true,
                    ..empty
                },
                vec![],
            ),
            node(
                ParkingEffects {
                    runtime_park: true,
                    ..empty
                },
                vec![Some(0)],
            ),
            node(empty, vec![None]),
            node(empty, vec![Some(2)]),
        ])
        .unwrap();
        assert!(rows[1].explicit_suspend && rows[1].runtime_park);
        assert!(rows[1].requires_suspend_annotation());
        assert!(rows[3].unresolved);
        assert!(!rows[3].safe_with_exclusive_loan());
        assert!(!rows[3].requires_suspend_annotation());
    }
    #[test]
    fn rejects_invalid_ids_and_graph_budgets() {
        let empty = ParkingEffects::default();
        assert!(infer_parking(&[node(empty, vec![Some(1)])]).is_err());
        assert!(infer_parking(&[node(empty, vec![None; 1025])]).is_err());
        let too_many: Vec<_> = (0..1025).map(|_| node(empty, vec![])).collect();
        assert!(infer_parking(&too_many).is_err());
        let too_wide: Vec<_> = (0..17).map(|_| node(empty, vec![None; 1024])).collect();
        assert!(infer_parking(&too_wide).is_err());
    }
    #[test]
    fn differential_reachability_oracle_and_exact_budget() {
        fn next(state: &mut u64) -> usize {
            *state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            (*state >> 32) as usize
        }
        let mut seed = 1127u64;
        for _ in 0..256 {
            let n = 1 + next(&mut seed) % 48;
            let nodes: Vec<_> = (0..n)
                .map(|_| {
                    let bits = next(&mut seed) % 16;
                    let direct = ParkingEffects {
                        explicit_suspend: bits == 1,
                        runtime_park: bits == 2,
                        unresolved: bits == 3,
                    };
                    let calls = (0..next(&mut seed) % 8)
                        .map(|_| {
                            let target = next(&mut seed) % (n + 3);
                            if target < n { Some(target) } else { None }
                        })
                        .collect();
                    node(direct, calls)
                })
                .collect();
            let actual = infer_parking(&nodes).unwrap();
            for (root, effect) in actual.iter().enumerate() {
                let mut expected = ParkingEffects::default();
                let mut seen = vec![false; n];
                let mut pending = vec![root];
                while let Some(i) = pending.pop() {
                    if seen[i] {
                        continue;
                    }
                    seen[i] = true;
                    expected.explicit_suspend |= nodes[i].direct.explicit_suspend;
                    expected.runtime_park |= nodes[i].direct.runtime_park;
                    expected.unresolved |= nodes[i].direct.unresolved;
                    for target in &nodes[i].calls {
                        if let Some(t) = target {
                            pending.push(*t);
                        } else {
                            expected.unresolved = true;
                        }
                    }
                }
                assert_eq!(*effect, expected);
                assert_eq!(
                    effect.requires_suspend_annotation(),
                    expected.explicit_suspend
                );
            }
        }
        let empty = ParkingEffects::default();
        let park = ParkingEffects {
            runtime_park: true,
            ..empty
        };
        let cycle: Vec<_> = (0..1024)
            .map(|i| {
                node(
                    if i == 1023 { park } else { empty },
                    vec![Some((i + 1) % 1024); 16],
                )
            })
            .collect();
        assert!(infer_parking(&cycle).unwrap().iter().all(|r| *r == park));
    }

    #[test]
    fn all_effect_pairs_and_full_capacity_are_exact() {
        fn mask(bits: u8) -> ParkingEffects {
            ParkingEffects {
                explicit_suspend: bits & 1 != 0,
                runtime_park: bits & 2 != 0,
                unresolved: bits & 4 != 0,
            }
        }
        assert!(infer_parking(&[]).unwrap().is_empty());
        for left in 0..8 {
            for right in 0..8 {
                let rows = infer_parking(&[
                    node(mask(left), vec![Some(1)]),
                    node(mask(right), vec![]),
                    node(mask(0), vec![]),
                ])
                .unwrap();
                assert_eq!(rows, vec![mask(left | right), mask(right), mask(0)]);
                assert_eq!(
                    rows[0].requires_suspend_annotation(),
                    (left | right) & 1 != 0
                );
                assert_eq!(rows[0].safe_with_exclusive_loan(), left | right == 0);
            }
        }
        let mut ring: Vec<_> = (0..1024)
            .map(|i| {
                node(
                    if i == 1023 { mask(7) } else { mask(0) },
                    vec![Some((i + 1) % 1024); 16],
                )
            })
            .collect();
        assert_eq!(infer_parking(&ring).unwrap(), vec![mask(7); 1024]);
        ring[0].calls.push(Some(1));
        assert_eq!(
            infer_parking(&ring).unwrap_err(),
            "parking graph edge budget exceeded"
        );
    }
    #[test]
    fn exhaustive_three_callable_graphs_match_independent_transitive_closure() {
        fn mask(bits: usize) -> ParkingEffects {
            ParkingEffects {
                explicit_suspend: bits & 1 != 0,
                runtime_park: bits & 2 != 0,
                unresolved: bits & 4 != 0,
            }
        }
        let mut checked = 0;
        let mut one_hop_counterexamples = 0;
        for graph in 0usize..512 {
            let mut reachable = [[false; 3]; 3];
            let mut nodes: Vec<_> = (0..3)
                .map(|i| {
                    let calls = (0..3)
                        .filter(|&j| graph & (1 << (3 * i + j)) != 0)
                        .map(Some)
                        .collect();
                    node(mask(0), calls)
                })
                .collect();
            for (i, row) in reachable.iter_mut().enumerate() {
                for (j, entry) in row.iter_mut().enumerate() {
                    *entry = i == j || graph & (1 << (3 * i + j)) != 0;
                }
            }
            // Independent Floyd-Warshall reachability, not the production worklist.
            for k in 0..3 {
                let via = reachable[k];
                for row in &mut reachable {
                    if row[k] {
                        for (entry, &through) in row.iter_mut().zip(&via) {
                            *entry |= through;
                        }
                    }
                }
            }
            for labels in 0usize..512 {
                let local = [labels & 7, (labels >> 3) & 7, (labels >> 6) & 7];
                for (n, &bits) in nodes.iter_mut().zip(&local) {
                    n.direct = mask(bits);
                }
                let actual = infer_parking(&nodes).unwrap();
                for (i, row) in reachable.iter().enumerate() {
                    let mut expected = 0;
                    let mut one_hop = local[i];
                    for (j, &bits) in local.iter().enumerate() {
                        if row[j] {
                            expected |= bits;
                        }
                        if graph & (1 << (3 * i + j)) != 0 {
                            one_hop |= bits;
                        }
                    }
                    assert_eq!(
                        actual[i],
                        mask(expected),
                        "graph={graph} labels={labels} root={i}"
                    );
                    assert_eq!(actual[i].requires_resumable_frame(), expected != 0);
                    assert_eq!(actual[i].requires_suspend_annotation(), expected & 1 != 0);
                    assert_eq!(actual[i].safe_with_exclusive_loan(), expected == 0);
                    one_hop_counterexamples += usize::from(one_hop != expected);
                    checked += 1;
                }
            }
            // Also exercise actual unresolved calls rather than only direct flags.
            for external in 0usize..8 {
                for (i, n) in nodes.iter_mut().enumerate() {
                    n.direct = mask(0);
                    n.calls.retain(Option::is_some);
                    if external & (1 << i) != 0 {
                        n.calls.push(None);
                    }
                }
                let actual = infer_parking(&nodes).unwrap();
                for (i, row) in reachable.iter().enumerate() {
                    let unresolved = row
                        .iter()
                        .enumerate()
                        .any(|(j, &reached)| reached && external & (1 << j) != 0);
                    assert_eq!(actual[i], mask(if unresolved { 4 } else { 0 }));
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 798_720);
        assert!(
            one_hop_counterexamples > 0,
            "oracle must reject one-hop inference"
        );
    }

    #[test]
    fn exhaustive_four_callable_dags_match_independent_transitive_closure() {
        fn mask(bits: usize) -> ParkingEffects {
            ParkingEffects {
                explicit_suspend: bits & 1 != 0,
                runtime_park: bits & 2 != 0,
                unresolved: bits & 4 != 0,
            }
        }

        let mut checked = 0usize;
        let mut one_hop_counterexamples = 0usize;
        // Six possible forward edges in a four-node DAG, enumerated exhaustively.
        for graph in 0usize..64 {
            let mut reachable = [[false; 4]; 4];
            let mut nodes: Vec<_> = (0..4)
                .map(|i| {
                    let mut calls = Vec::new();
                    let mut edge = 0usize;
                    for from in 0..4 {
                        for to in (from + 1)..4 {
                            if graph & (1 << edge) != 0 && from == i {
                                calls.push(Some(to));
                            }
                            edge += 1;
                        }
                    }
                    node(mask(0), calls)
                })
                .collect();

            for (i, row) in reachable.iter_mut().enumerate() {
                row[i] = true;
            }
            let mut edge = 0usize;
            for (from, row) in reachable.iter_mut().enumerate() {
                for cell in row.iter_mut().skip(from + 1) {
                    if graph & (1 << edge) != 0 {
                        *cell = true;
                    }
                    edge += 1;
                }
            }

            // Independent Floyd-Warshall closure; deliberately unlike the worklist.
            for k in 0..4 {
                let via = reachable[k];
                for row in &mut reachable {
                    if row[k] {
                        for (entry, &through) in row.iter_mut().zip(&via) {
                            *entry |= through;
                        }
                    }
                }
            }

            for labels in 0usize..4096 {
                let local = [
                    labels & 7,
                    (labels >> 3) & 7,
                    (labels >> 6) & 7,
                    (labels >> 9) & 7,
                ];
                for (n, &bits) in nodes.iter_mut().zip(&local) {
                    n.direct = mask(bits);
                }
                let actual = infer_parking(&nodes).unwrap();
                for (i, row) in reachable.iter().enumerate() {
                    let mut expected = 0usize;
                    let mut one_hop = local[i];
                    for (j, &bits) in local.iter().enumerate() {
                        if row[j] {
                            expected |= bits;
                        }
                        // A one-hop approximation must fail on nontrivial paths.
                        if nodes[i].calls.contains(&Some(j)) {
                            one_hop |= bits;
                        }
                    }
                    assert_eq!(
                        actual[i],
                        mask(expected),
                        "four-node DAG graph={graph} labels={labels} root={i}"
                    );
                    assert_eq!(actual[i].requires_resumable_frame(), expected != 0);
                    assert_eq!(actual[i].requires_suspend_annotation(), expected & 1 != 0);
                    assert_eq!(actual[i].safe_with_exclusive_loan(), expected == 0);
                    one_hop_counterexamples += usize::from(one_hop != expected);
                    checked += 1;
                }
            }

            // Exercise all 16 placements of unresolved/foreign calls.
            for external in 0usize..16 {
                for (i, n) in nodes.iter_mut().enumerate() {
                    n.direct = mask(0);
                    n.calls.retain(Option::is_some);
                    if external & (1 << i) != 0 {
                        n.calls.push(None);
                    }
                }
                let actual = infer_parking(&nodes).unwrap();
                for (i, row) in reachable.iter().enumerate() {
                    let unresolved = row
                        .iter()
                        .enumerate()
                        .any(|(j, &reached)| reached && external & (1 << j) != 0);
                    assert_eq!(actual[i], mask(if unresolved { 4 } else { 0 }));
                    checked += 1;
                }
            }
        }

        assert_eq!(checked, 1_052_672);
        assert!(
            one_hop_counterexamples > 0,
            "four-node oracle must reject one-hop inference"
        );
    }

    #[test]
    fn exhaustive_mixed_direct_and_external_effects() {
        let mut checked = 0usize;
        let mut dropped_external_counterexamples = 0usize;
        for graph in 0usize..512 {
            let mut reachable = [0usize; 3];
            for (i, row) in reachable.iter_mut().enumerate() {
                *row = (1 << i) | ((graph >> (3 * i)) & 7);
            }
            for k in 0..3 {
                let via = reachable[k];
                for row in &mut reachable {
                    if *row & (1 << k) != 0 {
                        *row |= via;
                    }
                }
            }
            let mut nodes: Vec<_> = (0..3)
                .map(|i| {
                    let calls = (0..3)
                        .filter(|&j| graph & (1 << (3 * i + j)) != 0)
                        .map(Some)
                        .collect();
                    node(ParkingEffects::default(), calls)
                })
                .collect();
            for labels in 0usize..64 {
                for external in 0usize..8 {
                    let mut local = [0usize; 3];
                    for (i, n) in nodes.iter_mut().enumerate() {
                        let bits = (labels >> (2 * i)) & 3;
                        n.direct = ParkingEffects {
                            explicit_suspend: bits & 1 != 0,
                            runtime_park: bits & 2 != 0,
                            unresolved: false,
                        };
                        n.calls.retain(Option::is_some);
                        let unresolved = external & (1 << i) != 0;
                        if unresolved {
                            n.calls.push(None);
                        }
                        local[i] = bits | (usize::from(unresolved) << 2);
                    }
                    let actual = infer_parking(&nodes).unwrap();
                    for (i, &row) in reachable.iter().enumerate() {
                        let mut expected = 0usize;
                        for (j, &bits) in local.iter().enumerate() {
                            if row & (1 << j) != 0 {
                                expected |= bits;
                            }
                        }
                        assert_eq!(actual[i].explicit_suspend, expected & 1 != 0);
                        assert_eq!(actual[i].runtime_park, expected & 2 != 0);
                        assert_eq!(actual[i].unresolved, expected & 4 != 0);
                        assert_eq!(actual[i].requires_resumable_frame(), expected != 0);
                        assert_eq!(
                            actual[i].requires_suspend_annotation(),
                            expected & 1 != 0
                        );
                        assert_eq!(actual[i].safe_with_exclusive_loan(), expected == 0);
                        // Mutation control: dropping unresolved calls must be observable.
                        dropped_external_counterexamples += usize::from(expected & 4 != 0);
                        checked += 1;
                    }
                }
            }
        }
        assert_eq!(checked, 786_432);
        assert_eq!(dropped_external_counterexamples, 589_824);
    }
}
