//! `nb readch ch` and `nb writech ch, v` start an operation and give a `Future`
//! (atto-spec decisions/2027-01-02-channel-words.md). The programs in
//! tests/fixtures/channel-words-v1 also run, with the native runtime, in
//! scripts/test-native-programs.sh.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::compile;
use std::{fs, path::Path};

fn fixtures(kind: &str) -> Vec<(String, String)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/channel-words-v1")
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
fn uses(object: &[u8], symbol: &str) -> bool {
    object
        .windows(symbol.len())
        .any(|at| at == symbol.as_bytes())
}
/// `main` of a program with one channel of integers.
fn program(body: &str) -> String {
    format!("pub susp fnc main(): int {{ val Channel<int> ch = Channel<int>.bounded(1); {body} }}")
}

#[test]
fn started_operations_compile_to_their_runtime_calls() {
    for (name, source) in fixtures("pass") {
        let object = compile(&source).unwrap_or_else(|error| panic!("{name}: {error}"));
        if source.contains("nb") {
            assert!(uses(&object, "atto_source_channel_start_read_v1"), "{name}");
        }
    }
}
#[test]
fn a_program_without_nb_needs_no_newer_runtime() {
    let object = compile(&program("writech ch, 1; do readch ch; return 1;")).unwrap();
    assert!(!uses(&object, "atto_source_channel_start"));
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
fn both_spellings_give_the_same_object() {
    let body = "val f = nb readch ch; nb writech ch, 1; return await f;";
    let old = compile(&program(body)).unwrap();
    let new = compile(&program(&body.replace("nb ", "nb! "))).unwrap();
    assert_eq!(old, new);
}
#[test]
fn nb_is_a_reserved_word() {
    let error = compile("pub fnc main(): int { let int nb = 2; return nb; }").unwrap_err();
    assert!(error.contains("E_RESERVED"), "{error}");
}
