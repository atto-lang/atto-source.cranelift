//! HOST_ONLY: actual Unix socket reads feed the owner completion pump.
//! A trusted producer settles its ticket only after its read returns.
//! Not production scheduler, guest, or OS cancellation certification.
#[path = "../src/owner_completion_pump.rs"]
mod owner_completion_pump;
use owner_completion_pump::{Outcome, OwnerCompletionPump, ResourceSnapshot};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(5);

fn check(p: &OwnerCompletionPump, reserved: usize, ready: usize, running: usize, drained: bool) {
    let s: ResourceSnapshot = p.resource_snapshot().unwrap();
    assert_eq!((s.reserved, s.ready, s.running, s.drained), (reserved, ready, running, drained));
    assert_eq!(s.free + s.reserved + s.ready + s.running + s.retired, s.capacity);
    assert!(s.sealed);
    assert_eq!(p.sealed_and_drained().unwrap(), drained);
}

#[test]
fn two_socket_producers_preserve_independent_debt() {
    let mut cases = 0;
    for mode in 0..8 {
        for round in 0..16 {
            let p = Arc::new(OwnerCompletionPump::new(2).unwrap());
            let peer = OwnerCompletionPump::new(1).unwrap();
            let peer_ticket = peer.reserve().unwrap().unwrap();
            let tickets = [p.reserve().unwrap().unwrap(), p.reserve().unwrap().unwrap()];
            let (entered_tx, entered_rx) = mpsc::channel();
            let (done_tx, done_rx) = mpsc::channel();
            let mut senders = Vec::new();
            let mut workers = Vec::new();
            for (i, ticket) in tickets.iter().enumerate() {
                let (mut socket, sender) = UnixStream::pair().unwrap();
                socket.set_read_timeout(Some(WAIT)).unwrap();
                sender.set_write_timeout(Some(WAIT)).unwrap();
                let (p, t, e, d) = (p.clone(), ticket.clone(), entered_tx.clone(), done_tx.clone());
                senders.push(sender);
                workers.push(thread::spawn(move || {
                    e.send(i).unwrap();
                    let mut byte = [0u8; 1];
                    socket.read_exact(&mut byte).unwrap();
                    assert_eq!(byte[0], 41 + i as u8);
                    let value = u64::from(byte[0]) | ((round as u64) << 8);
                    assert!(p.complete(&t, value).unwrap());
                    d.send(i).unwrap();
                }));
            }
            let mut entered = [entered_rx.recv_timeout(WAIT).unwrap(), entered_rx.recv_timeout(WAIT).unwrap()];
            entered.sort();
            assert_eq!(entered, [0, 1]);
            p.seal().unwrap();
            peer.seal().unwrap();
            assert!(p.reserve().unwrap().is_none());
            check(&p, 2, 0, 0, false);
            check(&peer, 1, 0, 0, false);
            assert!(!p.complete(&peer_ticket, 99).unwrap());
            assert!(!peer.cancel(&tickets[0]).unwrap());
            assert_eq!(p.run_one(Duration::ZERO, |_| panic!("no ready owner")).unwrap(), Outcome::Timeout);
            let first = (mode >> 2) & 1;
            for (step, i) in [first, 1 - first].into_iter().enumerate() {
                senders[i].write_all(&[41 + i as u8]).unwrap();
                assert_eq!(done_rx.recv_timeout(WAIT).unwrap(), i);
                check(&p, 1 - step, 1, 0, false);
                assert!(!p.complete(&tickets[i], 99).unwrap());
                assert!(!p.cancel(&tickets[i]).unwrap());
                let result = catch_unwind(AssertUnwindSafe(|| {
                    p.run_one(Duration::ZERO, |v| {
                        assert_eq!(v, (41 + i as u64) | ((round as u64) << 8));
                        check(&p, 1 - step, 0, 1, false);
                        assert!(!p.can_dispatch_here().unwrap());
                        assert_eq!(p.run_one(Duration::ZERO, |_| panic!("nested")).unwrap(), Outcome::Busy);
                        if mode & (1 << i) != 0 { std::panic::panic_any("injected callback unwind"); }
                    }).unwrap()
                }));
                if mode & (1 << i) != 0 {
                    assert_eq!(result.unwrap_err().downcast_ref::<&str>(), Some(&"injected callback unwind"));
                } else {
                    assert_eq!(result.unwrap(), Outcome::Ran);
                }
                check(&p, 1 - step, 0, 0, step == 1);
                check(&peer, 1, 0, 0, false);
                assert!(!p.cancel(&tickets[i]).unwrap());
                assert!(!p.complete(&tickets[i], 99).unwrap());
                assert_eq!(p.run_one(Duration::ZERO, |_| panic!("duplicate callback")).unwrap(),
                    if step == 0 { Outcome::Timeout } else { Outcome::Drained });
            }
            for worker in workers { worker.join().unwrap(); }
            assert!(peer.cancel(&peer_ticket).unwrap());
            check(&peer, 0, 0, 0, true);
            cases += 1;
        }
    }
    assert_eq!(cases, 128);
    println!("OWNER_TWO_SOCKET_PASS cases=128 reads=256 guest=no");
}
