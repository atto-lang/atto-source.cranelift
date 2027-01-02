//! `eq` / `neq` are the canonical comparisons, and on scalars `==` / `!=` mean
//! the same. Attached structs must compile both spellings to the same object.
#![cfg(all(unix, target_pointer_width = "64"))]
use std::{fs, process::Command};

const SOURCE: &str = include_str!("fixtures/attached_scalar_mutable.atto");

fn compile(name: &str, source: &str) -> Result<Vec<u8>, String> {
    let path =
        std::env::temp_dir().join(format!("atto-attached-{name}-{}.atto", std::process::id()));
    fs::write(&path, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("emit-attached-struct-object")
        .arg(&path)
        .output()
        .unwrap();
    fs::remove_file(&path).unwrap();
    if output.status.success() {
        assert!(!output.stdout.is_empty());
        Ok(output.stdout)
    } else {
        assert!(output.stdout.is_empty());
        Err(String::from_utf8(output.stderr).unwrap())
    }
}

/// A program that overflows exactly when `comparison` is true. The overflow
/// keeps the comparison in the object; an unused one would be optimized away.
fn program(comparison: &str) -> String {
    let flag = "define struct Flag { bool value; } with { constructor(bool value) { self.value = value; } }\n";
    let use_it =
        format!("p.shift(10); let flag = Flag(({comparison}) && 9223372036854775807 + p.y < 0);");
    format!("{flag}{}", SOURCE.replace("p.shift(10);", &use_it))
}

#[test]
fn both_spellings_compile_to_the_same_object() {
    let fixture = SOURCE.replace("self.x == 0 && self.y == 0", "self.x eq 0 && self.y eq 0");
    assert_ne!(fixture, SOURCE);
    assert_eq!(
        compile("fixture-eq", &fixture).unwrap(),
        compile("fixture", SOURCE).unwrap()
    );

    for (symbol, word) in [
        ("p.x == 1", "p.x eq 1"),
        ("p.x != 1", "p.x neq 1"),
        ("p.is_origin() == false", "p.is_origin() eq false"),
        // One precedence level: below `+` and `<`, above `&&`, left to right.
        ("p.x + 1 == 2 && p.y != 3", "p.x + 1 eq 2 && p.y neq 3"),
        ("p.x < 2 == true != false", "p.x < 2 eq true neq false"),
    ] {
        let expected = compile("symbol", &program(symbol)).unwrap();
        let actual = compile("word", &program(word)).unwrap();
        assert_eq!(actual, expected, "{word}");
    }
}

#[test]
fn eq_and_neq_stay_distinct_and_typed() {
    let eq = compile("eq", &program("p.x eq 1")).unwrap();
    let neq = compile("neq", &program("p.x neq 1")).unwrap();
    assert_ne!(eq, neq);

    for invalid in [
        "p.x eq true",
        "p.x neq false",
        "p.x eq",
        "eq 1",
        "p.x equals 1",
    ] {
        assert!(compile("invalid", &program(invalid)).is_err(), "{invalid}");
    }
}
