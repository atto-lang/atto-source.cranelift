//! Conditional statements (atto-spec 27): `if c { }`, `if c do … fi`,
//! `do if c then … fi`, and the negated heads `ifnot` and `unless`.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};

/// `statement` runs for `n` = 1, 2 and 3 and must return `expected`; 0 means that no
/// arm ran.
fn picks(expected: [i64; 3], statement: &str) {
    let rest = if expected.contains(&0) {
        "return 0;"
    } else {
        ""
    };
    for (n, expected) in (1..).zip(expected) {
        let source = format!(
            "fnc pick(int n): int {{\n{statement}\n{rest}\n}}\n\
             pub fnc main(): int {{ return pick({n}); }}"
        );
        assert_eq!(run(&source), Some(expected), "n = {n}\n{source}");
    }
}

fn refused(statement: &str) {
    // Each one is a syntax error; nothing else is wrong with these programs.
    let source = format!("pub fnc main(): int {{\nval n = 1;\n{statement}\nreturn 0;\n}}");
    let error = compile(&source).expect_err(&source);
    assert!(
        error.contains("expected ") || error.contains("requires bool") || error.contains("prefix"),
        "{source}\n{error}"
    );
}

#[test]
fn every_spelling_selects_the_same_arm() {
    picks([1, 0, 0], "if n == 1 { return 1; }");
    picks([1, 0, 0], "if n == 1 do return 1; fi");
    picks([1, 0, 0], "do if n == 1 then return 1; fi");
    picks([1, 9, 9], "do if n == 1 then return 1; else return 9; fi");
    picks(
        [1, 2, 9],
        "do if n == 1 then return 1; elif n == 2 then return 2; else return 9; fi",
    );
}

#[test]
fn ifnot_and_unless_negate_only_their_own_test() {
    for head in ["ifnot", "unless"] {
        picks([0, 1, 1], &format!("{head} n == 1 {{ return 1; }}"));
        picks(
            [5, 1, 1],
            &format!("{head} n == 1 {{ return 1; }} else {{ return 5; }}"),
        );
        picks([0, 1, 1], &format!("{head} n == 1 do return 1; fi"));
        picks([0, 1, 1], &format!("do {head} n == 1 then return 1; fi"));
        // n = 1 and 2 pass the first test, and `elif` is an ordinary test.
        picks(
            [7, 8, 1],
            &format!("{head} n < 3 do return 1; elif n == 1 do return 7; else return 8; fi"),
        );
    }
}

#[test]
fn else_do_on_one_line_is_a_marker_unless_a_nested_do_if_follows() {
    picks([1, 9, 9], "if n == 1 do return 1; else do return 9; fi");
    picks(
        [1, 2, 9],
        "if n == 1 do return 1; else do\nif n == 2 do return 2; fi\nreturn 9; fi",
    );
    picks(
        [1, 2, 9],
        "if n == 1 do return 1; else do if n == 2 then return 2; fi return 9; fi",
    );
    picks(
        [1, 2, 9],
        "if n == 1 do return 1; else\ndo unless n == 3 then return 2; fi return 9; fi",
    );
}

#[test]
fn mixed_or_misplaced_markers_are_refused() {
    for statement in [
        "if n == 1 then return 1; fi",
        "do if n == 1 do return 1; fi",
        "do if n == 1 { return 1; }",
        "do if n == 1 then return 1;",
        "do if n == 1 then return 1; elif n == 2 do return 2; fi",
        "if n == 1 do return 1; elif n == 2 then return 2; fi",
        "if n == 1 do return 1; elif n == 2 { return 2; } fi",
        "do if n == 1 then return 1; else do val two = 2; fi",
        "if n == 1 { return 1; } else do val two = 2; fi",
        "if n == 1 do return 1; else do if n == 1 do return 2; fi fi",
        "ifnot n { return 1; }",
        "val unless = 1;",
    ] {
        refused(statement);
    }
}
