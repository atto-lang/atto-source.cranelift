//! `let mut` and `set x <- e` in the linked scalar lane, run as native code.
use std::{fs, process::Command};

fn run(name: &str, source: &str) -> Result<String, String> {
    let path = std::env::temp_dir().join(format!("atto-assign-{}-{name}.atto", std::process::id()));
    fs::write(&path, source).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("run")
        .arg(&path)
        .output()
        .unwrap();
    fs::remove_file(&path).unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
    if out.status.success() {
        Ok(text(&out.stdout))
    } else {
        assert!(out.stdout.is_empty(), "{source}: {out:?}");
        Err(text(&out.stderr))
    }
}

/// The body becomes a helper, so the program takes the linked lane.
fn call(name: &str, body: &str, argument: i64) -> Result<String, String> {
    run(
        name,
        &format!(
            "pub fnc step(int n): int {{ {body} }}\npub fnc main(): int {{ return step({argument}); }}\n"
        ),
    )
}

#[test]
fn canonical_and_older_spellings_agree() {
    let canonical = "let mut int x = n + 1; set x <- x * 2; \
        if x > 10 do set x <- x - 10; else set x <- 0 - x; fi \
        if x eq 4 do set x <- 40; fi set x <- x + 2; return x;";
    let older = canonical.replace("let mut", "let").replace("<-", "=");
    for (n, expected) in [(6, "42"), (7, "8"), (0, "0"), (-4, "8")] {
        assert_eq!(
            call("canonical", canonical, n).as_deref(),
            Ok(expected),
            "{n}"
        );
        assert_eq!(call("older", &older, n).as_deref(), Ok(expected), "{n}");
    }
}

#[test]
fn an_arrow_in_an_expression_is_still_a_comparison() {
    for (n, expected) in [(-2, "1"), (-1, "0"), (3, "0")] {
        assert_eq!(
            call("compare", "if n <-1 do return 1; fi return 0;", n).as_deref(),
            Ok(expected)
        );
        let value = "let mut int x = 0; set x <- n <-1 ? 1 : 0; return x;";
        assert_eq!(call("nested", value, n).as_deref(), Ok(expected));
    }
}

#[test]
fn unwritable_targets_and_malformed_arrows_are_rejected() {
    for (name, body) in [
        ("val", "val int x = 1; set x <- 2; return x;"),
        ("param", "set n <- 2; return n;"),
        ("unbound", "set y <- 2; return n;"),
        ("spaced", "let mut int x = 1; set x < - 2; return x;"),
        ("bool", "let mut int x = 1; set x <- true; return x;"),
        ("reversed", "let mut int x = 1; set x -> 2; return x;"),
        ("mut-only", "mut int x = 1; return x;"),
    ] {
        let message = call(name, body, 1).unwrap_err();
        assert!(!message.contains("panicked"), "{name}: {message}");
    }
}

#[test]
fn a_file_module_uses_the_canonical_spelling() {
    let source = "define module hash as\n  pub fnc step(int state): int {\n    let mut int next = state * 31;\n    \
        if next >= 100 do set next <- next - 100; fi\n    return next;\n  }\nend\n\
        pub fnc main(): int { return hash.step(4) + 18; }\n";
    assert_eq!(run("module", source).as_deref(), Ok("42"));
}
