// Exact quantified model and all original mutation controls.
use std::io::Write;
use std::process::{Command, Stdio};

fn solve(source: &str) -> Vec<String> {
    let mut child = Command::new("z3").args(["-in", "-T:60"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().expect("start z3");
    let result = child.stdin.take().expect("stdin").write_all(source.as_bytes());
    if let Err(e) = result {
        let _ = child.kill();
        let _ = child.wait();
        panic!("solver input: {e}");
    }
    let out = child.wait_with_output().expect("solver output");
    assert!(out.status.success(), "solver exit: {:?}", out.status);
    assert!(out.stderr.is_empty(), "solver stderr: {:?}", out.stderr);
    let text = String::from_utf8(out.stdout).expect("UTF-8 transcript");
    let lines: Vec<String> = text.lines().map(str::to_owned).collect();
    assert!(lines.iter().all(|x| x == "sat" || x == "unsat"), "unexpected transcript: {lines:?}");
    lines
}

fn read_model(path: &str, blob: &str) -> String {
    let out = Command::new("git").args(["hash-object", path]).output().expect("hash-object");
    assert!(out.status.success() && out.stderr.is_empty());
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim_end(), blob);
    std::fs::read_to_string(path).expect("read model")
}

const MUTATIONS: [(&str, &str, &str, usize, &str); 5] = [
    ("empty-selection", "(define-fun nonempty () Bool (exists ((p Int)) (and (valid p) (select chosen p))))", "(define-fun nonempty () Bool true)", 8, "(assert (= N 1))(assert (= k 0))(assert (= cap ((as const (Array Int Int)) 10)))(assert (= used ((as const (Array Int Int)) 0)))(assert (= chosen ((as const (Array Int Bool)) false)))(assert (= amount ((as const (Array Int Int)) 1)))(assert reserve)"),
    ("reserve-capacity", "(define-fun reserve-ok () Bool (forall ((p Int)) (=> (and (valid p) (select chosen p)) (<= (select amount p) (- (select cap p) (select used p))))))", "(define-fun reserve-ok () Bool true)", 10, "(assert (= N 1))(assert (= k 0))(assert (= cap ((as const (Array Int Int)) 10)))(assert (= used ((as const (Array Int Int)) 9)))(assert (= chosen ((as const (Array Int Bool)) true)))(assert (= amount ((as const (Array Int Int)) 2)))(assert reserve)"),
    ("release-underflow", "(define-fun release-ok () Bool (forall ((p Int)) (=> (and (valid p) (select chosen p)) (<= (select amount p) (select used p)))))", "(define-fun release-ok () Bool true)", 11, "(assert (= N 1))(assert (= k 0))(assert (= cap ((as const (Array Int Int)) 10)))(assert (= used ((as const (Array Int Int)) 1)))(assert (= chosen ((as const (Array Int Bool)) true)))(assert (= amount ((as const (Array Int Int)) 2)))(assert (not reserve))"),
    ("unselected-update", "(and (valid p) (select chosen p) accepted)", "(and (valid p) (not (select chosen p)) accepted)", 4, "(assert (= N 2))(assert (= k 0))(assert (= cap ((as const (Array Int Int)) 10)))(assert (= used ((as const (Array Int Int)) 0)))(assert (= chosen (store ((as const (Array Int Bool)) false) 0 true)))(assert (= amount ((as const (Array Int Int)) 1)))(assert reserve)"),
    ("negative-amount", "(define-fun amounts-valid () Bool (forall ((p Int)) (=> (and (valid p) (select chosen p)) (>= (select amount p) 0))))", "(define-fun amounts-valid () Bool true)", 9, "(assert (= N 1))(assert (= k 0))(assert (= cap ((as const (Array Int Int)) 10)))(assert (= used ((as const (Array Int Int)) 1)))(assert (= chosen ((as const (Array Int Bool)) true)))(assert (= amount ((as const (Array Int Int)) (- 1))))(assert reserve)"),
];

fn replace_unique(s: &str, old: &str, new: &str) -> String {
    assert!(!old.is_empty() && s.matches(old).count() == 1, "nonunique mutation");
    s.replacen(old, new, 1)
}
fn main() {
    let source = read_model("formal/MultiPoolArbitrarySet.smt2", "ba3f00b6da2c32a07af89ec0ffe446e5dd4afd78");
    let queries: Vec<_> = source.lines().filter(|x| x.starts_with("(push)")).collect();
    assert_eq!(queries.len(), 15);
    let mut expected = vec!["unsat"; 11];
    expected.extend(["sat"; 4]);
    assert_eq!(solve(&source), expected);
    println!("ARBITRARY_SET_BASELINE_PASS 11 UNSAT 4 SAT");
    let preamble = &source[..source.find("(push)").unwrap()];
    for (name, old, new, index, inputs) in MUTATIONS {
        let changed = replace_unique(preamble, old, new);
        assert_eq!(solve(&format!("{changed}\n{inputs}\n{}\n", queries[index - 1])), ["sat"], "mutation {name}");
        println!("ARBITRARY_SET_MUTANT_DETECTED {name}");
    }
    let out = Command::new("z3").arg("-version").output().unwrap();
    assert!(out.status.success() && out.stderr.is_empty());
    println!("ARBITRARY_SET_SOLVER_VERSION {}", String::from_utf8(out.stdout).unwrap().trim_end());
    println!("ARBITRARY_SET_VERIFICATION_PASS queries=15 mutants=5");
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn unique() { assert_eq!(replace_unique("a x b", "x", "y"), "a y b"); }
    #[test] #[should_panic] fn missing() { replace_unique("a", "x", "y"); }
    #[test] #[should_panic] fn duplicate() { replace_unique("xx", "x", "y"); }
}
