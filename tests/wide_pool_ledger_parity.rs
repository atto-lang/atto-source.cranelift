// Actual host ledger, same wide-pool scenario as JS/C++. No allocator claim.
#[path = "../src/multi_pool_reservation_ledger_v1.rs"]
mod actual;
use actual::{Ledger, LedgerError, Receipt};
type L = Ledger<64, 8>;
type R<'a> = Receipt<'a, 64, 8>;
type Req = [Option<u64>; 64];
fn request(c: &[u64; 64], p: usize, q: usize, zero: bool) -> Req {
    let mut r = [None; 64];
    r[p] = Some(if zero { 0 } else { c[p] });
    r[q] = Some(if zero { 0 } else { c[q] });
    r
}
#[test]
fn wide_ledger_parity() {
    let cap = std::array::from_fn(|i| [0, 1, 17, u64::MAX][i % 4]);
    let (mut checks, mut admits, mut denials, mut releases, mut rejected) = (0, 0, 0, 0, 0);
    for round in 0..256 {
        let l = L::new(cap);
        let peer = L::new(cap);
        let mut active: Vec<(R<'_>, Req, bool)> = Vec::new();
        macro_rules! check {
            () => {{
                let mut expected = [0u128; 64];
                for (_, r, live) in &active {
                    if *live {
                        for p in 0..64 {
                            expected[p] += u128::from(r[p].unwrap_or(0));
                        }
                    }
                }
                assert_eq!(l.used().unwrap().map(u128::from), expected);
                assert_eq!(peer.used().unwrap(), [0; 64]);
                checks += 1;
            }};
        }
        macro_rules! admit {
            ($r:expr) => {{
                let r = $r;
                let h = l.reserve(r).expect("admit");
                active.push((h, r, true));
                admits += 1;
                check!();
                active.len() - 1
            }};
        }
        macro_rules! deny {
            ($r:expr) => {{
                assert_eq!(l.reserve($r).unwrap_err(), LedgerError::Exhausted);
                denials += 1;
                check!();
            }};
        }
        macro_rules! release {
            ($i:expr) => {{
                let i = $i;
                assert!(active[i].2);
                l.acknowledge_reclaim(&active[i].0).unwrap();
                active[i].2 = false;
                releases += 1;
                check!();
            }};
        }
        macro_rules! reject {
            ($who:expr,$i:expr) => {{
                assert_eq!(
                    $who.acknowledge_reclaim(&active[$i].0),
                    Err(LedgerError::InvalidReceipt)
                );
                rejected += 1;
                check!();
            }};
        }
        let mut bad = request(&cap, 1, 0, true);
        bad[0] = Some(1);
        deny!(bad);
        let probe = admit!(request(&cap, 3, 35, false));
        deny!(request(&cap, 3, 36, false));
        release!(probe);
        let mut old = Vec::new();
        let mut fresh = Vec::new();
        for i in 0..8 {
            let p = (round * 7 + i * 5) % 64;
            old.push(admit!(request(&cap, p, (p + 32) % 64, false)));
        }
        deny!(request(&cap, 0, 32, true));
        for &i in &old {
            reject!(peer, i);
        }
        for i in (0..8).step_by(2) {
            release!(old[i]);
        }
        for i in (0..8).step_by(2) {
            let p = (round * 7 + i * 5) % 64;
            fresh.push(admit!(request(&cap, p, (p + 32) % 64, i % 4 == 0)));
            reject!(l, old[i]);
        }
        deny!(request(&cap, 0, 32, true));
        for i in (0..8).rev().filter(|i| i % 2 == 1) {
            release!(old[i]);
        }
        for &i in fresh.iter().rev() {
            release!(i);
        }
        for &i in old.iter().chain(fresh.iter()) {
            reject!(l, i);
        }
        assert!(active.iter().all(|x| !x.2));
        check!();
    }
    assert_eq!(
        (checks, admits, denials, releases, rejected),
        (14080, 3328, 1024, 3328, 6144)
    );
    println!(
        "WIDE_LEDGER_PARITY_PASS checks={checks} admits={admits} denials={denials} releases={releases} rejected={rejected}"
    );
}
