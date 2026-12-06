//! Actual CLI tests for the closed straight-line i64 SSA binding-transfer profile.
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run_source(source: &str, mode: &str) -> Output {
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "ores-ssa-binding-{}-{sequence}.ores",
        std::process::id()
    ));
    std::fs::write(&path, source).expect("write source fixture");
    let output = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg(mode)
        .arg(&path)
        .output()
        .expect("run Cranelift CLI");
    std::fs::remove_file(path).expect("remove source fixture");
    output
}

fn assert_rejected(source: &str, diagnostic: &str) {
    for mode in ["run", "ir"] {
        let output = run_source(source, mode);
        assert!(!output.status.success(), "{mode} unexpectedly accepted {source}");
        assert!(output.stdout.is_empty(), "{mode} emitted output for {source}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(diagnostic),
            "{mode} expected {diagnostic}, got {stderr}"
        );
    }
}

#[test]
fn sequential_sets_create_new_ssa_versions() {
    let source = "pub fnc main():int { let int x = 10; set x <- x + 1; set x <- x + x; return x; }";
    let output = run_source(source, "run");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "22");

    let ir = run_source(source, "ir");
    assert!(
        ir.status.success(),
        "{}",
        String::from_utf8_lossy(&ir.stderr)
    );
    assert!(!ir.stdout.is_empty(), "successful IR mode emitted no IR");
}

#[test]
fn reads_resolve_to_the_latest_binding_without_mutating_old_rhs() {
    let source = "pub fnc main():int { let int x = 7; let int y = x; set x <- x + y; set y <- x + y; return y; }";
    let output = run_source(source, "run");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "28");
}

#[test]
fn duplicate_declarations_do_not_overwrite_binding_identity() {
    assert_rejected(
        "pub fnc main():int { let int x = 10; let int x = x + 1; set x <- x + 1; return x; }",
        "E_BINDING_REDECLARATION",
    );
}

#[test]
fn set_requires_a_previously_declared_binding() {
    assert_rejected(
        "pub fnc main():int { set x <- 10; return x; }",
        "E_BINDING_TRANSFER_PROFILE",
    );
}

#[test]
fn comments_and_longer_identifiers_do_not_create_transfer_tokens() {
    let source = "// <- is inert in a comment\npub fnc main(int gpu_count):int { let int x = gpu_count; set x <- x + 1; return x; }";
    let path = std::env::temp_dir().join(format!(
        "ores-ssa-binding-ordinary-{}.ores",
        std::process::id()
    ));
    std::fs::write(&path, source).expect("write source fixture");
    let output = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("run")
        .arg(&path)
        .arg("41")
        .output()
        .expect("run Cranelift CLI");
    std::fs::remove_file(path).expect("remove source fixture");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "42");
}
