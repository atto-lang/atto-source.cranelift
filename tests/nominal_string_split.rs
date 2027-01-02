//! `String.contains_literal` and `String.split_literal`.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};

#[test]
fn contains_literal_finds_a_part_anywhere() {
    let source = r#"
        fnc has(String text, String part): bool { return text.contains_literal(part); }
        pub fnc main(): int {
          if !has("a-b", "-") || !has("a-b", "a-b") || !has("ab", "b") do return 1; fi
          if has("a-b", "+") || has("a", "ab") || has("", "a") do return 2; fi
          return 42;
        }"#;
    assert_eq!(run(source), Some(42));
}

#[test]
fn split_literal_keeps_every_part() {
    let source = r#"
        fnc parts(String text): int { return text.split_literal("::").size; }
        fnc second(String text): String {
          val pieces = text.split_literal("::");
          if pieces.size < 2 do return "none"; fi
          return pieces.get(1);
        }
        pub fnc main(): int {
          if parts("") != 1 || parts("ab") != 1 || parts("a::b") != 2 || parts("a:b") != 1 do return 1; fi
          if parts("::") != 2 || parts("a::::b") != 3 || parts(":::") != 2 do return 2; fi
          if second("a::b::c") neq "b" || second("a::") neq "" || second("a") neq "none" do return 3; fi
          let int total = 0;
          for (const piece of "x::yy::x".split_literal("::")) {
            if piece eq "x" do set total <- total + 21; fi
          }
          return total;
        }"#;
    assert_eq!(run(source), Some(42));
}

#[test]
fn an_empty_separator_is_a_checked_failure() {
    let source = r#"
        fnc parts(String text, String separator): int { return text.split_literal(separator).size; }
        pub fnc main(): int { return parts("ab", ""); }"#;
    assert_eq!(run(source), None);
}

#[test]
fn both_take_exactly_one_string() {
    for (call, expected) in [
        ("\"a\".split_literal()", "split_literal arity"),
        (
            "\"a\".contains_literal(\"a\", \"b\")",
            "contains_literal arity",
        ),
        ("\"a\".split_literal(1)", "type mismatch"),
        ("\"a\".contains_literal(1)", "type mismatch"),
    ] {
        let source = format!("pub fnc main(): int {{ val made = {call}; return 0; }}");
        let error = compile(&source).expect_err(call);
        assert!(error.contains(expected), "{call}: {error}");
    }
}
