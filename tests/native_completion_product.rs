// Same bounded three-ticket projection as Forge #496 and LLVM #1319.
#[path = "../src/select_continuation_fence.rs"]
mod select_continuation_fence;
use select_continuation_fence::{Execution, Fence};
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Pending,
    Running,
    Retired,
    Cancelled,
}
use Phase::*;
#[test]
fn native_completion_product() {
    let (
        mut histories,
        mut steps,
        mut claims,
        mut cancellations,
        mut releases,
        mut advances,
        mut blocked_advances,
        mut closes,
        mut denials,
        mut retained_closed,
    ) = (0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
    for mut word in 0..11u32.pow(5) {
        let f = Fence::new(1, 3).unwrap();
        let tickets = [
            f.register(1).unwrap(),
            f.register(1).unwrap(),
            f.register(1).unwrap(),
        ];
        let mut leases: [Option<Execution>; 3] = [None, None, None];
        let mut p = [Pending; 3];
        let mut closed = false;
        let mut generation = 1;
        let verify =
            |p: &[Phase; 3], closed: bool, leases: &[Option<Execution>; 3], retained: &mut u64| {
                let pending = p.iter().filter(|&&x| x == Pending).count();
                let running = p.iter().filter(|&&x| x == Running).count();
                assert_eq!(f.counts(), (pending, running));
                assert!(pending + running <= 3);
                assert_eq!(f.retirement_ready(), closed && running == 0);
                for i in 0..3 {
                    assert_eq!(leases[i].is_some(), p[i] == Running);
                    if let Some(l) = &leases[i] {
                        assert_eq!(l.generation(), 1);
                    }
                }
                if closed && running > 0 {
                    *retained += 1;
                }
            };
        verify(&p, closed, &leases, &mut retained_closed);
        for _ in 0..5 {
            let op = (word % 11) as usize;
            word /= 11;
            match op {
                0..=2 => {
                    let i = op;
                    let accepted = p[i] == Pending;
                    let l = f.claim(&tickets[i]);
                    assert_eq!(l.is_some(), accepted);
                    if accepted {
                        leases[i] = l;
                        p[i] = Running;
                        claims += 1;
                    } else {
                        denials += 1;
                    }
                }
                3..=5 => {
                    let i = op - 3;
                    let accepted = p[i] == Pending;
                    assert_eq!(tickets[i].close(), accepted);
                    if accepted {
                        p[i] = Cancelled;
                        cancellations += 1;
                    } else {
                        denials += 1;
                    }
                }
                6..=8 => {
                    let i = op - 6;
                    let accepted = p[i] == Running;
                    assert_eq!(leases[i].take().is_some(), accepted);
                    if accepted {
                        p[i] = Retired;
                        releases += 1;
                    } else {
                        denials += 1;
                    }
                }
                9 => {
                    assert_eq!(f.close(), !closed);
                    if !closed {
                        closed = true;
                        for x in &mut p {
                            if *x == Pending {
                                *x = Cancelled;
                            }
                        }
                        closes += 1;
                    } else {
                        denials += 1;
                    }
                }
                10 => {
                    let running = p.contains(&Running);
                    let accepted = !closed && !running;
                    assert_eq!(f.advance(generation), Ok(accepted));
                    if accepted {
                        generation += 1;
                        for x in &mut p {
                            if *x == Pending {
                                *x = Cancelled;
                            }
                        }
                        advances += 1;
                    } else {
                        denials += 1;
                        if !closed && running {
                            blocked_advances += 1;
                        }
                    }
                }
                _ => unreachable!(),
            }
            steps += 1;
            verify(&p, closed, &leases, &mut retained_closed);
        }
        let _ = f.close();
        closed = true;
        for x in &mut p {
            if *x == Pending {
                *x = Cancelled;
            }
        }
        verify(&p, closed, &leases, &mut retained_closed);
        for i in 0..3 {
            assert_eq!(leases[i].take().is_some(), p[i] == Running);
            if p[i] == Running {
                p[i] = Retired;
            }
            verify(&p, closed, &leases, &mut retained_closed);
        }
        assert!(f.retirement_ready());
        histories += 1;
    }
    assert_eq!(
        (
            histories,
            steps,
            claims,
            cancellations,
            releases,
            advances,
            blocked_advances,
            closes,
            denials,
            retained_closed
        ),
        (
            161051, 805255, 111429, 111429, 25224, 41887, 19164, 61051, 454235, 188384
        )
    );
    println!(
        "NATIVE_COMPLETION_PRODUCT_PASS histories={histories} steps={steps} claims={claims} cancellations={cancellations} releases={releases} advances={advances} blocked_advances={blocked_advances} closes={closes} denials={denials} retained_closed={retained_closed}"
    );
}
