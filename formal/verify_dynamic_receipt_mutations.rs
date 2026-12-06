// Port of shared conformance #1450. Abstract models, not implementation refinement.
use std::{fs, io::Write, process::{Command, Stdio}};
type Mutation = (&'static str, &'static str, &'static str, usize);
type Model = (&'static str, &'static str, usize, usize, &'static [Mutation]);
const MODELS: &[Model] = &[
    ("formal/ReceiptAdmissionRetirementInduction.smt2", "a52759de94f1843e4fc2d6946185087ace541f5e", 13, 9, &[
        ("late_admit", "(and (not (closed s)) (= (phase s) 0))", "(= (phase s) 0)", 10),
        ("readmit", "(and (not (closed s)) (= (phase s) 0))", "(not (closed s))", 2),
        ("lost_completion", "(ite failure 3 2)", "(phase s)", 3),
        ("lost_callback_credit", "(ite (= (owner s) 0) (err s) (credit s))", "(credit s)", 4),
        ("duplicate_credit", "(define-fun duplicate ((s State)) State s)", "(define-fun duplicate ((s State)) State (mk (closed s) (published s) (phase s) (owner s) (+ (credit s) 1)))", 5),
        ("lost_snapshot", "(ite (and (> (phase s) 0) (= (owner s) 0)) 2 (owner s))", "(owner s)", 6),
        ("early_publish", "(and (closed s) (not (published s)) (distinct (phase s) 1))", "(and (closed s) (not (published s)))", 7),
        ("lost_publish_credit", "(ite (= (owner s) 2) (err s) (credit s))", "(credit s)", 7),
    ]),
    ("formal/PhysicalReceiptDiagnosticBitvectors.smt2", "d5f9ec177259a72443e11af05544d32953cc6334", 10, 6, &[
        ("lost_retained_increment", "(ite (bvult k cap) (bvadd k (_ bv1 7)) k)", "k", 3),
        ("retention_over_capacity", "(ite (bvult k cap) (bvadd k (_ bv1 7)) k)", "(ite (bvule k cap) (bvadd k (_ bv1 7)) k)", 2),
        ("early_suppression", "(and (= k cap) (bvult s limit))", "(bvult s limit)", 2),
        ("unchecked_suppression", "(and (= k cap) (bvult s limit))", "(= k cap)", 7),
        ("lost_suppression_increment", "(ite (and (= k cap) (bvult s limit)) (bvadd s (_ bv1 64)) s)", "s", 3),
        ("signed_retained_total", "((_ zero_extend 58) k)", "((_ sign_extend 58) k)", 9),
    ]),
];
fn transcript(stdout: &[u8], stderr: &[u8], ok: bool, count: usize) -> Vec<String> {
    assert!(ok && stderr.is_empty(), "solver failed or wrote stderr");
    let rows: Vec<_> = std::str::from_utf8(stdout).expect("UTF-8 solver output").lines().map(str::to_owned).collect();
    assert_eq!(rows.len(), count, "wrong transcript length");
    assert!(rows.iter().all(|s| matches!(s.as_str(), "sat" | "unsat")), "invalid transcript");
    rows
}
fn mutate(data: &str, old: &str, new: &str) -> String {
    assert_ne!(old, new);
    assert_eq!(data.matches(old).count(), 1, "mutation target not unique");
    data.replacen(old,new,1)
}
fn solve(data: &str, count: usize) -> Vec<String> {
    let mut p = Command::new("timeout").args(["--kill-after=5s","30s","z3","-in","-smt2"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("start solver");
    let written = p.stdin.take().expect("stdin").write_all(data.as_bytes());
    let out = p.wait_with_output().expect("collect solver");
    written.expect("write input");
    transcript(&out.stdout,&out.stderr,out.status.success(),count)
}
fn main() {
    let mut detected = 0;
    for &(path, hash, u, s, mutations) in MODELS {
        let data = fs::read(path).expect("read model");
        let mut git = Command::new("git").args(["hash-object","--stdin"])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("git");
        git.stdin.take().expect("hash stdin").write_all(&data).expect("hash bytes");
        let out = git.wait_with_output().expect("hash output");
        assert!(out.status.success() && out.stderr.is_empty());
        assert_eq!(std::str::from_utf8(&out.stdout).expect("hash UTF-8").trim_end(),hash);
        let model = std::str::from_utf8(&data).expect("model UTF-8");
        let expected: Vec<_> = (0..u+s).map(|i| if i<u {"unsat"} else {"sat"}).collect();
        assert_eq!(solve(model,u+s), expected, "baseline mismatch");
        println!("BASELINE {path} {u} UNSAT {s} SAT {hash}");
        for &(name,old,new,q) in mutations {
            assert!((1..=u).contains(&q));
            assert_eq!(solve(&mutate(model,old,new),u+s)[q-1],"sat","undetected {name}");
            detected+=1;
            println!("MUTANT_DETECTED {name} {q}");
        }
    }
    assert_eq!(detected,14);
    println!("DYNAMIC_RECEIPT_MUTATIONS_PASS 14 ABSTRACT_ONLY");
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn valid() { assert_eq!(transcript(b"unsat\nsat\n",b"",true,2),["unsat","sat"]); }
    #[test] #[should_panic] fn missing() { transcript(b"sat\n",b"",true,2); }
    #[test] #[should_panic] fn extra() { transcript(b"sat\nsat\n",b"",true,1); }
    #[test] #[should_panic] fn unknown() { transcript(b"unknown\n",b"",true,1); }
    #[test] #[should_panic] fn diagnostics() { transcript(b"sat\n",b"warning",true,1); }
    #[test] #[should_panic] fn status() { transcript(b"sat\n",b"",false,1); }
    #[test] #[should_panic] fn duplicate() { mutate("x x","x","y"); }
    #[test] #[should_panic] fn absent() { mutate("x","z","y"); }
    #[test] #[should_panic] fn noop() { mutate("x","x","x"); }
    #[test] fn replacement() { assert_eq!(mutate("x z","x","y"),"y z"); }
}
