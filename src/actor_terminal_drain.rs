//! Host-side terminal drain reducer. The caller serializes events and
//! authenticates receipts. Confirmation is not allocator-release authority.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Phase {
    Waiting = 0,
    Draining = 1,
    Drained = 2,
    Reclaiming = 3,
    Confirmed = 4,
    Quarantined = 5,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ActorTerminalDrainGate {
    phase: Phase,
}

impl Default for ActorTerminalDrainGate {
    fn default() -> Self {
        Self::new()
    }
}

impl ActorTerminalDrainGate {
    pub const fn new() -> Self {
        Self {
            phase: Phase::Waiting,
        }
    }

    pub const fn phase(&self) -> Phase {
        self.phase
    }

    pub fn refundable(&self) -> bool {
        self.phase == Phase::Confirmed
    }

    /// Returns false without mutation for any invalid or out-of-order event.
    pub fn apply(&mut self, event: u8) -> bool {
        self.phase = match (self.phase, event) {
            (Phase::Waiting, 0) => Phase::Draining,
            (Phase::Draining, 1) => Phase::Drained,
            (Phase::Draining, 2) => Phase::Quarantined,
            (Phase::Drained, 3) => Phase::Reclaiming,
            (Phase::Reclaiming, 4) => Phase::Confirmed,
            (Phase::Reclaiming, 5) => Phase::Quarantined,
            _ => return false,
        };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEXT: [[i8; 6]; 6] = [
        [1, -1, -1, -1, -1, -1],
        [-1, 2, 5, -1, -1, -1],
        [-1, -1, -1, 3, -1, -1],
        [-1, -1, -1, -1, 4, 5],
        [-1; 6],
        [-1; 6],
    ];

    #[test]
    fn exhaustive_histories() {
        let mut checks = 0;
        for history in 0..279936 {
            let mut code = history;
            let mut state = 0;
            let mut gate = ActorTerminalDrainGate::new();
            for _ in 0..7 {
                let event = (code % 6) as u8;
                code /= 6;
                let target = NEXT[state][event as usize];
                assert_eq!(gate.apply(event), target >= 0);
                if target >= 0 {
                    state = target as usize;
                }
                assert_eq!(gate.phase() as usize, state);
                assert_eq!(gate.refundable(), state == 4);
                assert!(!gate.apply(255));
                checks += 4;
            }
        }
        assert_eq!(checks, 7838208);
        println!("PASS RUST_TERMINAL_DRAIN histories=279936 transitions=1959552 checks={checks}");
    }
}
