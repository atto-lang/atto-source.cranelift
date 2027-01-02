//! Shared library sources with a test program, compiled by the nominal front
//! end to a native object, linked and run. Each program returns 42 when every
//! case in it passes.
#[path = "support/nominal_guest.rs"]
mod guest;

/// The shared guests are pinned by hash in several repositories and still open
/// statements with `if c then`. The strict grammar spells that `do if c then`.
fn canonical(source: &str) -> String {
    let lines = source.lines().map(|line| {
        let body = line.trim_start();
        if body.starts_with("if ") && body.contains(" then") {
            let indent = &line[..line.len() - body.len()];
            format!("{indent}do {body}\n")
        } else {
            format!("{line}\n")
        }
    });
    lines.collect()
}

#[test]
fn random_u32_map() {
    let source = include_str!("fixtures/random-u32-map-guest-v1.atto");
    assert_eq!(guest::run(&canonical(source)), Some(42));
}

#[test]
fn philox_word_at() {
    let source = include_str!("fixtures/philox-word-at-v1.atto");
    assert_eq!(guest::run(&canonical(source)), Some(42));
}

#[test]
fn time_index() {
    let source = concat!(
        include_str!("fixtures/time-index-guest-v1/kernels.atto"),
        include_str!("fixtures/time-index-guest-v1/main-suffix.atto")
    );
    assert_eq!(guest::run(&canonical(source)), Some(42));
}

#[test]
fn returned_match_with_block_arms() {
    let program = |arms: &str| {
        format!(
            "fnc read(Option<int> v): int {{ return match v over {arms} end; }}\n\
             pub fnc main(): int {{ return read(Some(40)) + read(None); }}\n"
        )
    };
    let blocks = "on Some(x) -> { val int y = x + 1; return y; } on None -> { return 1; }";
    assert_eq!(guest::run(&program(blocks)), Some(42));
    let values = "on Some(x) -> x + 1, on None -> 1";
    assert_eq!(guest::run(&program(values)), Some(42));
    for arms in [
        "on Some(x) -> { val int y = x; } on None -> { return 1; }",
        "on Some(x) -> { return x; } on None -> { }",
        "on Some(x) -> { return; } on None -> { return 1; }",
        "on Some(x) -> { return x; } on None -> 1",
        "on Some(x) -> x, on None -> { return 1; }",
        "on Some(x) -> { return x; }",
    ] {
        assert!(guest::compile(&program(arms)).is_err(), "{arms}");
    }
}

#[test]
fn the_smallest_int_can_be_written() {
    for (value, expected) in [
        ("-9223372036854775808", Some(i64::MIN)),
        ("-9_223_372_036_854_775_808", Some(i64::MIN)),
        ("-9223372036854775808 + 1", Some(i64::MIN + 1)),
        ("0 - 9223372036854775807", Some(-i64::MAX)),
        ("-9223372036854775808 - 1", None),
    ] {
        let source = format!("pub fnc main(): int {{ return {value}; }}\n");
        assert_eq!(guest::run(&source), expected, "{value}");
    }
    for value in [
        "9223372036854775808",
        "0 - 9223372036854775808",
        "-(9223372036854775808)",
        "-9223372036854775809",
    ] {
        let source = format!("pub fnc main(): int {{ return {value}; }}\n");
        assert!(guest::compile(&source).is_err(), "{value}");
    }
}
