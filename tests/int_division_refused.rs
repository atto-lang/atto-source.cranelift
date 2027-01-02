//! int / int gives a double (atto-spec decisions/2026-12-31-int-division.md). Only
//! the nominal front end has a double. The others must refuse the operator and
//! never truncate.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use std::{fs, path::PathBuf, process::Command};

struct Workspace(PathBuf);

impl Workspace {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("atto-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn command(&self, verb: &str, source: &str) -> (bool, String, String) {
        let path = self.0.join("main.atto");
        fs::write(&path, source).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg(verb)
            .arg(&path)
            .output()
            .unwrap();
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
        (out.status.success(), text(&out.stdout), text(&out.stderr))
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn every_front_end_refuses_int_by_int() {
    let space = Workspace::new("int-division");
    for source in [
        // scalar
        "fnc main():int{return 7 / 2;}",
        "fnc main():int{return 4/2;}",
        "fnc main():int{return 1 / 0;}",
        // Truncating here would change the answer without a type error.
        "fnc main():int{if 5 > 9 / 2 { return 1; } return 0;}",
        // linked functions, also in code that never runs
        "pub fnc half(int a): int { return a / 2; } pub fnc main(): int { return half(84); }",
        "pub fnc main(): int { if false then return 1 / 2; fi return 42; }",
        // inside an Option, which another front end reads
        "pub fnc main(int n) -> int { val Option<int> x = n eq 0 ? None : Some(42 / n); return trap! x.unwrap() |> match<int> over on Ok(v): int -> v, on Err(): int -> 7, end; }",
        // units are declared, but these two values have none
        "define dimension Length; define unit Meter: Length; fnc main():int{return 7 / 2;}",
        // sized integers follow the same rule
        "type Narrow = i32 where self > 0; pub fnc main() -> int { val Narrow a = 42; val Narrow b = 2; return a / b; }",
        "type Narrow = i32 where self > 0; pub fnc main() -> int { val Narrow a = 42; return a / 2; }",
    ] {
        for verb in ["run", "ir", "check"] {
            let (ok, stdout, stderr) = space.command(verb, source);
            assert!(!ok && stdout.is_empty(), "{verb} {source}: {stdout}");
            assert!(
                stderr.contains("E_INT_DIVISION"),
                "{verb} {source}: {stderr}"
            );
            assert!(
                stderr.contains("Integer.div_trunc"),
                "{verb} {source}: {stderr}"
            );
        }
    }
}

/// `Integer.div_trunc` takes two values of one integer type and gives that type
/// (atto-spec language/integer-operations.md, #1289).
#[test]
fn div_trunc_takes_one_integer_type() {
    let space = Workspace::new("div-trunc-width");
    let narrow = "type Narrow = i32 where self > 0; type Small = i32 where self < 0;";
    let run = |body: &str| {
        let (ok, stdout, stderr) = space.command(
            "run",
            &format!("{narrow} pub fnc main() -> int {{ {body} }}"),
        );
        if ok { Ok(stdout) } else { Err(stderr) }
    };
    for (body, want) in [
        (
            "val Narrow a = 85; val Narrow b = 2; return Integer.div_trunc(a, b);",
            "42",
        ),
        ("val Narrow a = 85; return Integer.div_trunc(a, 2);", "42"),
        ("val Small a = -85; return Integer.div_trunc(a, 2);", "-42"),
        ("val Small a = -2; return Integer.div_trunc(85, a);", "-42"),
        (
            "val int a = 85; val int b = 2; return Integer.div_trunc(a, b);",
            "42",
        ),
    ] {
        assert_eq!(run(body).as_deref(), Ok(want), "{body}");
    }
    for (body, why) in [
        (
            "val Narrow a = 85; val int b = 2; return Integer.div_trunc(a, b);",
            "one integer type",
        ),
        (
            "val int a = 85; val Narrow b = 2; return Integer.div_trunc(a, b);",
            "one integer type",
        ),
        (
            "val Narrow a = 85; return Integer.div_trunc(a, 4294967296);",
            "E_I32_RANGE",
        ),
        // i32 min / -1 does not fit i32, so it must not become an int
        (
            "val Small a = -2147483648; val Small b = -1; return Integer.div_trunc(a, b);",
            "",
        ),
    ] {
        let error = run(body).expect_err(body);
        assert!(error.contains(why), "{body}: {error}");
    }
}

#[test]
fn quantities_keep_their_own_division() {
    let space = Workspace::new("quantity-division");
    let units = "define dimension Length; define unit Meter: Length;";
    let source = format!("{units} fnc main():int{{return 84.<Meter> / 2.<Meter>;}}");
    let (ok, stdout, stderr) = space.command("run", &source);
    assert!(ok, "{stderr}");
    assert_eq!(stdout, "42");
}

#[test]
fn the_nominal_front_end_never_truncates() {
    let source = |value: &str| format!("pub fnc main(): int {{ let int n = 84; return {value}; }}");
    assert_eq!(
        nominal_guest::run(&source("Integer.div_trunc(n, 2)")),
        Some(42)
    );
    assert_eq!(
        nominal_guest::run(&source("n / 8 == 10.5 ? 1 : 2")),
        Some(1)
    );
    let error = nominal_guest::compile(&source("n / 2")).unwrap_err();
    assert!(error.contains("Integer.div_trunc"), "{error}");
}
