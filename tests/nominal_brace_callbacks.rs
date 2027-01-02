//! Callbacks with their parameters inside the braces, their result types, and the
//! outcome callbacks of `do readch` and `do writech`. The programs in
//! tests/fixtures/brace-callbacks-v1 also run, with the native runtime, in
//! scripts/test-native-programs.sh.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};
use std::{fs, path::Path};

fn fixtures(kind: &str) -> Vec<(String, String)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/brace-callbacks-v1")
        .join(kind);
    let programs: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .map(|path| {
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            (name, fs::read_to_string(path).unwrap())
        })
        .collect();
    assert!(!programs.is_empty());
    programs
}

#[test]
fn every_form_compiles() {
    for (name, source) in fixtures("pass") {
        compile(&source).unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}
#[test]
fn other_forms_are_refused_by_name() {
    for (name, source) in fixtures("reject") {
        let wanted = source
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("// expect: "))
            .unwrap();
        let error = compile(&source).expect_err(&name);
        assert!(error.contains(wanted), "{name}: {error}");
    }
}
#[test]
fn brace_and_pipe_heads_give_the_same_values() {
    for callback in [
        "|int n|: int -> n + 1",
        "|int n|: int -> { ^ n + 1; }",
        "{ |int n|: int -> ^ n + 1; }",
        "{ |n: int| -> int :: n + 1 }",
        "{ |int n| -> <int> :: n + 1 }",
        "{ n -> ^ n + 1; } as Fnc<int, (int)>",
        "{ |int n| -> ^ n + 1; } as Fnc<(int)>",
    ] {
        let source = format!("pub fnc main(): int {{ val f = {callback}; return f(41); }}");
        assert_eq!(run(&source), Some(42), "{callback}");
    }
}
#[test]
fn val_is_reserved_outside_a_callback_that_names_it() {
    for body in ["return val;", "val f = { |int n| -> ^ val; }; return f(1);"] {
        let error = compile(&format!("pub fnc main(): int {{ {body} }}")).unwrap_err();
        assert!(error.contains("E_RESERVED"), "{body}: {error}");
    }
}
#[test]
fn a_record_or_a_block_is_not_a_callback() {
    let source = "pub fnc main(): int { let int n = 1; if n == 1 { set n <- 42; } return n; }";
    assert_eq!(run(source), Some(42));
}
