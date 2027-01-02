//! A suspending call that is kept and awaited later (atto-spec,
//! `language/mutex-async-lease-and-suspension-v1.md`): the arguments are
//! evaluated once by the call, the body starts at the `await`, and a call that
//! is never awaited never runs. The first line of each fixture says what to expect.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};
use std::{fs, path::PathBuf, process::Command};

fn fixtures(kind: &str) -> Vec<(PathBuf, String, String)> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/held-calls-v1")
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
fn every_way_to_keep_a_call_compiles() {
    for (path, _, source) in fixtures("pass") {
        if let Err(error) = compile(&source) {
            panic!("{}: {error}", path.display());
        }
    }
}

#[test]
fn a_call_that_cannot_be_kept_says_why() {
    for (path, reason, source) in fixtures("reject") {
        let error = compile(&source).expect_err(&path.display().to_string());
        assert!(error.contains(&reason), "{}: {error}", path.display());
    }
}

#[test]
fn a_kept_call_evaluates_its_arguments_and_runs_nothing() {
    let source = "
        define class Log as pub let int n; end
        fnc note(mut Log log, int digit): int { set log.n <- log.n * 10 + digit; return digit; }
        susp fnc never(int a, int b): int { panic! Error(\"ran\"); }
        fnc start(mut Log log): Future<int> { return never(note(borrow! log, 1), note(borrow! log, 2)); }
        pub fnc main(): int {
          let mut Log log = new Log(0);
          val p = start(borrow! log);
          val q = never(note(borrow! log, 3), 4);
          return log.n;
        }";
    assert_eq!(run(source), Some(123));
}

/// The calls that are awaited need the scheduler, which is in the LLVM
/// repository. Set the variables that `scripts/replay-cranelift-native.py` reads.
#[test]
#[ignore = "needs a checkout of atto-source.llvm for the native runtime"]
fn kept_calls_run_when_they_are_awaited() {
    let script =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scripts/replay-cranelift-native.py");
    for (path, expected, source) in fixtures("pass") {
        let platform = if source.contains("susp fnc main") {
            "--platform=cli"
        } else {
            "--platform=server"
        };
        let output = Command::new("python3")
            .arg(&script)
            .arg(platform)
            .arg(&path)
            .output()
            .unwrap();
        let (exit, prints) = expected.split_once(", prints ").unwrap_or((&expected, ""));
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut lines = stdout.split_whitespace().collect::<Vec<_>>();
        lines.sort_unstable();
        assert_eq!(
            (output.status.code(), lines.join(" ").as_str()),
            (exit.strip_prefix("exit ").unwrap().parse().ok(), prints),
            "{}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
