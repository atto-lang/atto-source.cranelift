#[path = "../src/proxy_receipt_gate_v1.rs"]
mod gate;
use gate::{
    ProxyReceiptGateV1 as Gate, ReceiptEventV1 as Ev, ReceiptIdentityV1 as Id,
    ReceiptOutcomeV1 as Outcome, ReceiptStageV1 as Stage,
};
use std::collections::BTreeMap;
type State = (u8, u8, bool, bool);
const START: State = (0, 0, false, false);
const EVENTS: [Ev; 8] = [
    Ev::Admitted,
    Ev::Started,
    Ev::Processed,
    Ev::DurableInbox,
    Ev::DurableResult,
    Ev::Rejected,
    Ev::Failed,
    Ev::Indeterminate,
];
const TABLE: [&[u8; 8]; 4] = [b"10000101", b"11010011", b"11110011", b"11111000"];
const PERMS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];
fn identity() -> Id {
    Id {
        protocol_major: 1,
        tenant: 11,
        caller_incarnation: 12,
        target_actor: 13,
        target_incarnation: 14,
        association_generation: 15,
        placement_epoch: 16,
        message_id: 17,
        attempt: 18,
    }
}
fn observe(g: &Gate) -> State {
    (
        match g.stage() {
            Stage::Dispatched => 0,
            Stage::Admitted => 1,
            Stage::Started => 2,
            Stage::Processed => 3,
        },
        match g.outcome() {
            Outcome::Pending => 0,
            Outcome::Rejected => 1,
            Outcome::Failed => 2,
            Outcome::Indeterminate => 3,
        },
        g.durable_inbox(),
        g.durable_result(),
    )
}
fn reference(s: State, e: usize, matching: bool) -> (bool, State) {
    let (p, o, i, d) = s;
    if !matching || o != 0 || TABLE[p as usize][e] != b'1' {
        return (false, s);
    }
    (
        true,
        (
            if e < 3 { p.max(e as u8 + 1) } else { p },
            if e >= 5 { e as u8 - 4 } else { o },
            i || e == 3,
            d || e == 4,
        ),
    )
}
fn check(g: &mut Gate, s: State, e: usize, observed: Id, expected: Id) -> (bool, State) {
    let a = reference(s, e, observed == expected);
    assert_eq!(g.apply_verified(observed, EVENTS[e]), a.0);
    assert_eq!(observe(g), a.1);
    assert_eq!(g.destination_admitted(), a.1.0 >= 1);
    a
}
fn construct(path: &[usize], id: Id) -> Gate {
    let mut g = Gate::new(id);
    let mut s = START;
    for &e in path {
        let (accepted, n) = check(&mut g, s, e, id, id);
        assert!(accepted);
        s = n;
    }
    g
}
fn change(i: Id, k: usize, value: u64) -> Id {
    match k {
        0 => Id {
            protocol_major: value as u32,
            ..i
        },
        1 => Id { tenant: value, ..i },
        2 => Id {
            caller_incarnation: value,
            ..i
        },
        3 => Id {
            target_actor: value,
            ..i
        },
        4 => Id {
            target_incarnation: value,
            ..i
        },
        5 => Id {
            association_generation: value,
            ..i
        },
        6 => Id {
            placement_epoch: value,
            ..i
        },
        7 => Id {
            message_id: value,
            ..i
        },
        8 => Id {
            attempt: value,
            ..i
        },
        _ => unreachable!(),
    }
}
#[test]
fn shared_three_call_history_reference() {
    let id = identity();
    let mut variants = vec![id];
    for k in 0..9 {
        variants.push(change(id, k, 99));
    }
    variants.push(change(id, 1, 0));
    variants.push(change(id, 8, 0));
    let mut paths = BTreeMap::from([(START, Vec::<usize>::new())]);
    let mut states = vec![START];
    let mut cursor = 0;
    while cursor < states.len() {
        let s = states[cursor];
        let path = paths[&s].clone();
        for e in 0..8 {
            let (_, next) = check(&mut construct(&path, id), s, e, id, id);
            if let std::collections::btree_map::Entry::Vacant(v) = paths.entry(next) {
                let mut new = path.clone();
                new.push(e);
                v.insert(new);
                states.push(next);
            }
        }
        cursor += 1;
    }
    let mut edges = 0;
    let mut accepted = 0;
    let mut denied = 0;
    for &s in &states {
        for e in 0..8 {
            for &observed in &variants {
                let (ok, _) = check(&mut construct(&paths[&s], id), s, e, observed, id);
                edges += 1;
                accepted += usize::from(ok);
                denied += usize::from(observed != id);
            }
        }
    }
    let mut triples = 0;
    let mut serializations = 0;
    let mut transitions = 0;
    // Invalid event and null identity are unrepresentable in this Rust API.
    // The common typed-event subset has 8 matching and 8 foreign operations.
    for &initial in &states {
        for a in 0..16 {
            for b in 0..16 {
                for c in 0..16 {
                    let ops = [a, b, c];
                    triples += 1;
                    for order in PERMS {
                        let mut g = construct(&paths[&initial], id);
                        let mut s = initial;
                        for j in order {
                            let op = ops[j];
                            let (_, next) =
                                check(&mut g, s, op % 8, if op < 8 { id } else { variants[1] }, id);
                            s = next;
                            transitions += 1;
                        }
                        serializations += 1;
                    }
                }
            }
        }
    }
    let mut invalid = 0;
    for k in 0..9 {
        let bad = change(id, k, 0);
        for e in EVENTS {
            let mut g = Gate::new(bad);
            assert!(!g.apply_verified(bad, e));
            assert_eq!(observe(&g), START);
            invalid += 1;
        }
    }
    let mut boundary = id;
    for k in 1..9 {
        boundary = change(boundary, k, i64::MAX as u64);
    }
    assert!(Gate::new(boundary).apply_verified(boundary, Ev::Admitted));
    assert_eq!(
        (
            states.len(),
            edges,
            accepted,
            denied,
            triples,
            serializations,
            transitions,
            invalid
        ),
        (19, 1824, 45, 1672, 77824, 466944, 1400832, 72)
    );
    println!(
        "CRANELIFT_HOST_PROXY_REFERENCE_PASS states=19 edges=1824 accepted=45 identity_denied=1672 triples=77824 serializations=466944 transitions=1400832 invalid_expected=72"
    );
}
