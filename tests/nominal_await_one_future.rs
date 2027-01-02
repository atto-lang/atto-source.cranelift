//! A call gives its declared result and `await` opens one `Future` of it
//! (atto-spec `decisions/2027-01-02-await-opens-one-future.md`). Here the programs
//! are compiled; `scripts/test-native-programs.sh` also runs them.
use std::{fs, path::PathBuf, process::Command};

fn check(path: &PathBuf) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("check-nominal-source-v1")
        .arg(path)
        .output()
        .unwrap();
    (
        output.status.success(),
        String::from_utf8(output.stderr).unwrap(),
    )
}
fn programs(kind: &str) -> Vec<PathBuf> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/await-one-future-v1")
        .join(kind);
    let mut found = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    found.sort();
    assert!(!found.is_empty());
    found
}

#[test]
fn await_opens_one_future_and_only_a_plain_value_gives_a_warning() {
    for path in programs("pass") {
        let (accepted, said) = check(&path);
        assert!(accepted, "{}: {said}", path.display());
        let redundant = path.ends_with("redundant_await.atto");
        assert_eq!(
            said.matches("warning[redundant_await]").count(),
            usize::from(redundant),
            "{}: {said}",
            path.display()
        );
    }
}

#[test]
fn a_wrong_use_says_why() {
    for path in programs("reject") {
        let source = fs::read_to_string(&path).unwrap();
        let expected = source.lines().next().unwrap();
        let expected = expected.strip_prefix("// expect: ").unwrap();
        let (accepted, said) = check(&path);
        assert!(
            !accepted && said.contains(expected),
            "{}: {said}",
            path.display()
        );
    }
}
