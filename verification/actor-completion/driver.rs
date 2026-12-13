#[allow(dead_code)]
#[path = "../../src/isolate.rs"]
mod isolate;

use isolate::OresVM;
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

unsafe extern "C" {
    fn oreslang_scalar_entry(value: i64, b: i64, c: i64, d: i64, out: *mut i64) -> i32;
}

fn resume(value: i64) -> i64 {
    let mut result = -99;
    // SAFETY: The linked scalar ABI accepts four i64 values and one valid i64 out slot.
    assert_eq!(
        unsafe { oreslang_scalar_entry(value, 0, 0, 0, &mut result) },
        0
    );
    result
}

fn tcp_pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let peer = TcpStream::connect_timeout(&listener.local_addr().unwrap(), WAIT).unwrap();
    let (socket, _) = listener.accept().unwrap();
    socket.set_read_timeout(Some(WAIT)).unwrap();
    (socket, peer)
}

fn read_outcome(socket: &mut TcpStream) -> i64 {
    let mut byte = [0_u8; 1];
    match socket.read(&mut byte) {
        Ok(1) => i64::from(byte[0]),
        Ok(0) => -2,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ) =>
        {
            -1
        }
        other => panic!("unexpected one-byte socket result: {other:?}"),
    }
}

const WAIT: Duration = Duration::from_secs(5);

