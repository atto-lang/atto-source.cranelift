#[path = "../src/proxy_mailbox_ticket_v1.rs"]
mod proxy_mailbox_ticket_v1;
#[path = "../src/proxy_receipt_gate_v1.rs"]
mod proxy_receipt_gate_v1;
use proxy_mailbox_ticket_v1::{Admission, HostProxyMailboxTicketsV1 as Mailbox, TicketState};
use proxy_receipt_gate_v1::ReceiptIdentityV1 as Id;
use std::sync::Arc;

fn route(message_id: u64, incarnation: u64) -> Id {
    Id {
        protocol_major: 1,
        tenant: 11,
        caller_incarnation: 12,
        target_actor: 13,
        target_incarnation: incarnation,
        association_generation: 17,
        placement_epoch: 15,
        message_id,
        attempt: 1,
    }
}
fn ticket(m: &Mailbox, r: Id, value: i64) -> proxy_mailbox_ticket_v1::HostTicket {
    match m.admit(r, value) {
        Admission::Admitted(t) => t,
        _ => panic!("expected exact message admission"),
    }
}
#[test]
fn exact_mail_not_other_actor_completion_and_backpressure() {
    let a = Mailbox::new(11, 13, 14, 1).unwrap();
    let b = Mailbox::new(11, 13, 14, 1).unwrap();
    let t1 = ticket(&a, route(101, 14), 11);
    let first = a.dispatch().unwrap();
    let queued = ticket(&a, route(102, 14), 12);
    assert!(matches!(a.admit(route(103, 14), 99), Admission::Full));
    let other = ticket(&b, route(104, 14), 70);
    let other_turn = b.dispatch().unwrap();
    assert!(b.commit(&other_turn, 140));
    assert_eq!(b.snapshot(&other).unwrap().result, Some(140));
    assert_eq!(a.snapshot(&t1).unwrap().state, TicketState::Started);
    assert_eq!(a.snapshot(&queued).unwrap().state, TicketState::Admitted);
    assert!(!a.commit(&other_turn, 99));
    assert!(!b.commit(&first, 99));
    assert!(a.snapshot(&other).is_none());
    assert!(matches!(
        a.admit(
            Id {
                tenant: 0,
                ..route(105, 14)
            },
            1
        ),
        Admission::Invalid
    ));
    assert!(matches!(a.admit(route(105, 99), 1), Admission::Stale));
    assert!(a.commit(&first, 111));
    let second = a.dispatch().unwrap();
    assert_eq!(second.value(), 12);
    assert!(a.commit(&second, 112));
    assert_eq!(a.snapshot(&t1).unwrap().result, Some(111));
    assert_eq!(a.snapshot(&queued).unwrap().result, Some(112));
    assert!(a.conservation() && b.conservation());
}
#[test]
fn four_concurrent_producers_cannot_corrupt_128_unique_results() {
    let mail = Arc::new(Mailbox::new(11, 13, 14, 256).unwrap());
    let mut producers = vec![];
    for p in 0..4 {
        let m = mail.clone();
        producers.push(std::thread::spawn(move || {
            let mut sent = vec![];
            for i in 0..32 {
                let id = 3000 + p * 1000 + i;
                let value = (p * 1000 + i + 1) as i64;
                sent.push((value, ticket(&m, route(id, 14), value)));
            }
            sent
        }));
    }
    let all = producers
        .into_iter()
        .flat_map(|h| h.join().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(all.len(), 128);
    for _ in 0..128 {
        let delivery = mail.dispatch().expect("mail missing");
        assert!(mail.commit(&delivery, delivery.value() * 3));
    }
    for (input, t) in all {
        let s = mail.snapshot(&t).unwrap();
        assert_eq!(s.state, TicketState::Processed);
        assert_eq!(s.result, Some(input * 3));
    }
    assert!(mail.conservation());
}
#[test]
fn panic_abandons_pending_and_restart_fences_incarnation() {
    let m = Mailbox::new(11, 13, 14, 2).unwrap();
    let failed = ticket(&m, route(201, 14), -1);
    let turn = m.dispatch().unwrap();
    let abandoned = ticket(&m, route(202, 14), 20);
    assert!(m.panic(&turn));
    assert_eq!(m.snapshot(&failed).unwrap().state, TicketState::Failed);
    assert_eq!(
        m.snapshot(&abandoned).unwrap().state,
        TicketState::Abandoned
    );
    assert!(!m.commit(&turn, 999));
    assert!(matches!(m.admit(route(203, 14), 1), Admission::Closed));
    assert!(m.dispatch().is_none());
    assert!(m.conservation());
    let next = Mailbox::new(11, 13, 15, 1).unwrap();
    assert!(matches!(next.admit(route(204, 14), 1), Admission::Stale));
    assert!(next.snapshot(&failed).is_none());
    let fresh = ticket(&next, route(205, 15), 8);
    let turn = next.dispatch().unwrap();
    assert!(next.commit(&turn, 50));
    assert_eq!(next.snapshot(&fresh).unwrap().result, Some(50));
    assert!(next.conservation());
}
#[test]
fn close_denies_new_receipts_but_drain_can_commit() {
    let m = Mailbox::new(11, 13, 14, 1).unwrap();
    let old = ticket(&m, route(300, 14), 3);
    m.close();
    assert!(matches!(m.admit(route(301, 14), 3), Admission::Closed));
    let turn = m.dispatch().unwrap();
    assert!(m.commit(&turn, 4));
    assert_eq!(m.snapshot(&old).unwrap().result, Some(4));
    assert!(m.conservation());
}

#[test]
fn empty_mailbox_rejects_wrong_tenant_without_spending_credit() {
    let m = Mailbox::new(11, 13, 14, 1).unwrap();
    assert!(matches!(
        m.admit(
            Id {
                tenant: 88,
                ..route(501, 14)
            },
            7
        ),
        Admission::Stale
    ));
    assert!(m.dispatch().is_none());
    let t = ticket(&m, route(501, 14), 7);
    let turn = m.dispatch().unwrap();
    assert!(m.commit(&turn, 14));
    assert!(m.snapshot(&t).is_some());
    assert!(m.conservation());
}

#[test]
fn concurrent_terminal_races_fence_foreign_tenant() {
    for i in 0..64u64 {
        let m = Mailbox::new(11, 13, 14, 2).unwrap();
        let first = ticket(&m, route(5000 + i, 14), 42);
        let turn = m.dispatch().unwrap();
        let start = std::sync::Barrier::new(4);
        let (committed, panicked, foreign) = std::thread::scope(|scope| {
            let c = scope.spawn(|| {
                start.wait();
                m.commit(&turn, 42)
            });
            let p = scope.spawn(|| {
                start.wait();
                m.panic(&turn)
            });
            let a = scope.spawn(|| {
                start.wait();
                m.admit(
                    Id {
                        tenant: 88,
                        ..route(6000 + i, 14)
                    },
                    99,
                )
            });
            start.wait();
            (c.join().unwrap(), p.join().unwrap(), a.join().unwrap())
        });
        assert_ne!(committed, panicked);
        assert!(matches!(foreign, Admission::Stale));
        let snapshot = m.snapshot(&first).unwrap();
        assert_eq!(
            snapshot.state,
            if committed {
                TicketState::Processed
            } else {
                TicketState::Failed
            }
        );
        assert_eq!(snapshot.result, if committed { Some(42) } else { None });
        assert!(!m.commit(&turn, 99));
        assert!(!m.panic(&turn));
        assert!(m.dispatch().is_none() && m.conservation());
    }
}

#[test]
fn same_actor_incarnation_different_tenants_are_independent() {
    assert!(Mailbox::new(0, 13, 14, 1).is_none());
    let a = Mailbox::new(11, 13, 14, 1).unwrap();
    let b = Mailbox::new(88, 13, 14, 1).unwrap();
    let ra = route(7000, 14);
    let rb = Id { tenant: 88, ..ra };
    let ta = ticket(&a, ra, 41);
    let tb = ticket(&b, rb, 42);
    assert!(matches!(a.admit(rb, 99), Admission::Stale));
    assert!(matches!(b.admit(ra, 99), Admission::Stale));
    let va = a.dispatch().unwrap();
    let vb = b.dispatch().unwrap();
    assert!(!a.commit(&vb, 99) && !b.commit(&va, 99));
    assert!(a.snapshot(&tb).is_none() && b.snapshot(&ta).is_none());
    assert!(a.commit(&va, 41) && b.commit(&vb, 42));
    assert_eq!(a.snapshot(&ta).unwrap().result, Some(41));
    assert_eq!(b.snapshot(&tb).unwrap().result, Some(42));
    a.close();
    assert!(matches!(a.admit(rb, 99), Admission::Stale));
    assert!(a.conservation() && b.conservation());
}

#[test]
fn exhaustive_mailbox_lifecycle_refinement() {
    use proxy_mailbox_ticket_v1::{HostDelivery, HostTicket};
    use std::collections::VecDeque;
    let mut transitions = 0;
    for trace in 0..32768 {
        let m = Mailbox::new(11, 13, 14, 2).unwrap();
        let foreign = Mailbox::new(11, 13, 14, 1).unwrap();
        let ft = ticket(&foreign, route(999, 14), 999);
        let fd = foreign.dispatch().unwrap();
        let mut code = trace;
        let mut queue = VecDeque::<usize>::new();
        let mut current = None::<usize>;
        let mut tickets: Vec<(HostTicket, TicketState)> = Vec::new();
        let mut deliveries: Vec<(usize, HostDelivery)> = Vec::new();
        let mut closed = false;
        let mut fenced = false;
        for step in 0..5 {
            let action = code % 8;
            code /= 8;
            match action {
                0 => {
                    let result = m.admit(route(step + 1, 14), tickets.len() as i64 + 1);
                    if closed {
                        assert!(matches!(result, Admission::Closed));
                    } else if queue.len() == 2 {
                        assert!(matches!(result, Admission::Full));
                    } else {
                        let Admission::Admitted(t) = result else {
                            panic!("admission denied");
                        };
                        queue.push_back(tickets.len());
                        tickets.push((t, TicketState::Admitted));
                    }
                }
                1 => {
                    let result = m.dispatch();
                    if current.is_some() || fenced || queue.is_empty() {
                        assert!(result.is_none());
                    } else {
                        let id = queue.pop_front().unwrap();
                        let d = result.unwrap();
                        assert_eq!(d.value(), id as i64 + 1);
                        tickets[id].1 = TicketState::Started;
                        current = Some(id);
                        deliveries.push((id, d));
                    }
                }
                2..=4 => {
                    let item = if action == 3 {
                        deliveries.first()
                    } else {
                        deliveries.last()
                    };
                    if let Some((id, d)) = item {
                        let expected = current == Some(*id) && !fenced;
                        let actual = if action == 4 {
                            m.panic(d)
                        } else {
                            m.commit(d, *id as i64 + 100)
                        };
                        assert_eq!(actual, expected);
                        if expected {
                            current = None;
                            tickets[*id].1 = if action == 4 {
                                TicketState::Failed
                            } else {
                                TicketState::Processed
                            };
                            if action == 4 {
                                closed = true;
                                fenced = true;
                                for pending in queue.drain(..) {
                                    tickets[pending].1 = TicketState::Abandoned;
                                }
                            }
                        }
                    }
                }
                5 => {
                    m.close();
                    closed = true;
                }
                6 => {
                    assert!(!m.commit(&fd, 999));
                    assert!(!m.panic(&fd));
                    assert!(m.snapshot(&ft).is_none());
                    assert_eq!(foreign.snapshot(&ft).unwrap().state, TicketState::Started);
                }
                7 => {
                    assert!(matches!(m.admit(route(step + 1, 99), 99), Admission::Stale));
                    assert!(matches!(
                        m.admit(
                            Id {
                                tenant: 0,
                                ..route(step + 1, 14)
                            },
                            99
                        ),
                        Admission::Invalid
                    ));
                }
                _ => unreachable!(),
            }
            for (id, (t, state)) in tickets.iter().enumerate() {
                let s = m.snapshot(t).unwrap();
                assert_eq!(s.state, *state);
                assert_eq!(
                    s.result,
                    if *state == TicketState::Processed {
                        Some(id as i64 + 100)
                    } else {
                        None
                    }
                );
            }
            assert!(m.conservation() && foreign.conservation());
            transitions += 1;
        }
    }
    assert_eq!(transitions, 163840);
    println!("MAILBOX_LIFECYCLE_REFINEMENT traces=32768 transitions={transitions}");
}

#[test]
fn mailbox_result_and_verified_receipt_stages_remain_distinct() {
    use proxy_receipt_gate_v1::{
        ProxyReceiptGateV1, ReceiptEventV1 as Ev, ReceiptOutcomeV1 as Outcome,
        ReceiptStageV1 as Stage,
    };
    let id = route(8000, 14);
    let mail = Mailbox::new(11, 13, 14, 1).unwrap();
    let mut gate = ProxyReceiptGateV1::new(id);
    let admitted = ticket(&mail, id, 21);
    // Local queue admission alone does not authenticate a remote receipt.
    assert_eq!(gate.stage(), Stage::Dispatched);
    assert!(!gate.destination_admitted());
    assert!(!gate.apply_verified(Id { tenant: 88, ..id }, Ev::Admitted));
    assert!(!gate.apply_verified(id, Ev::Processed));
    // Model a trusted verifier calling the correlation gate explicitly.
    assert!(gate.apply_verified(id, Ev::Admitted));
    assert!(gate.destination_admitted());
    assert!(!gate.durable_inbox() && !gate.durable_result());
    assert!(gate.apply_verified(id, Ev::DurableInbox));
    assert!(gate.durable_inbox());
    let turn = mail.dispatch().unwrap();
    assert!(gate.apply_verified(id, Ev::Started));
    assert!(!gate.apply_verified(id, Ev::DurableResult));
    assert!(mail.commit(&turn, 42));
    assert_eq!(mail.snapshot(&admitted).unwrap().result, Some(42));
    assert_eq!(gate.stage(), Stage::Started);
    assert!(gate.apply_verified(id, Ev::Processed));
    assert!(gate.apply_verified(id, Ev::DurableResult));
    assert!(gate.durable_result());
    assert_eq!(gate.outcome(), Outcome::Pending);
    assert!(!gate.apply_verified(id, Ev::Failed));
    assert!(mail.conservation());
    let mut rejected = ProxyReceiptGateV1::new(id);
    assert!(rejected.apply_verified(id, Ev::Rejected));
    assert_eq!(rejected.outcome(), Outcome::Rejected);
    let mut unknown = ProxyReceiptGateV1::new(id);
    assert!(unknown.apply_verified(id, Ev::Indeterminate));
    assert_eq!(unknown.outcome(), Outcome::Indeterminate);
}
