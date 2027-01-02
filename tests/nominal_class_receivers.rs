//! `mtd (self: Class) name(...)` adds a method to a class of the same unit.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};

const COUNTER: &str = "define class Counter as
  let int n = 1;
  pub own(): int { return self.n; }
end
";

fn counter(methods: &str, main: &str) -> String {
    format!("{COUNTER}{methods}\npub fnc main(): int {{ {main} }}")
}

#[test]
fn every_receiver_spelling_adds_a_method() {
    let source = counter(
        "pub mtd (mut self: Counter) add(int by): int { self.n = self.n + by; return self.n; }
         pub mtd (self: Counter) twice(): int { return self.n * 2; }
         pub mtd (Counter self) plus(int by): int { return self.own() + by; }
         pub mtd (Counter) ten(): int { return self.plus(9) * 10; }",
        "val c = new Counter(); c.add(4); return c.twice() * 10000 + c.plus(2) * 1000 + c.ten();",
    );
    // n is 5: twice 10, plus(2) 7, ten (5 + 9) * 10
    assert_eq!(run(&source), Some(107_140));
}

#[test]
fn a_method_that_names_only_its_owner_may_write() {
    let methods = "pub mtd (Counter) add(int by): void { self.n = self.n + by; return; }";
    let call = |loan: &str| {
        format!(
            "{methods}
             fnc bump({loan}Counter c): void {{ c.add(4); return; }}"
        )
    };
    let main = "val c = new Counter(); c.add(4); return c.own();";
    assert_eq!(run(&counter(methods, main)), Some(5));
    // The write is part of the signature, so a read-only borrow cannot call it.
    let error = compile(&counter(&call(""), "return 1;")).unwrap_err();
    assert!(error.contains("E_BORROW"), "{error}");
    compile(&counter(&call("mut "), "return 1;")).unwrap();
}

#[test]
fn a_method_may_come_before_its_class() {
    let source = format!(
        "pub mtd (self: Counter) next(): int {{ return self.n + 1; }}\n{COUNTER}
         pub fnc main(): int {{ val c = new Counter(); return c.next(); }}"
    );
    assert_eq!(run(&source), Some(2));
}

#[test]
fn the_receiver_and_visibility_rules_still_apply() {
    for (methods, main, message) in [
        // A read-only receiver cannot write, and `mut` needs a writable owner.
        (
            "pub mtd (self: Counter) add(): void { self.n = 2; return; }",
            "return 1;",
            "E_BORROW",
        ),
        (
            "pub mtd (mut self: Counter) add(): void { self.n = 2; return; }",
            "const Counter c = new Counter(); c.add(); return 1;",
            "",
        ),
        // Private unless `pub`.
        (
            "mtd (self: Counter) hidden(): int { return self.n; }",
            "val c = new Counter(); return c.hidden();",
            "",
        ),
        (
            "pub mtd (self: Counter) own(): int { return 7; }",
            "return 1;",
            "E_DUPLICATE",
        ),
        (
            "pub mtd (self: Missing) own(): int { return 7; }",
            "return 1;",
            "E_UNLINKED: unknown class or actor Missing",
        ),
        (
            "pub mtd (mut Counter) own2(): int { return 7; }",
            "return 1;",
            "mut self: Owner",
        ),
        (
            "pub mtd (self: Counter) seen() -> int using state.read { return 7; }",
            "return 1;",
            "a class method has no `using state` clause",
        ),
    ] {
        let source = counter(methods, main);
        let error = compile(&source).expect_err(methods);
        assert!(
            error.contains("E_NOMINAL_SOURCE") && error.contains(message),
            "{methods}\n{error}"
        );
    }
}
