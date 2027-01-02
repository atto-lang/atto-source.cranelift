//! `stdio.print` writes a value without ending the line.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, output};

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

#[test]
fn print_takes_one_plain_value() {
    for (call, expected) in [
        ("stdio.print()", "stdio output arity"),
        ("stdio.print(1, 2)", "stdio output arity"),
        (
            "stdio.print(new Array<int>())",
            "unsupported stdio output value",
        ),
    ] {
        let error =
            compile(&format!("pub fnc main(): int {{ {call}; return 0; }}")).expect_err(call);
        assert!(error.contains(expected), "{call}: {error}");
    }
}
