// Bounded concurrent refinement of the production host fence.
// Each worker owns its claimed execution; no guest or scheduler claim.
#[path = "../src/select_continuation_fence.rs"]
mod fence;
use fence::{Execution, Fence};
use std::sync::Barrier;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

#[derive(Clone, Copy, Debug)]
enum Op {
    Claim(usize),
    Cancel(usize),
    Close,
    Advance,
    Release,
    Ready,
}
use Op::*;

#[derive(Clone, Copy, Debug)]
struct Event {
    op: Op,
    begin: usize,
    end: usize,
    result: bool,
}
#[derive(Clone, Copy, Debug)]
struct State {
    pending: [bool; 2],
    running: usize,
    generation: u64,
    closed: bool,
}
impl State {
    fn new(held: bool) -> Self {
        Self {
            pending: [!held, true],
            running: held as usize,
            generation: 1,
            closed: false,
        }
    }
    fn ready(self) -> bool {
        self.closed && self.running == 0 && !self.pending[0] && !self.pending[1]
    }
    fn apply(&mut self, op: Op) -> bool {
        match op {
            Claim(i) | Cancel(i) => {
                if !self.pending[i] {
                    return false;
                }
                self.pending[i] = false;
                if matches!(op, Claim(_)) {
                    self.running += 1;
                }
                true
            }
            Close => {
                if self.closed {
                    return false;
                }
                self.closed = true;
                self.pending = [false; 2];
                true
            }
            Advance => {
                if self.closed || self.generation != 1 || self.running != 0 {
                    return false;
                }
                self.generation += 1;
                self.pending = [false; 2];
                true
            }
            Release => {
                if self.running == 0 {
                    return false;
                }
                self.running -= 1;
                true
            }
            Ready => self.ready(),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Observation {
    pending: [bool; 2],
    running: usize,
    ready: bool,
    close: bool,
}
impl From<State> for Observation {
    fn from(s: State) -> Self {
        Self {
            pending: s.pending,
            running: s.running,
            ready: s.ready(),
            close: !s.closed,
        }
    }
}
fn linearizable(initial: State, events: &[Event; 3], observed: Observation) -> bool {
    const ORDERS: [[usize; 3]; 6] = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    ORDERS.iter().any(|order| {
        for i in 0..3 {
            for j in i + 1..3 {
                if events[order[j]].end < events[order[i]].begin {
                    return false;
                }
            }
        }
        let mut state = initial;
        for i in order {
            if state.apply(events[*i].op) != events[*i].result {
                return false;
            }
        }
        Observation::from(state) == observed
    })
}

const SCENARIOS: [(bool, [Op; 3]); 12] = [
    (false, [Claim(0), Cancel(0), Close]),
    (false, [Claim(0), Claim(0), Advance]),
    (false, [Claim(0), Claim(1), Close]),
    (false, [Claim(0), Advance, Close]),
    (false, [Advance, Advance, Cancel(1)]),
    (false, [Cancel(0), Cancel(1), Advance]),
    (true, [Release, Close, Ready]),
    (true, [Release, Advance, Claim(1)]),
    (true, [Release, Advance, Close]),
    (true, [Close, Ready, Claim(1)]),
    (false, [Close, Close, Ready]),
    (true, [Release, Cancel(1), Claim(1)]),
];

fn history(held: bool, ops: [Op; 3], round: usize) -> usize {
    let f = Fence::new(1, 2).unwrap();
    let tickets = [f.register(1).unwrap(), f.register(1).unwrap()];
    let mut original = if held {
        Some(f.claim(&tickets[0]).unwrap())
    } else {
        None
    };
    // Only the release worker receives the preclaimed lease.
    let start = Barrier::new(3);
    let clock = AtomicUsize::new(0);
    let outputs = thread::scope(|scope| {
        let mut workers = Vec::new();
        for (i, op) in ops.into_iter().enumerate() {
            let mut preclaimed = if matches!(op, Release) {
                original.take()
            } else {
                None
            };
            let (f, tickets, start, clock) = (&f, &tickets, &start, &clock);
            workers.push(scope.spawn(move || {
                start.wait();
                for _ in 0..(round + i * 7) % 11 {
                    thread::yield_now();
                }
                let begin = clock.fetch_add(1, Ordering::SeqCst);
                if (round + i).is_multiple_of(3) {
                    thread::yield_now();
                }
                let mut claim: Option<Execution> = None;
                let result = match op {
                    Claim(j) => {
                        claim = f.claim(&tickets[j]);
                        claim.is_some()
                    }
                    Cancel(j) => tickets[j].close(),
                    Close => f.close(),
                    Advance => f.advance(1).unwrap(),
                    Release => {
                        let existed = preclaimed.is_some();
                        drop(preclaimed.take());
                        existed
                    }
                    Ready => f.retirement_ready(),
                };
                let end = clock.fetch_add(1, Ordering::SeqCst);
                (
                    Event {
                        op,
                        begin,
                        end,
                        result,
                    },
                    claim,
                )
            }));
        }
        workers
            .into_iter()
            .map(|w| w.join().unwrap())
            .collect::<Vec<_>>()
    });
    let events = [outputs[0].0, outputs[1].0, outputs[2].0];
    let (pending_count, running) = f.counts();
    let ready = f.retirement_ready();
    assert_eq!(
        running,
        original.is_some() as usize + outputs.iter().filter(|o| o.1.is_some()).count()
    );
    // Probe pending identities with actual cancellation after all concurrent calls.
    let pending = [tickets[0].close(), tickets[1].close()];
    assert_eq!(pending_count, pending.iter().filter(|&&p| p).count());
    let observed = Observation {
        pending,
        running,
        ready,
        close: f.close(),
    };
    assert!(
        linearizable(State::new(held), &events, observed),
        "{events:?} {observed:?}"
    );
    let mut overlaps = 0;
    for i in 0..3 {
        for j in i + 1..3 {
            if events[i].begin < events[j].end && events[j].begin < events[i].end {
                overlaps += 1;
            }
        }
    }
    drop(original);
    drop(outputs);
    assert!(f.retirement_ready());
    overlaps
}
fn event(op: Op, begin: usize, end: usize, result: bool) -> Event {
    Event {
        op,
        begin,
        end,
        result,
    }
}
#[test]
fn concurrent_completion_history() {
    let initial = State::new(false);
    let final_state = Observation {
        pending: [false; 2],
        running: 1,
        ready: false,
        close: false,
    };
    assert!(!linearizable(
        initial,
        &[
            event(Claim(0), 0, 4, true),
            event(Cancel(0), 1, 5, true),
            event(Close, 2, 3, true),
        ],
        final_state,
    ));
    assert!(!linearizable(
        initial,
        &[
            event(Close, 0, 1, true),
            event(Claim(0), 2, 3, true),
            event(Cancel(1), 4, 5, false),
        ],
        final_state,
    ));
    assert!(linearizable(
        initial,
        &[
            event(Claim(0), 0, 1, true),
            event(Close, 2, 3, true),
            event(Cancel(1), 4, 5, false),
        ],
        final_state,
    ));
    assert!(!linearizable(
        State::new(true),
        &[
            event(Close, 0, 1, true),
            event(Ready, 2, 3, true),
            event(Release, 4, 5, true),
        ],
        Observation {
            pending: [false; 2],
            running: 0,
            ready: true,
            close: false,
        },
    ));
    let mut overlaps = 0;
    for (held, ops) in SCENARIOS {
        for round in 0..256 {
            overlaps += history(held, ops, round);
        }
    }
    assert!(overlaps > 0);
    println!(
        "CRANELIFT_CONCURRENT_HISTORY_PASS histories=3072 operations=9216 overlapping_pairs={overlaps} mutation_controls=3 positive_controls=1"
    );
}
