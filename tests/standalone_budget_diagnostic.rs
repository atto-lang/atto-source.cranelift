//! Diagnostic regression: preserve bounded parser budget failures without
//! admitting any formerly rejected program or blocking valid legacy fallbacks.
#[test]
fn standalone_budget_rejection_retains_reason_and_no_object() {
    use std::{fs, process::Command};
    let dir = std::env::temp_dir().join(format!("atto-budget-diag-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("guest.atto");
    let mut source = String::new();
    for i in 0..17 {
        source.push_str(&format!("pub fnc helper_{i}() -> int {{ return {i}; }}\n"));
    }
    source.push_str("pub fnc main() -> int { return helper_0(); }\n");
    fs::write(&path, source).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("emit-object")
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(error.contains("E_PIPE_FUNCTION_LIMIT"), "{error}");
    fs::write(&path, "pub fnc main() -> int { return 42; }").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("emit-object")
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stdout.starts_with(b"\x7fELF"));
    fs::remove_dir_all(dir).unwrap();
}
