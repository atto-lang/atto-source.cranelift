//! Interface methods declared with `susp` (atto-spec,
//! `language/implements-receiver-conformance-v1.md`): waiting is part of the
//! contract, and a caller that knows only the interface can await the method.
//! A wait may also stand inside a larger expression (`nested-waits-v1`).
//! The first line of each fixture says what to expect.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::compile;
use std::{fs, path::PathBuf, process::Command};

fn fixtures(kind: &str) -> Vec<(PathBuf, String, String)> {
    let mut found = Vec::new();
    for group in ["waiting-interfaces-v1", "nested-waits-v1"] {
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(group)
            .join(kind);
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let source = fs::read_to_string(&path).unwrap();
            let expected = source.lines().next().unwrap();
            let expected = expected.strip_prefix("// ").unwrap().to_owned();
            found.push((path, expected, source));
        }
    }
    found.sort();
    found
}

#[test]
fn waiting_interface_calls_compile() {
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

/// An interface that no class implements has no object to call.
#[test]
fn an_interface_without_a_class_compiles() {
    let source = "
        define interface Source as susp read(int at): int; end
        susp fnc ask(Source input): int { return await input.read(1); }
        pub susp fnc main(): int { return 42; }";
    compile(source).unwrap();
}

/// An ordinary function sleeps as an actor does. Plain milliseconds work there too,
/// and a function named `sleep` in the file comes first.
#[test]
fn an_ordinary_function_sleeps() {
    for source in [
        "pub susp fnc main(): int { await sleep(1ms); await sleep(500us); return 42; }",
        "pub susp fnc main(): int { val int pause = 2; await sleep(pause); await sleep(1); return 42; }",
        "fnc sleep(int n): int { return n; } pub fnc main(): int { return sleep(42); }",
    ] {
        compile(source).unwrap_or_else(|error| panic!("{source}: {error}"));
    }
    let error = compile("pub fnc main(): int { sleep(1); return 42; }").unwrap_err();
    assert!(error.contains("a function that can suspend"), "{error}");
}

/// The scheduler is in the LLVM repository. Set the variables that
/// `scripts/replay-cranelift-native.py` reads.
#[test]
#[ignore = "needs a checkout of atto-source.llvm for the native runtime"]
fn waiting_interface_calls_run() {
    let script =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scripts/replay-cranelift-native.py");
    for (path, expected, _) in fixtures("pass") {
        let output = Command::new("python3")
            .arg(&script)
            .arg("--platform=cli")
            .arg(&path)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            expected.strip_prefix("exit ").unwrap().parse().ok(),
            "{}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
