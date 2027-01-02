//! `stdio.print` writes a value without ending the line.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, output, writes};

#[test]
fn print_leaves_the_line_open() {
    let source = r#"
        fnc part(String text): void { stdio.print(text); return; }
        pub fnc main(): int {
          stdio.print("a"); stdio.print(""); part("bc"); stdio.println("d");
          stdio.println(""); stdio.print("e"); stdio.println("");
          return 42;
        }"#;
    assert_eq!(output(source), "abcd\n\ne\n42\n");
}

/// Two writes would let a message of another thread in between a line and its end.
#[test]
fn a_line_and_its_end_are_one_write() {
    let source = r#"
        pub fnc main(): int {
          stdio.println("a line"); stdio.print("open"); stdio.print(""); stdio.println("");
          return 42;
        }"#;
    assert_eq!(writes(source), ["a line\n", "open", "\n", "42\n"]);
}

#[test]
fn print_takes_one_value_with_a_text() {
    for (call, expected) in [
        ("stdio.print()", "stdio output arity"),
        ("stdio.print(1, 2)", "stdio output arity"),
        (
            "stdio.print(|int x| : int -> x)",
            "E_DISPLAY: cannot write a function",
        ),
    ] {
        let error =
            compile(&format!("pub fnc main(): int {{ {call}; return 0; }}")).expect_err(call);
        assert!(error.contains(expected), "{call}: {error}");
    }
}
