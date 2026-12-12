//! Exhaustive three-callable reference model for transitive reactor effects.
//!
//! This verifies a bounded mathematical model, not the production worklist or
//! parser-to-call-graph refinement. Each effect bit is solved independently:
//! suspension, runtime parking, and unresolved/external effects.

const NODES: usize = 3;
const EFFECTS: [&str; 3] = ["suspend", "runtime-park", "unresolved-external"];

/// Synchronous monotone propagation: callers inherit every effect bit from
/// every callee. A bit in state means that node has the effect.
fn step(edges: u16, state: u8) -> u8 {
    let mut next = state;
    for caller in 0..NODES {
        for callee in 0..NODES {
            let edge = 1u16 << (caller * NODES + callee);
            if edges & edge != 0 && state & (1u8 << callee) != 0 {
                next |= 1u8 << caller;
            }
        }
    }
    next
}

#[test]
fn three_callable_effect_closure_is_fixed_seed_preserving_and_least() {
    let mut configurations = 0usize;
    let mut closed_supersets = 0usize;

    // Every directed graph, including self-edges, cycles and disconnected nodes.
    for edges in 0u16..(1u16 << (NODES * NODES)) {
        // Each effect dimension is independent; test all seed subsets for it.
        for effect_name in EFFECTS {
            for seeds in 0u8..(1u8 << NODES) {
                let after_one = step(edges, seeds);
                let after_two = step(edges, after_one);
                let after_three = step(edges, after_two);

                assert_eq!(
                    after_two, after_three,
                    "{effect_name}: two rounds did not reach a fixed point; edges={edges:09b}, seeds={seeds:03b}"
                );
                assert_eq!(
                    after_two & seeds,
                    seeds,
                    "{effect_name}: closure dropped a direct effect; edges={edges:09b}, seeds={seeds:03b}"
                );

                // Leastness: every closed superset containing the seeds must
                // also contain the computed result.
                for candidate in 0u8..(1u8 << NODES) {
                    if candidate & seeds == seeds && step(edges, candidate) == candidate {
                        assert_eq!(
                            after_two & !candidate,
                            0,
                            "{effect_name}: closure was not least; edges={edges:09b}, seeds={seeds:03b}, candidate={candidate:03b}"
                        );
                        closed_supersets += 1;
                    }
                }
                configurations += 1;
            }
        }
    }

    // A negative mutation control: for a two-edge call chain, stopping after
    // one hop misses the effect at the outermost caller.
    for effect_name in EFFECTS {
        let edge_0_to_1 = 1u16 << 1;
        let edge_1_to_2 = 1u16 << 5;
        let chain = edge_0_to_1 | edge_1_to_2;
        let leaf_seed = 1u8 << 2;
        let one_hop = step(chain, leaf_seed);
        let two_hops = step(chain, one_hop);
        assert_eq!(one_hop & 1, 0, "{effect_name}: mutation setup invalid");
        assert_ne!(
            two_hops & 1,
            0,
            "{effect_name}: two-hop propagation missing"
        );
    }

    assert_eq!(configurations, 12_288);
    assert!(closed_supersets > configurations);
    eprintln!(
        "REACTOR_EFFECT_FIXED_POINT_PASS configurations={configurations} closed_supersets={closed_supersets} effect_dimensions=3 mutation_controls=3"
    );
}
