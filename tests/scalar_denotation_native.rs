//! Exact native guest and rejection controls for the closed typed pilot.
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
fn native_typed_denotation_guests() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        Scratch(std::env::temp_dir().join(format!("atto-denote-{}-{stamp}", std::process::id())));
    fs::create_dir(&root.0).unwrap();
    let path = root.0.join("probe.atto");
    let compiler = env!("CARGO_BIN_EXE_orescranelift");
    let run = |source: &str, mode: &str| {
        fs::write(&path, source).unwrap();
        let out = Command::new(compiler)
            .arg(mode)
            .arg(&path)
            .current_dir(&root.0)
            .output()
            .unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), source);
        assert_eq!(fs::read_dir(&root.0).unwrap().count(), 1);
        out
    };
    for (kind, literal, body) in [
        ("int", "42", "return item;"),
        ("bool", "true", "if item then return 42; fi return 0;"),
        ("bool", "false", "if item then return 0; fi return 42;"),
    ] {
        for decl in [
            format!("denote type LocalScalar = {kind};"),
            format!("denote type BaseScalar = {kind}; denote type LocalScalar = BaseScalar;"),
            format!("denote type LocalScalar = BaseScalar; denote type BaseScalar = {kind};"),
        ] {
            let source = format!(
                "{decl} pub fnc main(): int {{ const LocalScalar item = {literal}; {body} }}"
            );
            for mode in ["check", "run", "ir", "emit-object"] {
                let out = run(&source, mode);
                assert!(out.status.success(), "{mode} {source}: {:?}", out);
                assert!(out.stderr.is_empty());
                match mode {
                    "check" => assert!(out.stdout.is_empty()),
                    "run" => assert_eq!(out.stdout, b"42\n"),
                    "ir" => assert!(String::from_utf8_lossy(&out.stdout).contains("function")),
                    "emit-object" => assert!(!out.stdout.is_empty()),
                    _ => unreachable!(),
                }
            }
        }
    }
    for (decl, local, body, code) in [
        (
            "denote type LocalScalar = int;",
            "true",
            "return item;",
            "E_DENOTE_TYPE",
        ),
        (
            "denote type LocalScalar = bool;",
            "42",
            "if item then return 42; fi return 0;",
            "E_DENOTE_TYPE",
        ),
        (
            "denote type LocalScalar = Missing;",
            "42",
            "return item;",
            "E_DENOTE_UNKNOWN",
        ),
        (
            "denote type LocalScalar = LocalScalar;",
            "42",
            "return item;",
            "E_DENOTE_CYCLE",
        ),
        (
            "denote type LocalScalar = int; denote type LocalScalar = bool;",
            "42",
            "return item;",
            "E_DENOTE_DUPLICATE",
        ),
        (
            "denote type LocalScalar = int; denote type Unused = Missing;",
            "42",
            "return item;",
            "E_DENOTE_UNKNOWN",
        ),
        (
            "denote type LocalScalar = bool;",
            "true",
            "if item then return true; fi return 0;",
            "E_DENOTE_TYPE",
        ),
        (
            "denote type LocalScalar = int;",
            "42",
            "return other;",
            "E_DENOTE_BINDING",
        ),
    ] {
        let source =
            format!("{decl} pub fnc main(): int {{ const LocalScalar item = {local}; {body} }}");
        for mode in ["check", "run", "ir", "emit-object"] {
            let out = run(&source, mode);
            assert_eq!(out.status.code(), Some(1), "{mode} {source}: {:?}", out);
            assert!(out.stdout.is_empty());
            assert!(
                String::from_utf8_lossy(&out.stderr).contains(code),
                "{mode} {source}: {:?}",
                out
            );
        }
    }
}
