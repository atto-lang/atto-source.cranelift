// HOST_ONLY: exact two-live-mailbox interleavings shared across Rust/Cranelift.
#[path = "../src/actor_adt_data_wire_v1.rs"]
mod actor_adt_data_wire_v1;
#[path = "../src/actor_adt_mailbox_v1.rs"]
mod actor_adt_mailbox_v1;

use actor_adt_data_wire_v1::{Value, encode};
use actor_adt_mailbox_v1::{Mailbox, Ticket, Error, Stats, PollOutcome};

fn stats(reserved: usize, queued: usize, bytes: usize, closed: bool) -> Stats {
    Stats { reserved, queued, bytes, closed }
}
struct Live {
    mailbox: Mailbox,
    first: Value,
    second: Value,
    b: Ticket,
    c: Option<Ticket>,
}
fn start(id: usize) -> Live {
    let mut mailbox = Mailbox::new(3, 33).unwrap();
    let first = Value::SomeOk((id + 1) as i64);
    let second = Value::SomeErr(format!("p{id}"));
    let a = mailbox.reserve(&encode(&first).unwrap()).unwrap();
    let b = mailbox.reserve(&encode(&second).unwrap()).unwrap();
    mailbox.commit(&a).unwrap();
    assert_eq!(mailbox.stats(), stats(1, 1, 26, false));
    Live { mailbox, first, second, b, c: None }
}
#[derive(Clone, Copy)]
enum Op { Foreign, Commit, Reserve, Close, First, Second, Stale, AbortEmpty, AbortTwo, Drained }
fn apply(x: &mut Live, peer: &Ticket, op: Op) {
    let m = &mut x.mailbox;
    match op {
        Op::Foreign => assert_eq!(m.commit(peer), Err(Error::Ticket)),
        Op::Commit => m.commit(&x.b).unwrap(),
        Op::Reserve => x.c = Some(m.reserve(&encode(&Value::None).unwrap()).unwrap()),
        Op::Close => m.close(),
        Op::First => assert_eq!(m.poll(), PollOutcome::Message(x.first.clone())),
        Op::Second => assert_eq!(m.poll(), PollOutcome::Message(x.second.clone())),
        Op::Stale => assert_eq!(m.rollback(x.c.as_ref().unwrap()), Err(Error::Ticket)),
        Op::AbortEmpty => assert_eq!(m.abort(), 0),
        Op::AbortTwo => assert_eq!(m.abort(), 2),
        Op::Drained => assert_eq!(m.poll(), PollOutcome::ClosedDrained),
    }
}
#[test]
fn two_live_mailbox_interleavings() {
    use Op::*;
    let t = stats(0,0,0,true);
    let initial = stats(1,1,26,false);
    let drain = [(Foreign,initial),(Commit,stats(0,2,26,false)),(Reserve,stats(1,2,33,false)),
        (Close,stats(0,2,26,true)),(First,stats(0,1,11,true)),(Second,t),(Stale,t),(AbortEmpty,t)];
    let discard = [(Foreign,initial),(Reserve,stats(2,1,33,false)),(Commit,stats(1,2,33,false)),
        (AbortTwo,t),(Drained,t),(Close,t),(Stale,t),(AbortEmpty,t)];
    let (mut histories,mut steps,mut peer_close,mut peer_abort,mut foreign_live) = (0,0,0,0,0);
    for profiles in [[drain,discard],[discard,drain]] {
        for mask in 0u32..(1u32<<16) {
            if mask.count_ones()!=8 {continue;}
            let mut boxes=[start(0),start(1)];
            let mut pos=[0,0];
            for bit in 0..16 {
                let i=((mask>>bit)&1) as usize;
                let j=1-i;
                let (op,expected)=profiles[i][pos[i]];
                pos[i]+=1;
                let before=boxes[j].mailbox.stats();
                if before.reserved+before.queued>0 {
                    if matches!(op,Close) {peer_close+=1;}
                    if matches!(op,AbortTwo) {peer_abort+=1;}
                }
                if matches!(op,Foreign) && pos[j]==0 {foreign_live+=1;}
                let peer=boxes[j].b.clone();
                apply(&mut boxes[i],&peer,op);
                assert_eq!(boxes[i].mailbox.stats(),expected);
                assert_eq!(boxes[j].mailbox.stats(),before);
                steps+=1;
            }
            for x in &mut boxes {
                assert_eq!(x.mailbox.stats(),t);
                assert_eq!(x.mailbox.poll(),PollOutcome::ClosedDrained);
            }
            histories+=1;
        }
    }
    assert_eq!((histories,steps,peer_close,peer_abort,foreign_live),(25740,411840,25740,21690,25740));
    println!("TWO_LIVE_MAILBOX_PASS|histories={histories}|steps={steps}|peerLiveClose={peer_close}|peerLiveAbort={peer_abort}|foreignLive={foreign_live}|guest=no");
}
