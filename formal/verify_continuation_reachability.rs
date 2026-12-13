// Independent finite-state reference for abstract continuation protocol.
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

use std::collections::{BTreeSet, VecDeque};
type State = [u8; 7];
type Edge = [usize; 3];
const STATES: [State; 20] = [
    [0, 0, 0, 0, 0, 0, 0],
    [1, 1, 0, 0, 0, 0, 0],
    [2, 1, 1, 0, 0, 1, 0],
    [3, 1, 1, 1, 0, 1, 0],
    [4, 1, 1, 1, 0, 1, 0],
    [5, 1, 1, 1, 1, 1, 0],
    [6, 1, 1, 0, 1, 1, 0],
    [7, 1, 1, 0, 1, 1, 0],
    [8, 1, 0, 0, 0, 0, 0],
    [8, 1, 1, 0, 0, 1, 0],
    [8, 1, 1, 1, 0, 1, 0],
    [9, 1, 0, 0, 0, 0, 0],
    [9, 1, 1, 0, 0, 1, 0],
    [10, 1, 0, 0, 0, 0, 0],
    [10, 1, 0, 0, 0, 1, 1],
    [11, 1, 0, 0, 1, 1, 1],
    [12, 0, 0, 0, 1, 1, 1],
    [13, 0, 0, 0, 0, 1, 1],
    [14, 0, 0, 0, 0, 0, 0],
    [14, 0, 0, 0, 0, 1, 1]
];
const EDGES: [Edge; 22] = [
    [0, 0, 1],
    [1, 1, 2],
    [2, 2, 3],
    [3, 3, 4],
    [4, 4, 5],
    [5, 5, 6],
    [5, 6, 7],
    [6, 7, 15],
    [7, 7, 15],
    [15, 8, 16],
    [16, 9, 17],
    [1, 10, 8],
    [2, 10, 9],
    [3, 10, 10],
    [4, 10, 10],
    [8, 11, 11],
    [9, 11, 12],
    [10, 11, 12],
    [11, 12, 13],
    [12, 12, 14],
    [13, 13, 18],
    [14, 13, 19]
];
const CUR: [&str; 7] = ["phase", "frame", "pin", "wake", "receipt", "acquired", "released"];
const NEXT: [&str; 7] = ["ns", "nf", "np", "nw", "nr", "na", "nd"];
fn int(i: usize) -> bool { matches!(i, 0 | 5 | 6) }
fn state_match(names: &[&str; 7], s: &State) -> String {
    let terms: Vec<_> = names.iter().enumerate().map(|(i,n)| {
        let v = if int(i) { s[i].to_string() } else { (s[i] != 0).to_string() };
        format!("(= {n} {v})")
    }).collect();
    format!("(and {})", terms.join(" "))
}
fn overlay(states: &[State], edges: &[Edge]) -> String {
    let names = CUR.map(|n| format!("ref_{n}"));
    let refs = std::array::from_fn(|i| names[i].as_str());
    let decl: Vec<_> = names.iter().enumerate().map(|(i,n)| format!("(declare-const {n} {})", if int(i) {"Int"} else {"Bool"})).collect();
    let table = states.iter().map(|s| state_match(&refs,s)).collect::<Vec<_>>().join(" ");
    let guards: Vec<_> = edges.iter().map(|&[a,o,_]| format!("(and {} (= op {o}))",state_match(&CUR,&states[a]))).collect();
    let good = edges.iter().zip(&guards).map(|(&[_,_,b],g)| format!("(and {g} {})",state_match(&NEXT,&states[b]))).collect::<Vec<_>>().join(" ");
    let stutter = CUR.iter().zip(NEXT).map(|(a,b)| format!("(= {a} {b})")).collect::<Vec<_>>().join(" ");
    let admitted = format!("(or {})",guards.join(" "));
    format!("{}\n(push) (assert (distinct (invariant {}) (or {table}))) (check-sat) (pop)\n(push) (assert (or (distinct allowed {admitted}) (not (or {good} (and (not {admitted}) (and {stutter})))))) (check-sat) (pop)\n",decl.join("\n"),names.join(" "))
}
fn graph() {
    assert_eq!(STATES.iter().collect::<BTreeSet<_>>().len(),20);
    assert_eq!(EDGES.iter().map(|e|(e[0],e[1])).collect::<BTreeSet<_>>().len(),22);
    let mut reachable = BTreeSet::from([0]);
    let mut todo = VecDeque::from([0]);
    while let Some(a) = todo.pop_front() {
        for &[src,_,dest] in &EDGES {
            assert!(src < STATES.len() && dest < STATES.len());
            if src == a && reachable.insert(dest) { todo.push_back(dest); }
        }
    }
    assert_eq!(reachable,(0..STATES.len()).collect());
    assert_eq!(reachable.into_iter().filter(|i| !EDGES.iter().any(|e|e[0]==*i)).collect::<BTreeSet<_>>(),BTreeSet::from([17,18,19]));
}
fn check(model: &str, states: &[State], edges: &[Edge]) -> Vec<String> {
    let lines = solve(&format!("{model}\n{}",overlay(states,edges)));
    let expected: Vec<_> = [("unsat",10),("sat",5),("unsat",5),("sat",16),("unsat",4),("sat",2),("unsat",1)].into_iter().flat_map(|(s,n)|std::iter::repeat_n(s,n)).collect();
    assert_eq!(lines.len(),45);
    assert_eq!(&lines[..43],expected);
    lines[43..].to_vec()
}
fn main() {
    graph();
    let model = read_model("formal/ContinuationPinProtocol.smt2","567d88f5d98b281f0cf823bd70ea28a573fdc62d");
    assert_eq!(check(&model,&STATES,&EDGES),["unsat","unsat"]);
    let mut states = STATES;
    states[8] = [8,1,0,0,0,1,1];
    assert_eq!(check(&model,&states,&EDGES)[0],"sat");
    let mut edges = EDGES;
    edges[0] = [0,0,2];
    assert_eq!(check(&model,&STATES,&edges),["unsat","sat"]);
    println!("CONTINUATION_REACHABILITY_PASS states=20 admitted_edges=22 obligations=2 mutations=2");
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn all_states() { graph(); }
    #[test] fn overlay_types() {
        assert_eq!(state_match(&CUR,&STATES[0]),"(and (= phase 0) (= frame false) (= pin false) (= wake false) (= receipt false) (= acquired 0) (= released 0))");
    }
}
