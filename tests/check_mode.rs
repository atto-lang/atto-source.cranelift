//! Checks validate only the stage-0 frontend, never guest compilation/parity.
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
static NEXT: AtomicU64 = AtomicU64::new(0);

struct Source(PathBuf);
impl Source {
    fn new(contents: &str) -> Self {
        for _ in 0..64 {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "atto-cranelift-check-{}-{id}.atto",
                std::process::id()
            ));
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    file.write_all(contents.as_bytes()).unwrap();
                    return Self(path);
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("cannot open check fixture: {error}"),
            }
        }
        panic!("exhausted check fixture namespace");
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn check(contents: &str) -> std::process::Output {
    let source = Source::new(contents);
    Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("check")
        .arg(source.0.as_os_str())
        .output()
        .expect("launch actual compiler frontend")
}

#[test]
fn check_admits_stage_zero_scalar_without_ir_or_guest_output() {
    for src in [
        "fnc main():int{return 42;}",
        "fnc main(a:int):int{return Integer.bit_xor(a,2);}",
        "fnc main():int { return 9223372036854775807 - 9223372036854775765; }",
    ] {
        let output = check(src);
        assert_eq!(
            output.status.code(),
            Some(0),
            "parser denied valid scalar: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            output.stdout.is_empty(),
            "check must not emit native result or CLIF"
        );
        assert!(
            output.stderr.is_empty(),
            "check must not emit diagnostics on success"
        );
    }
}

#[test]
fn check_refuses_actor_ownership_and_malformed_source() {
    for src in [
        "fnc main():int{return borrow! value;}",
        "define actor Worker as receive(m:int) -> void {} end",
        "fnc main():int{return 5 ^ 3;}",
        "fnc main():int{return never_declared;}",
    ] {
        let output = check(src);
        assert_eq!(
            output.status.code(),
            Some(1),
            "check admitted unsupported source: {src}"
        );
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).starts_with("orescranelift: "));
    }
}

#[test]
fn check_rejects_runtime_arguments_and_missing_sources_before_guest() {
    let source = Source::new("fnc main():int{return 42;}");
    let output = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("check")
        .arg(&source.0)
        .arg("17")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("does not accept runtime arguments"));
    let missing = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("check")
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(1));
    assert!(missing.stdout.is_empty());
}

#[test]
fn index_facts_cli_checked_chain_and_ordinary_ir_stability() {
    let source = Source::new(
        "fnc increment(int input): int { return input + 1; }\nfnc twice(int input): int { return input + input; }\nfnc main(): int { return twice(increment(10)); }\n",
    );
    let invoke = |mode: &str, logical: Option<&str>| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_orescranelift"));
        cmd.arg(mode).arg(&source.0);
        if let Some(unit) = logical {
            cmd.arg(unit);
        }
        cmd.output().unwrap()
    };
    let before = invoke("ir", None);
    assert!(
        before.status.success(),
        "{}",
        String::from_utf8_lossy(&before.stderr)
    );
    assert!(!before.stdout.is_empty());
    let facts = invoke("--index-facts-v1", Some("src/scalar_chain.atto"));
    assert!(
        facts.status.success(),
        "{}",
        String::from_utf8_lossy(&facts.stderr)
    );
    assert!(facts.stderr.is_empty());
    let jsonl = std::str::from_utf8(&facts.stdout).unwrap();
    let rows: Vec<_> = jsonl.lines().collect();
    assert_eq!(rows.len(), 11);
    for (kind, count) in [
        ("unit", 1),
        ("function", 3),
        ("binding", 2),
        ("ref", 3),
        ("flow", 2),
    ] {
        let marker = format!(r#""kind":"{kind}""#);
        assert_eq!(
            rows.iter().filter(|row| row.contains(&marker)).count(),
            count
        );
    }
    for (id, reads) in [("increment/1", 1), ("twice/1", 2)] {
        let owner = format!(r#""fn":"{id}""#);
        let binding = format!(r#""binding":"{id}#input@0""#);
        assert_eq!(
            rows.iter()
                .filter(|row| row.contains(&owner) && row.contains(&binding))
                .count(),
            reads
        );
        let edge = format!(r#""dst":"{id}#return","src":"{id}#input@0","rel":"DERIVED_FROM""#);
        assert_eq!(rows.iter().filter(|row| row.contains(&edge)).count(), 1);
    }
    assert!(
        rows.iter()
            .any(|row| { row.contains(r#""id":"main/0""#) && row.contains("body-not-exported") })
    );
    assert!(!rows.iter().any(|row| row.contains(r#""fn":"main/0""#)));
    assert!(jsonl.contains(
        r#""source_sha256":"0f1e58f6498709a43f27e086211ab9cf9290ea8b01ec2c7678326669c1472ea6""#
    ));
    assert_eq!(jsonl.matches(r#""coverage":"partial""#).count(), 3);
    assert_eq!(
        facts.stdout,
        invoke("--index-facts-v1", Some("src/scalar_chain.atto")).stdout
    );
    let after = invoke("ir", None);
    assert!(after.status.success());
    assert_eq!(before.stdout, after.stdout);
    let rejected = invoke("--index-facts-v1", Some("../main.atto"));
    assert!(!rejected.status.success());
    assert!(rejected.stdout.is_empty());
    let missing = invoke("--index-facts-v1", None);
    assert!(!missing.status.success());
    assert!(missing.stdout.is_empty());
    let invalid = Source::new("fnc main(): int { return missing; }");
    let output = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("--index-facts-v1")
        .arg(&invalid.0)
        .arg("main.atto")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
}
