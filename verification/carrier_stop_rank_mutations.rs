//! Replay the canonical STOP transition, terminal and ranking mutants.
use std::{fs, io::Write, process::{Command, Stdio}};

const MODEL: &str = "formal/CarrierStopQuiescenceRank.smt2";
const MUTANTS: [(&str, &str, &str, usize); 13] = [
    ("claim_without_precheck", "(and (> (q s) 0) (> (p s) 0) (= t (claim s)))", "(and (> (q s) 0) (= t (claim s)))", 1),
    ("remove_empty_queue", "(and (> (q s) 0) (= t (remove-other s)))", "(= t (remove-other s))", 1),
    ("settle_without_receipt", "(and (> (d s) 0) (= t (settle-own s)))", "(= t (settle-own s))", 1),
    ("exit_busy_worker", "(and (> (w s) (+ (r s) (p s))) (= t (exit s)))", "(and (> (w s) 0) (= t (exit s)))", 1),
    ("return_with_debt", "(and (not (returned s)) (= (q s) 0) (= (d s) 0) (= t (return-own s)))", "(and (not (returned s)) (= (q s) 0) (= t (return-own s)))", 1),
    ("return_with_queue", "(and (not (returned s)) (= (q s) 0) (= (d s) 0) (= t (return-own s)))", "(and (not (returned s)) (= (d s) 0) (= t (return-own s)))", 1),
    ("underweight_queue_rank", "(* 2 (q s))", "(q s)", 3),
    ("disabled_progress_choice", "(ite (> (q s) 0) (remove-own s)", "(ite (> (q s) 0) (settle-own s)", 8),
    ("double_settle_at_zero", "(and (> (d s) 0) (= t (settle-own s)))", "(and (>= (d s) 0) (= t (settle-own s)))", 1),
    ("exit_with_precheck", "(and (> (w s) (+ (r s) (p s))) (= t (exit s)))", "(and (> (w s) (r s)) (= t (exit s)))", 1),
    ("rank_ignores_return", "(p s) (ite (returned s) 0 1)))", "(p s)))", 3),
    ("physical_ignores_peer", "(define-fun physical ((s S)) Bool (= (+ (q s) (r s) (d s) (o s) (w s) (p s)) 0))", "(define-fun physical ((s S)) Bool (= (+ (q s) (r s) (d s) (w s) (p s)) 0))", 4),
    ("choose_exit_before_abandon", "(ite (> (p s) 0) (abandon s)", "(ite (> (p s) 0) (exit s)", 8),
];

fn solve(data: &str) -> Result<Vec<String>, String> {
    let mut child = Command::new("timeout").args(["65s", "z3", "-T:60", "-in", "-smt2"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|e| format!("solver start: {e}"))?;
    let write = child.stdin.take().ok_or("missing solver stdin")?.write_all(data.as_bytes());
    let output = child.wait_with_output().map_err(|e| format!("solver wait: {e}"))?;
    write.map_err(|e| format!("solver input: {e}"))?;
    if !output.status.success() || !output.stderr.is_empty() {
        return Err(format!("solver status={} stderr={:?}", output.status,
                           String::from_utf8_lossy(&output.stderr)));
    }
    let transcript = String::from_utf8(output.stdout).map_err(|e| e.to_string())?;
    let lines: Vec<String> = transcript.split_terminator('\n').map(str::to_owned).collect();
    if lines.len() != 17 || lines.iter().any(|s| s != "sat" && s != "unsat") {
        return Err(format!("invalid transcript: {lines:?}"));
    }
    Ok(lines)
}

fn verify() -> Result<(), String> {
    let original = fs::read_to_string(MODEL).map_err(|e| format!("model read: {e}"))?;
    let expected: Vec<String> = (0..17).map(|i|
        if i < 10 { "unsat".to_owned() } else { "sat".to_owned() }).collect();
    if solve(&original)? != expected { return Err("baseline mismatch".to_owned()); }
    for (name, old, new, query) in MUTANTS {
        let index = query.checked_sub(1).ok_or("invalid query index")?;
        if original.matches(old).count() != 1 || old == new
            || expected.get(index).map(String::as_str) != Some("unsat") {
            return Err(format!("invalid mutation {name}"));
        }
        let result = solve(&original.replacen(old, new, 1))?;
        if result.get(index).map(String::as_str) != Some("sat") {
            return Err(format!("undetected mutation {name}: {result:?}"));
        }
        println!("STOP_RANK_MUTANT_DETECTED {name} query={query}");
    }
    println!("STOP_RANK_MUTATION_PASS 10 UNSAT 7 SAT 13 MUTANTS ABSTRACT_ONLY");
    Ok(())
}
fn main() {
    if let Err(error) = verify() {
        eprintln!("STOP_RANK_MUTATION_FAIL {error}");
        std::process::exit(1);
    }
}
