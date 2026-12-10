//! Complete byte-domain refinement of the host reducer, not runtime cleanup proof.
#[path = "../src/actor_terminal_drain.rs"]
mod actor_terminal_drain;
use actor_terminal_drain::ActorTerminalDrainGate;

const NEXT: [[i8; 6]; 6] = [
    [1,-1,-1,-1,-1,-1], [-1,2,5,-1,-1,-1],
    [-1,-1,-1,3,-1,-1], [-1,-1,-1,-1,4,5],
    [-1;6], [-1;6],
];
const PREFIXES: [&[u8]; 6] = [&[], &[0], &[0,1], &[0,1,3], &[0,1,3,4], &[0,2]];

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
            let expected = if event < 6 { NEXT[state][event as usize] } else { -1 };
            let target = if expected < 0 { state } else { expected as usize };
            assert_eq!(gate.apply(event), expected >= 0, "state={state} event={event}");
            assert_eq!(gate.phase() as usize, target);
            assert_eq!(gate.refundable(), target == 4);
            accepted += usize::from(expected >= 0);
        }
    }
    assert_eq!(accepted, 6);
    println!("PASS terminal drain: 1536 state/event pairs; 1500 out-of-domain pairs; 6 accepted transitions");
}
