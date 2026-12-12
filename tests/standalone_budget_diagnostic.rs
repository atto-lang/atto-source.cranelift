//! Diagnostic regression: preserve bounded parser budget failures without
//! weakening the current function budget or blocking valid legacy fallbacks.
#[test]
fn standalone_budget_rejection_retains_reason_and_no_object() {
    use std::{fs, process::Command};
    let dir = std::env::temp_dir().join(format!("atto-budget-diag-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("guest.atto");
    // #955 raised the standalone unit budget to 32 functions, including main.
    for count in [18usize, 32, 33] {
        let mut source = String::new();
        for i in 0..count - 1 {
            source.push_str(&format!("pub fnc helper_{i}() -> int {{ return {i}; }}\n"));
        }
        source.push_str("pub fnc main() -> int { return helper_0(); }\n");
        fs::write(&path, source).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("emit-object")
            .arg(&path)
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&out.stderr);
        if count == 33 {
            assert_eq!(out.status.code(), Some(1), "{error}");
            assert!(out.stdout.is_empty());
            assert!(error.contains("E_PIPE_FUNCTION_LIMIT"), "{error}");
        } else {
            assert!(out.status.success(), "{error}");
            assert!(out.stdout.starts_with(b"\x7fELF"));
        }
    }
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
