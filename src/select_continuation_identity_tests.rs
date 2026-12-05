//! Actual host fence receipts. Boolean outcome profile, not a .NET or guest claim.
use super::{Execution, Fence};
use std::io::{BufWriter, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Barrier, Mutex};
use std::thread;

const SCENARIOS: [(bool, [&str; 3]); 15] = [
    (false, ["claim0", "cancel0", "close"]),
    (false, ["claim0", "claim0", "advance"]),
    (false, ["claim0", "claim1", "close"]),
    (false, ["claim0", "advance", "close"]),
    (false, ["advance", "advance", "cancel1"]),
    (false, ["cancel0", "cancel1", "advance"]),
    (true, ["release", "close", "ready"]),
    (true, ["release", "advance", "claim1"]),
    (true, ["release", "advance", "close"]),
    (true, ["close", "ready", "claim1"]),
    (false, ["close", "close", "ready"]),
    (true, ["release", "cancel1", "claim1"]),
    (true, ["claim1", "release", "release"]),
    (false, ["claim0", "release", "close"]),
    (true, ["release", "release", "advance"]),
];
const ORDERS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];

fn history(
    preclaim: bool,
    ops: [&str; 3],
    order: Option<[usize; 3]>,
    forced: bool,
    round: usize,
    out: &mut dyn Write,
) -> bool {
    let f = Fence::new(1, 2).unwrap();
    let tickets = [f.register(1).unwrap(), f.register(1).unwrap()];
    let original = Mutex::new(if preclaim {
        Some(f.claim(&tickets[0]).unwrap())
    } else {
        None
    });
    let clock = AtomicUsize::new(0);
    let start = Barrier::new(3);
    let entered = Barrier::new(3);
    let invoke = |i: usize| {
        if order.is_none() {
            start.wait();
        }
        for _ in 0..(round + 7 * i) % 11 {
            thread::yield_now();
        }
        let begin = clock.fetch_add(1, Ordering::SeqCst);
        if forced {
            entered.wait();
        }
        let mut claim: Option<Execution> = None;
        let result = match ops[i] {
            "claim0" | "claim1" => {
                claim = f.claim(&tickets[usize::from(ops[i] == "claim1")]);
                claim.is_some()
            }
            "cancel0" | "cancel1" => tickets[usize::from(ops[i] == "cancel1")].close(),
            "close" => f.close(),
            "advance" => f.advance(1).unwrap(),
            // The adapter serializes access to the single owned original Option.
            // It does not serialize peer claims, closes, or advances.
            "release" => {
                let mut slot = original.lock().unwrap();
                let existed = slot.is_some();
                drop(slot.take());
                existed
            }
            "ready" => f.retirement_ready(),
            _ => unreachable!(),
        };
        let end = clock.fetch_add(1, Ordering::SeqCst);
        (i, begin, end, result, claim)
    };
    let mut results = thread::scope(|scope| {
        if let Some(order) = order {
            order
                .into_iter()
                .map(|i| scope.spawn(move || invoke(i)).join().unwrap())
                .collect::<Vec<_>>()
        } else {
            let workers = [0, 1, 2].map(|i| scope.spawn(move || invoke(i)));
            workers.into_iter().map(|w| w.join().unwrap()).collect()
        }
    });
    results.sort_by_key(|x| x.0);
    assert_eq!(clock.load(Ordering::SeqCst), 6);
    let original_active = original.lock().unwrap().is_some();
    // Test-only child module reads actual protected state under its own lock.
    let (pending, running, generation, closed) = {
        let s = f.state.lock().unwrap();
        (
            [s.matches(&tickets[0]), s.matches(&tickets[1])],
            s.executing,
            s.generation,
            s.closed,
        )
    };
    assert_eq!(
        f.counts(),
        (pending.iter().filter(|&&p| p).count(), running)
    );
    assert_eq!(
        running,
        usize::from(original_active) + results.iter().filter(|x| x.4.is_some()).count()
    );
    assert_eq!(
        f.retirement_ready(),
        closed && running == 0 && !pending[0] && !pending[1]
    );
    let full =
        results.iter().map(|x| x.1).max().unwrap() < results.iter().map(|x| x.2).min().unwrap();
    if forced {
        assert!(full);
    }
    if order.is_some() {
        assert!(!full);
    }
    write!(
        out,
        "{{\"schema\":\"atto.completion.history.v1\",\"preclaim\":{preclaim},\"events\":["
    )
    .unwrap();
    for (i, begin, end, result, _) in &results {
        if *i != 0 {
            write!(out, ",").unwrap();
        }
        write!(
            out,
            "{{\"op\":\"{}\",\"begin\":{begin},\"end\":{end},\"result\":{result}}}",
            ops[*i]
        )
        .unwrap();
    }
    writeln!(out, "],\"final\":{{\"pending\":[{},{}],\"running\":{running},\"generation\":{generation},\"closed\":{closed},\"original_active\":{original_active}}}}}",pending[0],pending[1]).unwrap();
    f.close();
    drop(original);
    drop(results);
    assert!(f.retirement_ready());
    full
}

#[test]
fn actual_identity_receipts() {
    let Some(path) = std::env::var_os("ATTO_COMPLETION_RECEIPTS") else {
        // The independent external receipt checker is required for this lane.
        // Ordinary cargo test does not silently claim qualification.
        eprintln!("identity receipt lane requires ATTO_COMPLETION_RECEIPTS");
        return;
    };
    let mut out = BufWriter::new(std::fs::File::create(path).unwrap());
    let mut histories = 0;
    let mut forced_count = 0;
    for (i, (pre, ops)) in SCENARIOS.into_iter().enumerate() {
        for round in 0..256 {
            let full = history(pre, ops, None, i >= 12, round, &mut out);
            if i >= 12 {
                assert!(full);
                forced_count += 1;
            }
            histories += 1;
        }
        for order in ORDERS {
            history(pre, ops, Some(order), false, 0, &mut out);
            histories += 1;
        }
    }
    out.flush().unwrap();
    assert_eq!((histories, forced_count), (3930, 768));
    println!(
        "CRANELIFT_IDENTITY_RECEIPTS_PASS histories=3930 operations=11790 forced_overlap=768 ordered=90"
    );
}