fn main() {
    let vm = OresVM::new(1).unwrap();
    let tenant = vm.create_isolate("tcp-completion", 2, 3).unwrap();
    vm.start(&tenant).unwrap();
    let peer = vm.register_actor(&tenant, 2).unwrap();
    let reader = vm.register_supervised_actor(&tenant, &peer, 1).unwrap();
    let (mut socket, mut client) = tcp_pair();

    // Real data, read timeout, and EOF each pass through the same AOT entry.
    for (input, expected) in [(Some(41), 42), (None, 0), (None, -1)] {
        let wait = vm.pin_operation(&tenant, &reader).unwrap();
        if let Some(byte) = input {
            client.write_all(&[byte]).unwrap();
        } else if expected == -1 {
            client.shutdown(Shutdown::Write).unwrap();
        } else {
            socket
                .set_read_timeout(Some(Duration::from_millis(30)))
                .unwrap();
        }
        thread::scope(|scope| {
            scope
                .spawn(|| {
                    vm.publish_actor_completion(&tenant, &reader, &wait, read_outcome(&mut socket))
                        .unwrap();
                })
                .join()
                .unwrap();
        });
        assert_eq!(
            vm.invoke_actor_completion(&tenant, &reader, &wait, resume),
            Ok(expected)
        );
        assert!(
            vm.invoke_actor_completion(&tenant, &reader, &wait, resume)
                .is_err()
        );
    }

    let (mut socket, mut client) = tcp_pair();
    let revoked = vm.pin_operation(&tenant, &reader).unwrap();
    let external = vm.pin_operation(&tenant, &reader).unwrap();
    let (published, ready) = channel();
    let (allow_settlement, settle) = channel();
    let receipt = thread::scope(|scope| {
        let (vm, tenant, reader, revoked, external) = (&vm, &tenant, &reader, &revoked, &external);
        let io = scope.spawn(move || {
            let value = read_outcome(&mut socket);
            vm.publish_actor_completion(tenant, reader, revoked, value)
                .unwrap();
            published.send(value).unwrap();
            settle.recv_timeout(WAIT).unwrap();
            vm.retire_operation(tenant, reader, external).unwrap();
        });
        client.write_all(&[41]).unwrap();
        assert_eq!(ready.recv_timeout(WAIT).unwrap(), 41);
        let receipt = vm.stop_actor(tenant, reader).unwrap();
        assert!(!receipt.is_settled());
        assert!(vm.pin_operation(tenant, reader).is_err());
        assert!(
            vm.invoke_actor_completion(tenant, reader, revoked, |_| {
                panic!("revoked READY entered emitted code")
            })
            .is_err()
        );

        let peer_pin = vm.pin_operation(tenant, &peer).unwrap();
        vm.publish_actor_completion(tenant, &peer, &peer_pin, 41)
            .unwrap();
        assert_eq!(
            vm.invoke_actor_completion(tenant, &peer, &peer_pin, resume),
            Ok(42)
        );
        vm.retire_operation(tenant, reader, revoked).unwrap();
        assert_eq!(vm.snapshot(tenant).unwrap().active_pins, 1);
        assert!(!receipt.is_settled());
        let debt=vm.snapshot_shutdown_debt(tenant).unwrap();
        assert_eq!((debt.pending_pins,debt.ready_pins,debt.claimed_pins,debt.pending_terminals,debt.ready_terminals),(1,0,0,1,0));
        assert!(!debt.can_complete());
        assert_eq!(vm.take_supervisor_terminal(tenant, &peer).unwrap(), None);
        assert!(vm.stop_actor(tenant, &peer).is_err());
        assert!(vm.register_actor(tenant, 1).is_err());
        allow_settlement.send(()).unwrap();
        io.join().unwrap();
        receipt
    });
    assert!(receipt.is_settled());
    assert_eq!(vm.snapshot(&tenant).unwrap().active_pins, 0);
    let debt=vm.snapshot_shutdown_debt(&tenant).unwrap();
    assert_eq!((debt.pending_terminals,debt.ready_terminals),(0,1));

    let successor = vm.register_supervised_actor(&tenant, &peer, 1).unwrap();
    assert_eq!(
        vm.take_supervisor_terminal(&tenant, &successor).unwrap(),
        None
    );
    let terminal = vm
        .take_supervisor_terminal(&tenant, &peer)
        .unwrap()
        .unwrap();
    assert_eq!(terminal.child_id, 1);
    assert_eq!(vm.take_supervisor_terminal(&tenant, &peer).unwrap(), None);
    let next = vm.pin_operation(&tenant, &successor).unwrap();
    for stale in [&revoked, &external] {
        assert!(
            vm.publish_actor_completion(&tenant, &successor, stale, 5)
                .is_err()
        );
        assert!(
            vm.invoke_actor_completion(&tenant, &successor, stale, resume)
                .is_err()
        );
        assert!(vm.retire_operation(&tenant, &successor, stale).is_err());
    }
    assert!(
        vm.publish_actor_completion(&tenant, &reader, &next, 5)
            .is_err()
    );
    assert!(vm.stop_actor(&tenant, &reader).is_err());
    vm.publish_actor_completion(&tenant, &successor, &next, 41)
        .unwrap();
    assert_eq!(
        vm.invoke_actor_completion(&tenant, &successor, &next, resume),
        Ok(42)
    );
    vm.begin_shutdown(&tenant).unwrap();
    assert!(vm.stop_actor(&tenant, &successor).unwrap().is_settled());
    assert!(vm.retire_actor(&tenant, &peer).is_err());
    let next_terminal = vm
        .take_supervisor_terminal(&tenant, &peer)
        .unwrap()
        .unwrap();
    assert_eq!(next_terminal.child_id, terminal.child_id);
    assert!(next_terminal.child_epoch > terminal.child_epoch);
    assert_eq!(vm.take_supervisor_terminal(&tenant, &peer).unwrap(), None);
    assert!(vm.stop_actor(&tenant, &peer).unwrap().is_settled());
    assert!(vm.snapshot_shutdown_debt(&tenant).unwrap().can_complete());
    vm.complete_shutdown(&tenant).unwrap();
    vm.destroy(&tenant).unwrap();
    println!("ATTO_CRANELIFT_AOT_TCP_COMPLETION_PASS");
    println!("ATTO_CRANELIFT_SUPERVISOR_TERMINAL_PASS");
    println!("ATTO_CRANELIFT_SHUTDOWN_DEBT_PASS");
}
