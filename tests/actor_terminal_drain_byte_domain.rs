//! Complete byte-domain refinement of the host reducer, not runtime cleanup proof.
#[path = "../src/actor_terminal_drain.rs"]
mod actor_terminal_drain;
use actor_terminal_drain::ActorTerminalDrainGate;

const NEXT: [[i8; 6]; 6] = [
    [1, -1, -1, -1, -1, -1],
    [-1, 2, 5, -1, -1, -1],
    [-1, -1, -1, 3, -1, -1],
    [-1, -1, -1, -1, 4, 5],
    [-1; 6],
    [-1; 6],
];
const PREFIXES: [&[u8]; 6] = [&[], &[0], &[0, 1], &[0, 1, 3], &[0, 1, 3, 4], &[0, 2]];

#[test]
fn all_state_event_bytes() {
    let mut accepted = 0;
    for (state, prefix) in PREFIXES.iter().enumerate() {
        let mut representative = ActorTerminalDrainGate::new();
        for &event in *prefix {
            assert!(representative.apply(event));
        }
        assert_eq!(representative.phase() as usize, state);
        for event in 0..=u8::MAX {
            let mut gate = representative;
            let expected = if event < 6 {
                NEXT[state][event as usize]
            } else {
                -1
            };
            let target = if expected < 0 {
                state
            } else {
                expected as usize
            };
            assert_eq!(
                gate.apply(event),
                expected >= 0,
                "state={state} event={event}"
            );
            assert_eq!(gate.phase() as usize, target);
            assert_eq!(gate.refundable(), target == 4);
            accepted += usize::from(expected >= 0);
        }
    }
    assert_eq!(accepted, 6);
    println!(
        "PASS terminal drain: 1536 state/event pairs; 1500 out-of-domain pairs; 6 accepted transitions"
    );
}

// Shared prefix-language oracle, identical in Rust and Cranelift.
#[test]
fn bounded_histories_against_prefix_language() {
    let words: [&[u8]; 3] = [&[0, 1, 3, 4], &[0, 1, 3, 5], &[0, 2]];
    let domain = [0u8, 1, 2, 3, 4, 5, 255];
    let (mut histories, mut steps, mut terminal, mut refunds) = (0usize, 0usize, 0usize, 0usize);
    for length in 0..=7u32 {
        for mut code in 0..domain.len().pow(length) {
            let mut gate = ActorTerminalDrainGate::new();
            let mut accepted = [0u8; 4];
            let mut used = 0usize;
            for _ in 0..length {
                let event = domain[code % domain.len()];
                code /= domain.len();
                let admit = words.iter().any(|word| {
                    word.len() > used && word.starts_with(&accepted[..used]) && word[used] == event
                });
                assert_eq!(gate.apply(event), admit);
                if admit {
                    accepted[used] = event;
                    used += 1;
                }
                let phase = match &accepted[..used] {
                    [] => 0,
                    [0] => 1,
                    [0, 1] => 2,
                    [0, 1, 3] => 3,
                    [0, 1, 3, 4] => 4,
                    [0, 2] | [0, 1, 3, 5] => 5,
                    other => panic!("invalid accepted prefix: {other:?}"),
                };
                assert_eq!(gate.phase() as u8, phase);
                assert_eq!(gate.refundable(), phase == 4);
                steps += 1;
            }
            histories += 1;
            terminal += usize::from(matches!(gate.phase() as u8, 4 | 5));
            refunds += usize::from(gate.refundable());
        }
    }
    assert_eq!(
        (histories, steps, terminal, refunds),
        (960800, 6565468, 208149, 7422)
    );
    println!(
        "PASS bounded histories histories={histories} steps={steps} terminal={terminal} refunds={refunds}"
    );
}
