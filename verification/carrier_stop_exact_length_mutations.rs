//! Replay the canonical exact-length STOP mutants.
use std::{fs, io::Write, process::{Command, Stdio}};

const MODEL: &str = "formal/CarrierStopExactLength.smt2";
const MUTANTS: [(&str, &str, &str, usize); 6] = [
    ("bound_minus_one", "(+ A m (* 2 C) 1)", "(+ A m (* 2 C) 0)", 1),
    ("bound_plus_one", "(+ A m (* 2 C) 1)", "(+ A m (* 2 C) 2)", 3),
    ("drop_precheck_weight", "(+ (* 2 q) r d o w p u)", "(+ (* 2 q) r d o w u)", 5),
    ("stuck_precheck", "(- p 1) p))", "p p))", 5),
    ("incorrect_claim_rank", "(- R 2)", "(- R 1)", 6),
    ("drop_pending_return", "(+ (* 2 q) r d o w p u)", "(+ (* 2 q) r d o w p)", 3),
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
    if lines.len() != 8 || lines.iter().any(|s| s != "sat" && s != "unsat") {
        return Err(format!("invalid transcript: {lines:?}"));
    }
    Ok(lines)
}

fn verify() -> Result<(), String> {
    let original = fs::read_to_string(MODEL).map_err(|e| format!("model read: {e}"))?;
    let expected: Vec<String> = (0..8).map(|i|
        if i < 6 { "unsat".to_owned() } else { "sat".to_owned() }).collect();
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
        println!("STOP_LENGTH_MUTANT_DETECTED {name} query={query}");
    }
    println!("STOP_LENGTH_MUTATION_PASS 6 UNSAT 2 SAT 6 MUTANTS ABSTRACT_ONLY");
    Ok(())
}
fn main() {
    if let Err(error) = verify() {
        eprintln!("STOP_LENGTH_MUTATION_FAIL {error}");
        std::process::exit(1);
    }
}
