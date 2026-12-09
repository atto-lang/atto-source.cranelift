// Replay independent sequential oracle against actual Rust native host queue.
#[path = "../src/ready_lanes_host.rs"]
mod ready_lanes_host;

use ready_lanes_host::{ReadyLanes, Ticket};
use std::io::{self, BufRead};

fn main() {
    let q = ReadyLanes::<8, 4, 2>::new([0, 0, 1, 1], 2);
    let mut rows = 0;
    for line in io::stdin().lock().lines() {
        let line = line.expect("trace read");
        let fields: Vec<u64> = line
            .split_whitespace()
            .map(|s| s.parse().expect("trace integer"))
            .collect();
        assert_eq!(fields.len(), 6);
        let actor = usize::try_from(fields[1]).unwrap();
        let from = usize::try_from(fields[3]).unwrap();
        let to = usize::try_from(fields[4]).unwrap();
        let t = Ticket { actor, generation: fields[2] };
        let actual = match fields[0] {
            0 => q.enqueue(actor, from).map_or(0, |v| v.generation),
            1 => u64::from(q.transfer(t, from, to)),
            2 => u64::from(q.claim(t, from)),
            3 => u64::from(q.cancel(t)),
            4 => u64::from(q.finish(t, from)),
            5 => q.peek_tail(from).map_or(0, |v| v.generation * 16 + v.actor as u64 + 1),
            _ => panic!("unknown operation"),
        };
        assert_eq!(actual, fields[5], "trace row {rows}");
        assert!(q.invariant(), "queue invariant at row {rows}");
        rows += 1;
    }
    assert_eq!(rows, 50_000);
    println!("READY_LANE_TRACE_PASS rows=50000");
}
