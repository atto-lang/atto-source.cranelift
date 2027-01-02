//! `guard` (atto-spec 29): both spellings, and every way to leave a guard.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};

/// Every source marks its failure blocks with `<<` and `>>`; both spellings must agree.
fn each_form(source: &str, check: impl Fn(&str)) {
    for (open, close) in [("{", "}"), ("else", "end")] {
        check(&source.replace("<<", open).replace(">>", close));
    }
}

fn returns(expected: i64, source: &str) {
    each_form(source, |source| {
        assert_eq!(run(source), Some(expected), "{source}")
    });
}

fn refused(message: &str, source: &str) {
    each_form(source, |source| {
        let error = compile(source).expect_err(source);
        assert!(error.contains(message), "{source}\n{error}");
    });
}

#[test]
fn a_failed_test_returns_and_a_passed_one_continues() {
    let source = |value: &str| {
        format!(
            "fnc pick(int x): int {{ guard x > 0 << return 7; >> return 42; }}\n\
             pub fnc main(): int {{ return pick({value}); }}"
        )
    };
    returns(7, &source("0"));
    returns(42, &source("1"));
}

#[test]
fn tests_run_in_order_until_one_fails() {
    // The division would fail if the second test ran.
    returns(
        8,
        "pub fnc main(): int { let int zero = 0; guard zero > 0, Integer.div_trunc(1, zero) > 0 << return 8; >> return 1; }",
    );
    returns(
        9,
        "pub fnc main(): int { let int n = 3; guard n > 0, n < 5, n != 3 << return 9; >> return 1; }",
    );
}

#[test]
fn a_guard_breaks_or_continues_the_loop_around_it() {
    returns(
        42,
        "pub fnc main(): int { let int n = 0; loop { guard n < 42 << break; >> set n <- n + 1; } return n; }",
    );
    returns(
        12,
        "pub fnc main(): int {
           let int sum = 0;
           for (let int n = 1; n <= 5; n++) { guard n > 2 << continue; >> set sum <- sum + n; }
           return sum;
         }",
    );
    // The two arms of one failure block may leave in different ways.
    returns(
        5,
        "pub fnc main(): int {
           let int n = 0;
           loop {
             set n <- n + 1;
             guard n > 9 << if n == 5 { break; } else { continue; } >>
             return 0;
           }
           return n;
         }",
    );
}

#[test]
fn an_inner_guard_leaves_the_outer_else_alone() {
    returns(
        42,
        "pub fnc main(): int { if 1 > 0 do guard 1 > 0 << return 5; >> else return 7; fi return 42; }",
    );
}

#[test]
fn a_void_function_may_return_void() {
    for exit in ["return;", "^;", "^ void;", "return void;", "^ void"] {
        returns(
            42,
            &format!(
                "fnc check(int x): void {{ guard x > 0 << {exit} >> return; }}\n\
                 pub fnc main(): int {{ check(0); check(1); return 42; }}"
            ),
        );
    }
}

#[test]
fn a_block_that_does_not_always_leave_the_guard_is_refused() {
    for body in [
        "",
        "let int x = 1;",
        "if 1 > 0 { return 1; }",
        "loop { break; }",
        "throw! new Error(\"bad\");",
        "panic(\"bad\");",
        "if 1 > 0 { panic(\"bad\"); } return 1;",
    ] {
        refused(
            "E_GUARD",
            &format!(
                "pub fnc main(): int {{ loop {{ guard 1 > 0 << {body} >> return 2; }} return 0; }}"
            ),
        );
    }
}

#[test]
fn other_malformed_guards_are_refused() {
    for jump in ["break", "continue"] {
        refused(
            "loop control outside loop",
            &format!("pub fnc main(): int {{ guard 1 > 0 << {jump}; >> return 0; }}"),
        );
    }
    refused(
        "",
        "pub fnc main(): int { guard 1 << return 1; >> return 0; }",
    );
    refused(
        "",
        "pub fnc main(): int { guard 1 > 0 << return void; >> return 0; }",
    );
    refused(
        "",
        "pub fnc main(): int { let int guard = 1; return guard; }",
    );
    for block in [
        "{ return 1; end",
        "else return 1; }",
        "else { return 1; }",
        "else return 1; fi",
        "{ return 1; } else return 2; end",
        "{ return 1; } fi",
    ] {
        let source = format!("pub fnc main(): int {{ guard 1 > 0 {block} return 0; }}");
        assert!(compile(&source).is_err(), "{source}");
    }
}
