//! `Future.all`, `settle`, `map` and `flat_map`, and lists of Futures. The programs
//! of tests/fixtures/futures-v1 need the scheduler and run with
//! scripts/test-native-programs.sh; here they only have to compile or be refused.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::compile;
use std::{fs, path::Path};

fn sources(suite: &str, kind: &str) -> Vec<(String, String)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(suite)
        .join(kind);
    let found = fs::read_dir(folder)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let source = fs::read_to_string(&path).unwrap();
            (path.display().to_string(), source)
        })
        .collect::<Vec<_>>();
    assert!(!found.is_empty());
    found
}

const SUITES: [&str; 3] = ["futures-v1", "lists-v1", "mixed-tuples-v1"];

#[test]
fn the_accepted_programs_compile() {
    for (path, source) in SUITES.iter().flat_map(|suite| sources(suite, "pass")) {
        if let Err(error) = compile(&source) {
            panic!("{path}: {error}");
        }
    }
}

#[test]
fn a_refused_program_says_why() {
    for (path, source) in SUITES.iter().flat_map(|suite| sources(suite, "reject")) {
        let reason = source.lines().next().unwrap();
        let reason = reason.strip_prefix("// expect: ").unwrap();
        let error = compile(&source).expect_err(&path);
        assert!(error.contains(reason), "{path}: {error}");
    }
}
