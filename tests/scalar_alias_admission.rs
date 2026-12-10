//! Actual CLI admission boundary: unsupported aliases cannot emit native code.
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn scalar_aliases_fail_closed_before_native_emission() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = Scratch(std::env::temp_dir().join(format!(
        "atto-cranelift-alias-{}-{stamp}",
        std::process::id()
    )));
    fs::create_dir(&root.0).unwrap();
    let path = root.0.join("probe.atto");
    let compiler = env!("CARGO_BIN_EXE_orescranelift");
    fs::write(&path, "pub fnc main(): int { return 42; }").unwrap();
    let positive = Command::new(compiler)
        .arg("run")
        .arg(&path)
        .output()
        .unwrap();
    assert!(positive.status.success(), "{:?}", positive);
    assert_eq!(positive.stdout, b"42\n");
    for declaration in [
        "declare type Code = int;",
        "define type Code = int;",
        "denote type Code = int;",
        "declare /* trivia */ type Code = bool;",
        "denote type Code = Missing;",
        "denote type Code = Code;",
    ] {
        let source = format!("{declaration}\npub fnc main(): int {{ return 42; }}");
        fs::write(&path, &source).unwrap();
        for mode in ["check", "ir", "emit-object", "run"] {
            let output = Command::new(compiler)
                .arg(mode)
                .arg(&path)
                .current_dir(&root.0)
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(1), "{mode}: {source}");
            assert!(output.stdout.is_empty(), "{mode}: published output");
            let code = if declaration.contains("= Missing") {
                "E_DENOTE_UNKNOWN"
            } else if declaration.contains("= Code") {
                "E_DENOTE_CYCLE"
            } else {
                "E_SCALAR_ALIAS_UNSUPPORTED"
            };
            assert!(
                String::from_utf8_lossy(&output.stderr).contains(code),
                "{mode}: {source}: {:?}",
                output
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), source);
            assert_eq!(fs::read_dir(&root.0).unwrap().count(), 1);
        }
    }
}
