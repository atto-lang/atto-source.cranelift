//! Bare calls keep lexical scoping, receiver identity and write effects.
#[path = "support/nominal_guest.rs"]
mod guest;
use guest::{compile, run};

const CELL: &str = "
fnc read(): int { return 99; }
fnc bump(int n): int { return 0; }
define class Cell as
  let int n = 40;
  read(): int { return self.n; }
  bump(int n): int { self.n = self.n + n; return read(); }
  pub value(): int { return read(); }
  pub next(mut this)(): int { return bump(1); }
  pub update(): int { return bump(2); }
end
";

fn program(body: &str) -> String {
    format!("{CELL} pub fnc main(): int {{ {body} }}")
}

#[test]
fn bare_calls_use_the_declared_receiver_and_propagate_writes() {
    let source = program(
        "val a = new Cell(); val b = new Cell();
         a.next(); a.next(); b.update(); return a.value() + b.value();",
    );
    assert_eq!(run(&source), Some(84));
    assert_eq!(
        run(&program("let c = new Cell(); return c.value();")),
        Some(40)
    );
    let error = compile(&program("let c = new Cell(); return c.update();")).unwrap_err();
    assert!(error.contains("E_MUTABILITY"), "{error}");
}

#[test]
fn wrong_arity_and_shadowing_cannot_fall_back_to_a_free_function() {
    let source = program("return 42;");
    let wrong = source.replace(
        "read(): int { return self.n;",
        "read(int arg): int { return self.n;",
    );
    let error = compile(&wrong).unwrap_err();
    assert!(error.contains("unknown method or arity read"), "{error}");
    let local = source.replace("return read();", "let int read = 7; return read();");
    let error = compile(&local).unwrap_err();
    assert!(error.contains("local 'read' shadows"), "{error}");
}

#[test]
fn a_static_method_has_no_implicit_receiver_even_with_a_class_parameter() {
    let source = "
        fnc read(): int { return 42; }
        define class Cell as
          read(): int { return 0; }
          pub static fnc probe(Cell c): int { return read(); }
        end
        pub fnc main(): int { val c = new Cell(); return Cell.probe(c); }
    ";
    assert_eq!(run(source), Some(42));
}
