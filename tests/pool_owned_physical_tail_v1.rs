//! HOST_ONLY actual two socket worker tails behind the owned registry gate.
#[path = "../src/pool_retirement_registry_v1.rs"]
#[allow(dead_code)] // each test binary exercises a subset of the shared module
mod registry;
use registry::Registry;
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    sync::{Barrier, mpsc},
    thread,
    time::Duration,
};
const WAIT: Duration = Duration::from_secs(10);

#[test]
fn actual_socket_tails_block_owned_pool_retirement() {
    for round in 0..64 {
        let r = Registry::new_with_physical_capacity(2, 16, 4, 16, 2).unwrap();
        let peer = Registry::new_with_physical_capacity(1, 8, 2, 8, 1).unwrap();
        let t = [
            r.enroll_physical().unwrap().unwrap(),
            r.enroll_physical().unwrap().unwrap(),
        ];
        let foreign = peer.enroll_physical().unwrap().unwrap();
        assert!(
            r.enroll_physical().unwrap().is_none()
                && !r.settle_physical(&foreign).unwrap()
                && !peer.settle_physical(&t[0]).unwrap()
        );
        let h = r.begin_handler().unwrap();
        let pools = [r.register(1, 8).unwrap(), r.register(1, 8).unwrap()];
        let mut handles = Vec::new();
        let mut releases = Vec::new();
        let mut senders = Vec::new();
        let (ready, seen) = mpsc::channel();
        for (i, pool) in pools.iter().enumerate() {
            let mut work = r.launch(pool, &h).unwrap();
            let (mut reader, writer) = UnixStream::pair().unwrap();
            reader.set_read_timeout(Some(WAIT)).unwrap();
            writer.set_write_timeout(Some(WAIT)).unwrap();
            let (release, tail) = mpsc::channel();
            releases.push(release);
            senders.push(writer);
            let ready = ready.clone();
            handles.push(Some(thread::spawn(move || {
                work.run(|b| reader.read_exact(&mut b[..1]).unwrap())
                    .unwrap();
                work.settle(|b, o| {
                    assert!(o.is_ok());
                    assert_eq!(b[0], 41 + i as u8)
                })
                .unwrap()
                .unwrap();
                ready.send(i).unwrap();
                tail.recv_timeout(WAIT).unwrap();
                drop(reader);
            })));
        }
        r.finish_handler(&h).unwrap();
        r.close().unwrap();
        peer.close().unwrap();
        assert!(
            r.cancel_physical(&t[0]).unwrap()
                && !r.cancel_physical(&t[0]).unwrap()
                && r.enroll_physical().unwrap().is_none()
        );
        for (i, sender) in senders.iter_mut().enumerate() {
            sender.write_all(&[41 + i as u8]).unwrap();
            assert_eq!(seen.recv_timeout(WAIT).unwrap(), i)
        }
        assert!(!r.try_retire().unwrap());
        let s = r.snapshot().unwrap();
        assert_eq!((s.work, s.io_bytes, s.handlers), (0, 0, 0));
        assert!(s.pools.iter().all(|p| p.storage_bytes == 0));
        let s = r.physical_snapshot().unwrap();
        assert_eq!((s.live, s.cancelled, s.available), (1, 1, 0));
        let first = round % 2;
        for (step, i) in [first, 1 - first].into_iter().enumerate() {
            releases[i].send(()).unwrap();
            handles[i].take().unwrap().join().unwrap();
            assert!(r.settle_physical(&t[i]).unwrap() && !r.settle_physical(&t[i]).unwrap());
            assert_eq!(r.try_retire().unwrap(), step == 1);
            assert!(!peer.try_retire().unwrap());
        }
        assert!(peer.settle_physical(&foreign).unwrap() && peer.try_retire().unwrap());
    }
    println!("OWNED_PHYSICAL_TAIL_PASS cases=64 reads=128 joins=128");
}
#[test]
fn seal_admission_races_and_quarantine() {
    for _ in 0..128 {
        let r = Registry::new_with_physical_capacity(1, 8, 2, 8, 1).unwrap();
        let gate = Barrier::new(2);
        thread::scope(|scope| {
            let a = scope.spawn(|| {
                gate.wait();
                r.enroll_physical().unwrap()
            });
            gate.wait();
            r.close().unwrap();
            let early = r.try_retire().unwrap();
            let t = a.join().unwrap();
            assert_eq!(early, t.is_none());
            if let Some(t) = t {
                assert!(r.settle_physical(&t).unwrap())
            }
        });
        assert!(r.try_retire().unwrap() && r.enroll_physical().unwrap().is_none());
    }
    let r = Registry::new_with_physical_capacity(1, 8, 2, 8, 2).unwrap();
    let stale = r.enroll_physical().unwrap().unwrap();
    assert!(r.settle_physical(&stale).unwrap());
    let t = r.enroll_physical().unwrap().unwrap();
    let peer = r.enroll_physical().unwrap().unwrap();
    assert!(!r.settle_physical(&stale).unwrap() && r.quarantine_physical(&t).unwrap());
    assert!(
        !r.settle_physical(&t).unwrap()
            && !r.settle_physical(&peer).unwrap()
            && r.enroll_physical().unwrap().is_none()
    );
    r.close().unwrap();
    assert!(!r.try_retire().unwrap());
    let s = r.physical_snapshot().unwrap();
    assert_eq!((s.live, s.quarantine, s.failed), (1, 1, true));
    let legacy = Registry::new(1, 8, 2, 8).unwrap();
    assert!(legacy.enroll_physical().unwrap().is_none());
    legacy.close().unwrap();
    assert!(legacy.try_retire().unwrap());
    println!("OWNED_PHYSICAL_SEAL_PASS races=128");
}
