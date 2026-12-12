use std::env;
use std::fs;
use std::process::{Command, Stdio};
use std::io::Write;

fn replace_once(source: &str, old: &str, new: &str) -> Result<String, String> {
    let count = source.matches(old).count();
    if count != 1 {
        return Err(format!("expected one template occurrence: {old:?}, found {count}"));
    }
    Ok(source.replacen(old, new, 1))
}

fn replace_exact(source: &str, old: &str, new: &str, expected: usize) -> Result<String, String> {
    let count = source.matches(old).count();
    if count != expected {
        return Err(format!("expected {expected} template occurrences of {old:?}, found {count}"));
    }
    Ok(source.replace(old, new))
}

fn solve(z3: &str, smt: &str) -> Result<Vec<String>, String> {
    let mut child = Command::new(z3)
        .args(["-in", "-smt2"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not start Z3: {e}"))?;
    child.stdin.as_mut().ok_or("Z3 stdin unavailable")?
        .write_all(smt.as_bytes()).map_err(|e| format!("write Z3 input: {e}"))?;
    let output = child.wait_with_output().map_err(|e| format!("wait for Z3: {e}"))?;
    if !output.status.success() {
        return Err(format!("Z3 exited {}: {}", output.status,
            String::from_utf8_lossy(&output.stderr)));
    }
    if !output.stderr.is_empty() {
        return Err(format!("Z3 emitted stderr: {}", String::from_utf8_lossy(&output.stderr)));
    }
    let text = String::from_utf8(output.stdout).map_err(|e| format!("Z3 output was not UTF-8: {e}"))?;
    Ok(text.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect())
}

fn instantiate(template: &str, lanes: usize) -> Result<String, String> {
    let mut source = template.to_owned();
    let replacements = [
        ("(define-fun lanes () Int 4)", format!("(define-fun lanes () Int {lanes})")),
        ("(define-fun width () Int 4)", "(define-fun width () Int 4)".to_owned()),
        ("(define-fun tile-bytes () Int 48)", format!("(define-fun tile-bytes () Int {})", 12 * lanes)),
        ("(define-fun tiles () Int (div (+ cap 3) 4))", format!("(define-fun tiles () Int (div (+ cap {}) {lanes}))", lanes - 1)),
        ("(define-fun tile ((x Int)) Int (div x 4))", format!("(define-fun tile ((x Int)) Int (div x {lanes}))")),
        ("(define-fun lane ((x Int)) Int (mod x 4))", format!("(define-fun lane ((x Int)) Int (mod x {lanes}))")),
        ("(* field 16)", format!("(* field {})", 4 * lanes)),
        ("(* (+ f 1) 16)", format!("(* (+ f 1) {})", 4 * lanes)),
        ("(assert (= allocation 96))", format!("(assert (= allocation {}))", 24 * lanes)),
    ];
    for (old, new) in replacements {
        source = replace_once(&source, old, &new)?;
    }
    source = replace_exact(&source, "(assert (= cap 5))",
        &format!("(assert (= cap {}))", lanes + 1), 2)?;
    source = replace_exact(&source, "(address 4 2)", &format!("(address {lanes} 2)"), 2)?;
    let old = format!("(assert (= (address {lanes} 2) 80))");
    let new = format!("(assert (= (address {lanes} 2) {}))", 20 * lanes);
    source = replace_once(&source, &old, &new)?;
    Ok(source)
}

fn run() -> Result<(), String> {
    let mut args = env::args().skip(1);
    let template_path = args.next().ok_or("usage: aosoa_tile_geometry <smt-file> [z3-path]")?;
    let z3 = args.next().unwrap_or_else(|| "z3".to_owned());
    if args.next().is_some() { return Err("too many arguments".into()); }
    let template = fs::read_to_string(template_path).map_err(|e| format!("read SMT template: {e}"))?;
    let widths = [1usize, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024];
    let mut total_unsat = 0usize;
    let mut total_sat = 0usize;
    let mut mutations = 0usize;
    for lanes in widths {
        let source = instantiate(&template, lanes)?;
        let expected = if lanes == 1 {
            vec!["unsat", "unsat", "unsat", "unsat", "sat", "unsat"]
        } else {
            vec!["unsat", "unsat", "unsat", "unsat", "sat", "sat"]
        };
        let actual = solve(&z3, &source)?;
        if actual.iter().map(String::as_str).collect::<Vec<_>>() != expected {
            return Err(format!("AoSoA width={lanes}: expected {expected:?}, got {actual:?}"));
        }
        total_unsat += 4 + usize::from(lanes == 1);
        total_sat += if lanes == 1 { 1 } else { 2 };
        let old = format!("(define-fun tiles () Int (div (+ cap {}) {lanes}))", lanes - 1);
        let new = format!("(define-fun tiles () Int (div cap {lanes}))");
        let mutated = replace_once(&source, &old, &new)?;
        let mutant_result = solve(&z3, &mutated)?;
        if lanes == 1 {
            if mutant_result.first().map(String::as_str) != Some("unsat") {
                return Err(format!("unit-lane mutation unexpected: {mutant_result:?}"));
            }
        } else {
            if mutant_result.first().map(String::as_str) != Some("sat") {
                return Err(format!("width={lanes}: partial-tail mutation escaped: {mutant_result:?}"));
            }
            mutations += 1;
        }
        println!("AOSOA_TILE_GEOMETRY_WIDTH_PASS lanes={lanes} unsat=4 sat={} partial-tail-mutant={}",
            if lanes == 1 { 1 } else { 2 },
            if lanes == 1 { "not-applicable-unit-lane" } else { "detected" });
    }
    println!("AOSOA_TILE_GEOMETRY_PASS widths=11 unsat={total_unsat} sat={total_sat} partial-tail-mutants={mutations} unit-lane-exemption=1");
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("AOSOA_TILE_GEOMETRY_FAIL: {error}");
        std::process::exit(1);
    }
}
