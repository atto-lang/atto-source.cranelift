//! `eq` compares values and `==` compares identity on class instances. This
//! backend implements neither for classes yet, so it must reject both. On
//! int, bool and String the two spellings mean the same.
#[path = "support/nominal_guest.rs"]
mod guest;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

struct Workspace(PathBuf);
impl Workspace {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("atto-eq-{name}-{}", std::process::id()));
        fs::create_dir(&dir).expect("exclusive test directory");
        Self(dir)
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn invoke(mode: &str, path: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg(mode)
        .arg(path)
        .output()
        .unwrap()
}

#[test]
fn both_spellings_agree_on_values() {
    let ws = Workspace::new("values");
    let file = ws.0.join("guest.atto");
    for (ty, left, right, equal) in [
        ("int", "7", "3 + 4", true),
        ("int", "7", "8", false),
        ("bool", "true", "1 < 2", true),
        ("bool", "true", "false", false),
    ] {
        for (op, negated) in [("eq", false), ("==", false), ("neq", true), ("!=", true)] {
            fs::write(
                &file,
                format!(
                    "fnc same({ty} a, {ty} b): bool {{ return a {op} b; }}\n\
                     pub fnc main(): int {{ return same({left}, {right}) ? 42 : 0; }}\n"
                ),
            )
            .unwrap();
            let out = invoke("run", &file);
            assert!(
                out.status.success(),
                "{ty} {op}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let expected: &[u8] = if equal != negated { b"42\n" } else { b"0\n" };
            assert_eq!(out.stdout, expected, "{ty}: {left} {op} {right}");
        }
    }
}

#[test]
fn class_instances_are_rejected_by_both() {
    let source = |condition: &str| {
        format!(
            "pub define class Point as\n  pub val int x;\n  \
             pub constructor(int x) {{ self.x = x; }}\nend\n\n\
             pub fnc main(): int {{\n  val Point a = new Point(1);\n  \
             val Point b = new Point(1);\n  return {condition} ? 42 : 0;\n}}\n"
        )
    };
    // The control: the same program runs when it compares a field.
    assert_eq!(guest::run(&source("a.x == b.x")), Some(42));
    for op in ["eq", "==", "neq", "!="] {
        let error = guest::compile(&source(&format!("a {op} b"))).unwrap_err();
        assert!(error.contains("invalid operator"), "{op}: {error}");
    }
}
