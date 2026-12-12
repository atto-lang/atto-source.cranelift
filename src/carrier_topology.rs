//! Advisory topology ranking only. No CPU or memory placement authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Location {
    pub cpu: i32,
    pub package: i32,
    pub core: i32,
    pub l2: i32,
    pub llc: i32,
    pub numa: i32,
}
impl Location {
    pub const UNKNOWN: Self = Self {
        cpu: -1,
        package: -1,
        core: -1,
        l2: -1,
        llc: -1,
        numa: -1,
    };
    fn valid(self) -> bool {
        let ids = [self.package, self.core, self.l2, self.llc, self.numa];
        self.cpu >= -1
            && ids.iter().all(|&v| v >= -1)
            && (self.cpu >= 0 || ids.iter().all(|&v| v == -1))
            && (self.package >= 0 || [self.core, self.l2, self.llc].iter().all(|&v| v == -1))
    }
}
pub fn tier(a: Location, b: Location) -> Option<usize> {
    if !a.valid() || !b.valid() {
        return None;
    }
    let package = a.package >= 0 && a.package == b.package;
    if package && a.core >= 0 && a.core == b.core {
        Some(0)
    } else if package && a.l2 >= 0 && a.l2 == b.l2 {
        Some(1)
    } else if package && a.llc >= 0 && a.llc == b.llc {
        Some(2)
    } else if a.numa >= 0 && a.numa == b.numa {
        Some(3)
    } else {
        Some(4)
    }
}
pub struct Plan {
    peers: Vec<[Vec<usize>; 5]>,
}
impl Plan {
    /// Bound the quadratic planning allocation, never called on dispatch.
    pub fn new(locations: &[Location]) -> Option<Self> {
        if locations.is_empty() || locations.len() > 512 || locations.iter().any(|l| !l.valid()) {
            return None;
        }
        let mut peers = Vec::with_capacity(locations.len());
        for (i, &a) in locations.iter().enumerate() {
            let mut row: [Vec<usize>; 5] = std::array::from_fn(|_| Vec::new());
            for (j, &b) in locations.iter().enumerate() {
                if i != j {
                    row[tier(a, b)?].push(j)
                }
            }
            peers.push(row);
        }
        Some(Self { peers })
    }
    pub fn victim(&self, thief: usize, mut rank: usize, rotation: i32) -> Option<usize> {
        if thief >= self.peers.len() || rank >= self.peers.len() - 1 {
            return None;
        }
        for group in &self.peers[thief] {
            if rank < group.len() {
                return Some(
                    group[(i64::from(rotation) + rank as i64).rem_euclid(group.len() as i64)
                        as usize],
                );
            }
            rank -= group.len();
        }
        None
    }
    pub fn global_victim(&self, thief: usize, rank: usize, rotation: i32) -> Option<usize> {
        if thief >= self.peers.len() || rank >= self.peers.len() - 1 {
            return None;
        }
        let k =
            (i64::from(rotation) + rank as i64).rem_euclid((self.peers.len() - 1) as i64) as usize;
        Some(if k >= thief { k + 1 } else { k })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tier_parity_and_invalid_metadata() {
        let a = Location {
            cpu: 0,
            package: 0,
            core: 10,
            l2: 20,
            llc: 30,
            numa: 0,
        };
        let locations = [
            a,
            Location { cpu: 1, ..a },
            Location {
                cpu: 2,
                core: 11,
                ..a
            },
            Location {
                cpu: 3,
                core: 12,
                l2: 21,
                ..a
            },
            Location {
                cpu: 4,
                core: 13,
                l2: 22,
                llc: 31,
                ..a
            },
            Location {
                cpu: 16,
                package: 1,
                numa: 1,
                ..a
            },
            Location::UNKNOWN,
        ];
        for (i, expected) in [0, 0, 1, 2, 3, 4, 4].iter().enumerate() {
            assert_eq!(tier(a, locations[i]), Some(*expected));
        }
        assert!(Plan::new(&[]).is_none());
        assert!(Plan::new(&[Location { package: -1, ..a }]).is_none());
        assert!(Plan::new(&[Location { cpu: -1, ..a }]).is_none());
        assert!(Plan::new(&vec![Location::UNKNOWN; 513]).is_none());
        let p = Plan::new(&locations).unwrap();
        assert_eq!(p.victim(0, 0, 0), Some(1));
        assert_eq!(p.victim(0, 1, 0), Some(2));
    }
    #[test]
    fn permutations_and_rollover() {
        // Include the maximum 512-lane plan (511 peers).
        for n in (2..=64).chain([512]) {
            let l: Vec<_> = (0..n)
                .map(|i| Location {
                    cpu: i,
                    package: i / 32,
                    core: i / 2,
                    l2: i / 4,
                    llc: i / 16,
                    numa: i / 32,
                })
                .collect();
            let p = Plan::new(&l).unwrap();
            for i in 0..n as usize {
                for r in [i32::MIN, i32::MIN + 1, -1, 0, 1, i32::MAX - 1, i32::MAX] {
                    for global in [false, true] {
                        let mut seen = vec![false; n as usize];
                        for k in 0..(n as usize - 1) {
                            let v = if global {
                                p.global_victim(i, k, r)
                            } else {
                                p.victim(i, k, r)
                            }
                            .unwrap();
                            assert_ne!(i, v);
                            assert!(!seen[v]);
                            seen[v] = true;
                        }
                        assert_eq!(seen.iter().filter(|&&x| x).count(), n as usize - 1);
                    }
                }
            }
        }
    }
    #[test]
    fn global_rotation_reaches_every_peer() {
        for n in 2..=128 {
            let p = Plan::new(&vec![Location::UNKNOWN; n]).unwrap();
            for thief in 0..n {
                let mut seen = vec![false; n];
                for sweep in 0..n {
                    for rank in 0..(n - 1).min(8) {
                        seen[p.global_victim(thief, rank, sweep as i32).unwrap()] = true;
                    }
                }
                assert!(!seen[thief]);
                assert_eq!(seen.iter().filter(|&&x| x).count(), n - 1);
            }
        }
        let p = Plan::new(&[Location::UNKNOWN]).unwrap();
        assert_eq!(p.victim(0, 0, 0), None);
    }
}
