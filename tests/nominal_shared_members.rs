//! `option.map(f)`, `result.and_then(f)` and the other methods
//! whose bodies are functions of the shared library. The first line of
//! each fixture says what to expect.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};
use std::{fs, path::PathBuf};

fn fixtures(kind: &str) -> Vec<(PathBuf, String, String)> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/shared-members-v1")
        .join(kind);
    let mut found = fs::read_dir(folder)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let source = fs::read_to_string(&path).unwrap();
            let expected = source.lines().next().unwrap();
            let expected = expected.strip_prefix("// ").unwrap().to_owned();
            (path, expected, source)
        })
        .collect::<Vec<_>>();
    found.sort();
    assert!(!found.is_empty());
    found
}

#[test]
fn shared_methods_run() {
    for (path, expected, source) in fixtures("pass") {
        let expected = expected.strip_prefix("exit ").unwrap().parse().ok();
        assert_eq!(run(&source), expected, "{}", path.display());
    }
}

#[test]
fn a_refused_program_says_why() {
    for (path, reason, source) in fixtures("reject") {
        let error = compile(&source).expect_err(&path.display().to_string());
        assert!(error.contains(&reason), "{}: {error}", path.display());
    }
}

/// Every method that the two shared files have can be called on a value.
#[test]
fn every_function_of_the_shared_files_is_a_method() {
    let used = fixtures("pass")
        .into_iter()
        .map(|(_, _, source)| source)
        .collect::<String>();
    for file in ["option_with", "result_with", "array_with", "callable"] {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("stdlib/alloc")
            .join(file)
            .with_extension("atto");
        let source = fs::read_to_string(path).unwrap();
        let names = source
            .lines()
            .filter_map(|line| line.trim_start().strip_prefix("pub fnc "))
            .map(|rest| rest.split('<').next().unwrap())
            .collect::<Vec<_>>();
        assert!(names.len() >= 2, "{file}: {names:?}");
        for name in names {
            let called = [format!(".{name}("), format!("::{name} ")];
            assert!(
                called.iter().any(|call| used.contains(call)),
                "no test of {name}"
            );
        }
    }
}
