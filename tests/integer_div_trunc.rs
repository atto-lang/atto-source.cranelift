//! Integer.div_trunc is whole-number division that truncates toward zero.
//! Every case runs as native code, in the scalar and the linked lane.
use std::{fs, path::PathBuf, process::Command};

const MIN: &str = "-9223372036854775808";
const MAX: &str = "9223372036854775807";
const ZERO: &str = "integer divisor zero";
const OVERFLOW: &str = "i64 arithmetic overflow";

struct Workspace(PathBuf);

impl Workspace {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("atto-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    /// The printed result, or the diagnostic.
    fn run(&self, source: &str, args: &[&str]) -> Result<String, String> {
        let path = self.0.join("main.atto");
        fs::write(&path, source).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("run")
            .arg(&path)
            .args(args)
            .output()
            .unwrap();
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
        if out.status.success() {
            assert!(out.stderr.is_empty(), "{source}: {out:?}");
            return Ok(text(&out.stdout));
        }
        assert_eq!(out.status.code(), Some(1), "{source}: {out:?}");
        assert!(out.stdout.is_empty(), "{source}: {out:?}");
        Err(text(&out.stderr))
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn truncates_toward_zero_and_reports_checked_failures() {
    let space = Workspace::new("div-trunc");
    for (left, right, expected) in [
        ("7", "2", "3"),
        ("-7", "2", "-3"),
        ("7", "-2", "-3"),
        ("-7", "-2", "3"),
        ("1", "2", "0"),
        ("-1", "2", "0"),
        (MAX, "-1", "-9223372036854775807"),
        (MIN, "1", MIN),
        (MIN, "2", "-4611686018427387904"),
        (MIN, MAX, "-1"),
        (MAX, MIN, "0"),
        ("7", "0", ZERO),
        (MIN, "-1", OVERFLOW),
    ] {
        let scalar = "fnc main(a:int,b:int):int{return Integer.div_trunc(a,b);}";
        let linked = format!(
            "pub fnc divide(int a, int b): int {{ return Integer.div_trunc(a, b); }} \
             pub fnc main(): int {{ return divide({left}, {right}); }}"
        );
        for result in [space.run(scalar, &[left, right]), space.run(&linked, &[])] {
            match result {
                Ok(value) => assert_eq!(value, expected, "{left} by {right}"),
                Err(message) => {
                    assert!(message.ends_with(expected), "{left} by {right}: {message}")
                }
            }
        }
    }
}

#[test]
fn arguments_group_and_evaluate_in_source_order() {
    let space = Workspace::new("div-trunc-order");
    let run = |body: &str, args: &[&str]| {
        space.run(
            &format!("fnc main(a:int,b:int):int{{return {body};}}"),
            args,
        )
    };
    assert_eq!(
        run("Integer.div_trunc(a+1,b-1)*2+2", &["79", "5"]).unwrap(),
        "42"
    );
    assert_eq!(
        run("Integer.div_trunc(Integer.div_trunc(a,b),b)", &["168", "2"]).unwrap(),
        "42"
    );
    // The left operand fails first.
    assert!(
        run("Integer.div_trunc(a+1,b)", &[MAX, "0"])
            .unwrap_err()
            .ends_with(OVERFLOW)
    );
}

#[test]
fn rejects_invalid_calls() {
    let space = Workspace::new("div-trunc-invalid");
    for call in [
        "Integer.div_trunc()",
        "Integer.div_trunc(a)",
        "Integer.div_trunc(a, 2, 3)",
        "Integer.div_trunc(1.5, 2)",
        "Other.div_trunc(a, 2)",
        "Integer.div(a, 2)",
    ] {
        for source in [
            format!("fnc main(a:int):int{{return {call};}}"),
            format!(
                "pub fnc half(int a): int {{ return {call}; }} pub fnc main(): int {{ return half(84); }}"
            ),
        ] {
            let message = space
                .run(&source, &["84"][..usize::from(source.starts_with("fnc"))])
                .unwrap_err();
            assert!(!message.contains("panicked"), "{source}: {message}");
        }
    }
    let boolean = "pub fnc half(bool a): int { return Integer.div_trunc(a, 2); } \
                   pub fnc main(): int { return half(true); }";
    assert!(
        space
            .run(boolean, &[])
            .unwrap_err()
            .contains("E_LINK_INTEGER_OPERANDS")
    );
}
