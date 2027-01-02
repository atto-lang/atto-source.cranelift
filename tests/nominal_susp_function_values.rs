//! Function values that may wait: `susp fnc(int) => int` as the type of a local,
//! a parameter, a field, an element or a result (atto-spec,
//! `language/susp-effect-shorthand-v1.md` and the decision of 2027-01-01 on where
//! a function value may be kept). The first line of each fixture says what to expect.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};
use std::{fs, path::PathBuf, process::Command};

fn fixtures(kind: &str) -> Vec<(PathBuf, String, String)> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/susp-function-values-v1")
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
fn every_place_for_a_suspending_function_compiles() {
    for (path, _, source) in fixtures("pass") {
        if let Err(error) = compile(&source) {
            panic!("{}: {error}", path.display());
        }
    }
}

#[test]
fn a_refused_program_says_why() {
    for (path, reason, source) in fixtures("reject") {
        let error = compile(&source).expect_err(&path.display().to_string());
        assert!(error.contains(&reason), "{}: {error}", path.display());
    }
}

/// Whether `wrap` keeps `inner` is known only after `Keep` was found to keep the
/// lambda. Both orders of the declarations give the same answer.
#[test]
fn a_lambda_that_is_kept_by_another_function_owns_what_it_uses() {
    let keep = "
        define class Keep as
          let (fnc(int) => int) f;
          pub constructor(rebind (fnc(int) => int) f) { self.f = take! f; }
          pub fnc run(int x): int { return self.f(x); }
        end";
    let wrap = "
        fnc wrap(rebind (fnc(int) => int) inner): Keep { return new Keep(|int x| -> inner(x) + 1); }
        fnc twice(rebind (fnc(int) => int) inner): Keep { return wrap(|int x| -> inner(x) * 2); }";
    let main = "
        pub fnc main(): int { return twice(|int x| -> x).run(20) + wrap(|int x| -> x).run(0); }";
    for source in [format!("{keep}{wrap}{main}"), format!("{wrap}{keep}{main}")] {
        assert_eq!(run(&source), Some(42), "{source}");
    }
}

#[test]
fn loops_and_assignments_take_both_spellings() {
    let source = "pub fnc main(): int {
          let int x = 0;
          while x < 20 { set x = x + 1; }
          while x < 40 do set x <- x + 1; done
          x = x + 2;
          return x;
        }";
    assert_eq!(run(source), Some(42));
}

/// The calls need the scheduler, which is in the LLVM repository. Set the
/// variables that `scripts/replay-cranelift-native.py` reads.
#[test]
#[ignore = "needs a checkout of atto-source.llvm for the native runtime"]
fn suspending_functions_run() {
    let script =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scripts/replay-cranelift-native.py");
    for (path, expected, _) in fixtures("pass") {
        let output = Command::new("python3")
            .arg(&script)
            .arg("--platform=cli")
            .arg(&path)
            .output()
            .unwrap();
        let (exit, prints) = expected.split_once(", prints ").unwrap_or((&expected, ""));
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(
            (
                output.status.code(),
                stdout.split_whitespace().collect::<Vec<_>>().join(" ")
            ),
            (
                exit.strip_prefix("exit ").unwrap().parse().ok(),
                prints.to_owned()
            ),
            "{}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
