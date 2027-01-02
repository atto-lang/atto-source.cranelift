//! Serialized host composition test. No compiled guest or scheduler authority.
#[path = "../src/actor_adt_data_wire_v1.rs"]
mod actor_adt_data_wire_v1;
#[path = "../src/actor_adt_mailbox_v1.rs"]
mod actor_adt_mailbox_v1;
#[path = "../src/phase_locked_interval.rs"]
mod phase_locked_interval;
#[path = "../src/phase_locked_release.rs"]
mod phase_locked_release;
#[path = "../src/virtual_timer_host.rs"]
mod virtual_timer_host;

use actor_adt_data_wire_v1::{Value, encode};
use actor_adt_mailbox_v1::{Mailbox, PollOutcome, ReplayHead};
use virtual_timer_host::{Receipt, VirtualTimerHost};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Response,
    Timeout,
}

#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    winner: Choice,
    terminals: usize,
}

fn execute(order: [Choice; 2], faulty: bool) -> Outcome {
    let mut mailbox = Mailbox::new(1, 15).unwrap();
    let value = Value::SomeOk(42);
    let ticket = mailbox.reserve(&encode(&value).unwrap()).unwrap();
    mailbox.commit(&ticket).unwrap();
    let mut clock = VirtualTimerHost::new(0, 1).unwrap();
    let timer_id = clock.arm_at(100).unwrap();
    // Independently establish the common boundary, without consuming a timer.
    assert_eq!(clock.advance_to(100, &mut []), Ok(0));
    let mut winner = None;
    let mut terminals = 0;
    for choice in order {
        match choice {
            Choice::Response => {
                assert_eq!(
                    mailbox.replay_head(),
                    ReplayHead::Message {
                        serial: 1,
                        value: &value
                    }
                );
                assert_eq!(
                    mailbox.replay_poll(ReplayHead::Message {
                        serial: 1,
                        value: &value
                    }),
                    Ok(PollOutcome::Message(value.clone()))
                );
            }
            Choice::Timeout => {
                let expected = Receipt {
                    id: timer_id,
                    deadline_ns: 100,
                    observed_ns: 100,
                };
                assert_eq!(clock.next_due_at(100), Ok(Some(expected)));
                assert_eq!(clock.replay_one(100, expected), Ok(expected));
            }
        }
        // Deliberate negative control: a handler that settles twice.
        if winner.is_none() || faulty {
            terminals += 1;
        }
        if winner.is_none() {
            winner = Some(choice);
        }
    }
    assert_eq!(mailbox.stats().bytes, 0);
    assert_eq!(mailbox.replay_head(), ReplayHead::OpenEmpty);
    assert_eq!(clock.pending(), 0);
    assert_eq!(clock.now_ns(), 100);
    Outcome {
        winner: winner.unwrap(),
        terminals,
    }
}

#[test]
fn both_legal_orders_replay_and_preserve_single_terminal() {
    for first in [Choice::Response, Choice::Timeout] {
        let second = if first == Choice::Response {
            Choice::Timeout
        } else {
            Choice::Response
        };
        let order = [first, second];
        let live = execute(order, false);
        assert_eq!(
            live,
            Outcome {
                winner: first,
                terminals: 1
            }
        );
        assert_eq!(execute(order, false), live);
        let negative = execute(order, true);
        assert_eq!(
            negative,
            Outcome {
                winner: first,
                terminals: 2
            }
        );
        assert_eq!(execute(order, true), negative);
    }
}

#[test]
fn wrong_receipts_do_not_consume_either_boundary() {
    let mut mailbox = Mailbox::new(1, 15).unwrap();
    let value = Value::SomeOk(42);
    let ticket = mailbox.reserve(&encode(&value).unwrap()).unwrap();
    mailbox.commit(&ticket).unwrap();
    let mut clock = VirtualTimerHost::new(0, 1).unwrap();
    let id = clock.arm_at(100).unwrap();
    let before = mailbox.stats();
    assert!(
        mailbox
            .replay_poll(ReplayHead::Message {
                serial: 2,
                value: &value
            })
            .is_err()
    );
    assert!(
        clock
            .replay_one(
                100,
                Receipt {
                    id,
                    deadline_ns: 99,
                    observed_ns: 100
                }
            )
            .is_err()
    );
    assert_eq!(mailbox.stats(), before);
    assert_eq!(clock.now_ns(), 0);
    assert_eq!(clock.pending(), 1);
    assert_eq!(
        mailbox.replay_head(),
        ReplayHead::Message {
            serial: 1,
            value: &value
        }
    );
    assert_eq!(clock.next_due_at(100).unwrap().unwrap().deadline_ns, 100);
}
