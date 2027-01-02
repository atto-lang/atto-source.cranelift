//! Compile, link and run the same window reads on both native backends.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};

fn program(result: &str) -> String {
    format!(
        "pub fnc main(): int {{
        val Array<int> a = [10,42,30];
        val int lo = 1;
        return {result};
    }}"
    )
}

#[test]
fn half_open_windows_and_methods() {
    for (expr, expected) in [
        ("a[lo:2][0]", 42),
        ("a[:2].get(1)", 42),
        ("a[lo:][0]", 42),
        ("a[:].len()", 3),
        ("a.slice(-2,3).get(0)", 42),
        ("a[3:1].len()", 0),
        ("a[3:].len()", 0),
        ("a.len() + a[0]", 13),
    ] {
        assert_eq!(run(&program(expr)), Some(expected), "{expr}");
    }
    assert_eq!(
        run("pub fnc main(): int {
        val t = (10,42,30);
        return t[1:2][0] + t.len() - t[:].len();
    }"),
        Some(42)
    );
}

#[test]
fn bounds_are_relative_to_the_window() {
    for expr in [
        "a[0:1][1]",
        "a[1:1][0]",
        "a[-4:].len()",
        "a[:4].len()",
        "a[1:][-1]",
        "a[1:][9223372036854775807]",
        "a[-9223372036854775808:].len()",
    ] {
        assert_eq!(run(&program(expr)), None, "{expr}");
    }
}

#[test]
fn deny_unproved_views_before_emitting_an_object() {
    for expr in [
        "a[:]",
        "a[::2][0]",
        "a[true:].len()",
        "a[:].set(0,1)",
        "a[:].get()",
    ] {
        assert!(compile(&program(expr)).is_err(), "{expr}");
    }
    for statement in ["val x = a[:];", "a[1:][0] = 7;", "a[:].add(1);"] {
        let source = format!(
            "pub fnc main(): int {{ let mut Array<int> a = [1,2]; {statement} return 0; }}"
        );
        assert!(compile(&source).is_err(), "{statement}");
    }
}
