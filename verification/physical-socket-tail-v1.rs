//! HOST_ONLY: actual socket workers publish logical completion before their
//! physical tail exits. Trusted host join settles an independent receipt.
#[path = "../src/owner_completion_pump.rs"]
mod owner_completion_pump;
#[path = "../src/physical_receipt_registry_v1.rs"]
mod physical_receipt_registry_v1;
use owner_completion_pump::{Outcome, OwnerCompletionPump};
use physical_receipt_registry_v1::PhysicalReceiptRegistry;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;
const WAIT: Duration = Duration::from_secs(5);

#[test]
fn two_workers_keep_physical_debt_after_logical_drain() {
    for round in 0..128 {
        let pump = Arc::new(OwnerCompletionPump::new(2).unwrap());
        let receipts = PhysicalReceiptRegistry::new(2).unwrap();
        let peer = PhysicalReceiptRegistry::new(1).unwrap();
        let peer_receipt = peer.enroll().unwrap().unwrap();
        let tickets = [receipts.enroll().unwrap().unwrap(), receipts.enroll().unwrap().unwrap()];
        let mut workers = Vec::new();
        let mut tails = Vec::new();
        let mut writers = Vec::new();
        let (ready_tx, ready_rx) = mpsc::channel();
        for i in 0..2 {
            let (mut reader, writer) = UnixStream::pair().unwrap();
            reader.set_read_timeout(Some(WAIT)).unwrap();
            writer.set_write_timeout(Some(WAIT)).unwrap();
            let (tail_tx, tail_rx) = mpsc::channel();
            let p = pump.clone();
            let t = p.reserve().unwrap().unwrap();
            let ready = ready_tx.clone();
            workers.push(thread::spawn(move || {
                let mut byte = [0]; reader.read_exact(&mut byte).unwrap();
                assert_eq!(byte[0], 41 + i as u8);
                assert!(p.complete(&t, u64::from(byte[0])).unwrap());
                ready.send(i).unwrap();
                // Logical queue can drain while the worker still holds reader.
                tail_rx.recv_timeout(WAIT).unwrap();
                drop(reader);
            }));
            tails.push(tail_tx);
            writers.push(writer);
        }
        pump.seal().unwrap(); receipts.seal().unwrap(); peer.seal().unwrap();
        assert!(receipts.request_cancel(&tickets[0]).unwrap());
        assert!(receipts.enroll().unwrap().is_none());
        assert!(!receipts.settle(&peer_receipt).unwrap());
        assert!(!peer.settle(&tickets[0]).unwrap());
        for i in 0..2 {
            writers[i].write_all(&[41+i as u8]).unwrap();
            assert_eq!(ready_rx.recv_timeout(WAIT).unwrap(), i);
            assert_eq!(pump.run_one(WAIT, |v| assert_eq!(v,41+i as u64)).unwrap(), Outcome::Ran);
        }
        assert!(pump.sealed_and_drained().unwrap());
        assert_eq!(pump.run_one(Duration::ZERO, |_| panic!("extra")).unwrap(), Outcome::Drained);
        assert!(!receipts.try_retire().unwrap());
        let s = receipts.snapshot().unwrap();
        assert_eq!((s.live,s.cancelled,s.available),(1,1,0));
        // Alternate join order. Do not refund either ticket on cancellation or READY.
        let first = round % 2;
        let mut handles: Vec<_> = workers.into_iter().map(Some).collect();
        for (step,i) in [first,1-first].into_iter().enumerate() {
            tails[i].send(()).unwrap();
            handles[i].take().unwrap().join().unwrap();
            assert!(receipts.settle(&tickets[i]).unwrap());
            assert!(!receipts.settle(&tickets[i]).unwrap());
            assert_eq!(receipts.try_retire().unwrap(),step==1);
            assert!(!peer.try_retire().unwrap());
        }
        assert!(peer.settle(&peer_receipt).unwrap());
        assert!(peer.try_retire().unwrap());
        assert!(receipts.snapshot().unwrap().retired);
    }
    println!("PHYSICAL_SOCKET_TAIL_PASS cases=128 reads=256 joins=256 guest=no");
}
