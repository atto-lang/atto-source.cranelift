#[path = "../src/proxy_receipt_gate_v1.rs"]
mod proxy_receipt_gate_v1;
use proxy_receipt_gate_v1::{
    ProxyReceiptGateV1, ReceiptEventV1 as Ev, ReceiptIdentityV1 as Id, ReceiptOutcomeV1 as Outcome,
    ReceiptStageV1 as Stage,
};
fn id() -> Id {
    Id {
        protocol_major: 1,
        tenant: 11,
        caller_incarnation: 12,
        target_actor: 13,
        target_incarnation: 14,
        association_generation: 17,
        placement_epoch: 15,
        message_id: 16,
        attempt: 1,
    }
}
#[test]
fn remote_proxy_ack_gate_is_not_local_enqueue() {
    let i = id();
    let mut g = ProxyReceiptGateV1::new(i);
    assert!(!g.destination_admitted());
    for e in [
        Ev::Started,
        Ev::Processed,
        Ev::DurableInbox,
        Ev::DurableResult,
    ] {
        assert!(!g.apply_verified(i, e));
    }
    for bad in [
        Id { tenant: 99, ..i },
        Id {
            caller_incarnation: 99,
            ..i
        },
        Id {
            target_actor: 99,
            ..i
        },
        Id {
            target_incarnation: 99,
            ..i
        },
        Id {
            association_generation: 99,
            ..i
        },
        Id {
            placement_epoch: 99,
            ..i
        },
        Id { attempt: 99, ..i },
        Id {
            protocol_major: 2,
            ..i
        },
    ] {
        assert!(!g.apply_verified(bad, Ev::Admitted));
    }
    assert!(g.apply_verified(i, Ev::Admitted));
    assert!(g.destination_admitted());
    assert!(!g.apply_verified(i, Ev::DurableResult));
    assert!(g.apply_verified(i, Ev::DurableInbox));
    assert!(g.durable_inbox());
    assert_eq!(g.stage(), Stage::Admitted); // inbox durable != processed
    assert!(g.apply_verified(i, Ev::Started));
    assert!(g.apply_verified(i, Ev::Admitted)); // repeat, no regression
    assert_eq!(g.stage(), Stage::Started);
    assert!(g.apply_verified(i, Ev::Processed));
    assert!(g.apply_verified(i, Ev::DurableResult));
    assert!(g.durable_result());
    assert!(!g.apply_verified(i, Ev::Indeterminate));
    assert!(!g.apply_verified(i, Ev::Failed));
}
#[test]
fn lost_connection_is_indeterminate_and_stale_acks_cannot_resolve_it() {
    let i = id();
    let mut g = ProxyReceiptGateV1::new(i);
    assert!(g.apply_verified(i, Ev::Indeterminate));
    assert_eq!(g.outcome(), Outcome::Indeterminate);
    assert!(!g.apply_verified(i, Ev::Admitted));
    assert!(!g.apply_verified(i, Ev::Rejected));
}
#[test]
fn negative_processing_is_not_unsuccessful_destination_admission() {
    let i = id();
    let mut rejected = ProxyReceiptGateV1::new(i);
    assert!(rejected.apply_verified(i, Ev::Rejected));
    assert_eq!(rejected.outcome(), Outcome::Rejected);
    assert!(!rejected.apply_verified(i, Ev::Admitted));
    let mut failed = ProxyReceiptGateV1::new(i);
    assert!(failed.apply_verified(i, Ev::Admitted));
    assert!(!failed.apply_verified(i, Ev::Rejected));
    assert!(failed.apply_verified(i, Ev::Failed));
    assert_eq!(failed.outcome(), Outcome::Failed);
    assert!(!failed.apply_verified(i, Ev::Processed));
}
#[test]
fn invalid_contexts_fail_closed() {
    let i = Id { tenant: 0, ..id() };
    let mut g = ProxyReceiptGateV1::new(i);
    assert!(!g.apply_verified(i, Ev::Admitted));
    let i = Id { attempt: 0, ..id() };
    let mut g = ProxyReceiptGateV1::new(i);
    assert!(!g.apply_verified(i, Ev::Admitted));
}

