//! A call that waits or prints may stand anywhere in an expression. What the
//! programs of `fixtures/waits-v1` print is checked by
//! `scripts/test-native-programs.sh`; this checks that they compile in every mode.
#![cfg(all(unix, target_pointer_width = "64"))]
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn dir(name: &str, source: &str) -> Dir {
    let path = std::env::temp_dir().join(format!("atto-waits-{name}-{}", std::process::id()));
    fs::create_dir(&path).expect("exclusive test directory");
    fs::write(path.join("p.atto"), source).unwrap();
    Dir(path)
}
fn compiler(dir: &Dir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .current_dir(&dir.0)
        .args(args)
        .output()
        .unwrap()
}
fn fixture(name: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/waits-v1/pass");
    fs::read_to_string(root.join(name).with_extension("atto")).unwrap()
}
const PLAIN: &[&str] = &["emit-hosted-nominal-object-v1", "p.atto"];

#[test]
fn such_calls_compile_with_and_without_counters() {
    let covered = [
        "emit-coverage-nominal-object-v1",
        "p.atto",
        "u/p.atto",
        "map.json",
    ];
    for name in ["printing", "waiting", "actors"] {
        let dir = dir(name, &fixture(name));
        for args in [PLAIN, &covered] {
            let out = compiler(&dir, args);
            let why = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{name} {args:?}: {why}");
        }
        let again = [PLAIN, PLAIN].map(|args| compiler(&dir, args).stdout);
        assert_eq!(again[0], again[1], "{name}");
    }
}

/// Only one side of `? :` runs, and its rule against effects stays.
#[test]
fn a_value_conditional_still_has_no_effects() {
    let source = r#"fnc noisy(int n): int { stdio.println("n"); return n; }
pub susp fnc main(): int {
  await process.sleep_async(1);
  val a = 1 > 2 ? noisy(1) : noisy(2);
  return a;
}
"#;
    let out = compiler(&dir("conditional", source), PLAIN);
    let why = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && why.contains("E_IF_EFFECT"),
        "{why}"
    );
}