// Finite-state refinement: the only mutable production fields are the four
// observable state components below. Inputs partition by event and identity
// equality. Replay a shortest witness for every reachable state, compare all
// outgoing transitions against an independent declarative relation, and close
// the reachable set. This is not a proof of transport authentication.
type ModelState = (u8, u8, bool, bool);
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
fn observe(g: &ProxyReceiptGateV1) -> ModelState {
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
fn relation(s: ModelState, e: Ev, same: bool) -> (bool, ModelState) {
    let (p, o, i, d) = s;
    if !same || o != 0 {
        return (false, s);
    }
    match e {
        Ev::Admitted => (true, (p.max(1), o, i, d)),
        Ev::Started if p >= 1 => (true, (p.max(2), o, i, d)),
        Ev::Processed if p >= 2 => (true, (3, o, i, d)),
        Ev::DurableInbox if p >= 1 => (true, (p, o, true, d)),
        Ev::DurableResult if p == 3 => (true, (p, o, i, true)),
        Ev::Rejected if p == 0 => (true, (p, 1, i, d)),
        Ev::Failed if p == 1 || p == 2 => (true, (p, 2, i, d)),
        Ev::Indeterminate if p < 3 => (true, (p, 3, i, d)),
        _ => (false, s),
    }
}
#[test]
fn exhaustive_receipt_transition_refinement() {
    use std::collections::{BTreeMap, VecDeque};
    let i = id();
    let foreign = [
        Id {
            protocol_major: 2,
            ..i
        },
        Id { tenant: 99, ..i },
        Id {
            caller_incarnation: 99,
            ..i
        },
        Id {
            target_actor: 99,
            ..i
        },
        Id {
            target_incarnation: 99,
            ..i
        },
        Id {
            association_generation: 99,
            ..i
        },
        Id {
            placement_epoch: 99,
            ..i
        },
        Id {
            message_id: 99,
            ..i
        },
        Id { attempt: 99, ..i },
    ];
    let start = (0, 0, false, false);
    let mut paths = BTreeMap::from([(start, Vec::<Ev>::new())]);
    let mut work = VecDeque::from([start]);
    let mut edges = 0;
    while let Some(s) = work.pop_front() {
        let witness = paths[&s].clone();
        for e in EVENTS {
            for observed in std::iter::once(i).chain(foreign) {
                let mut gate = ProxyReceiptGateV1::new(i);
                for prior in &witness {
                    assert!(gate.apply_verified(i, *prior));
                }
                assert_eq!(observe(&gate), s);
                let (ok, t) = relation(s, e, observed == i);
                assert_eq!(
                    gate.apply_verified(observed, e),
                    ok,
                    "{witness:?} {e:?} {observed:?}"
                );
                assert_eq!(observe(&gate), t, "{witness:?} {e:?}");
                assert_eq!(gate.destination_admitted(), t.0 >= 1);
                assert!(t.0 >= s.0 && (!t.2 || t.0 >= 1) && (!t.3 || t.0 == 3));
                assert!(ok || t == s);
                if let std::collections::btree_map::Entry::Vacant(entry) = paths.entry(t) {
                    let mut path = witness.clone();
                    path.push(e);
                    entry.insert(path);
                    work.push_back(t);
                }
                edges += 1;
            }
        }
    }
    assert_eq!(paths.len(), 19);
    assert_eq!(edges, 1520);
    // Every invalid expected identity must reject even a matching observed identity.
    let invalid = [
        Id {
            protocol_major: 0,
            ..i
        },
        Id { tenant: 0, ..i },
        Id {
            caller_incarnation: 0,
            ..i
        },
        Id {
            target_actor: 0,
            ..i
        },
        Id {
            target_incarnation: 0,
            ..i
        },
        Id {
            association_generation: 0,
            ..i
        },
        Id {
            placement_epoch: 0,
            ..i
        },
        Id { message_id: 0, ..i },
        Id { attempt: 0, ..i },
    ];
    for bad in invalid {
        for e in EVENTS {
            let mut gate = ProxyReceiptGateV1::new(bad);
            assert!(!gate.apply_verified(bad, e));
            assert_eq!(observe(&gate), start);
        }
    }
    println!("RECEIPT_FINITE_REFINEMENT states=19 transitions=1520 invalid=72");
}
