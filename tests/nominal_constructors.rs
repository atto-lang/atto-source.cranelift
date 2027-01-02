//! Constructors that check arguments and finish building through `self`, and
//! `self.field = value` in methods, run as native code.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, compile_package, run, run_package};

const TANK: &str = "
define class Tank as
  pub val int limit;
  pub let int level = 0;
  pub let int fills = 0;
  pub constructor(int limit, int start) {
    if limit < 1 || start > limit do throw! new Error(\"bad tank\"); fi
    let int left = start;
    self.limit = limit;
    while left > 0 do
      self.fill(1);
      set left <- left - 1;
    done
    if self.level != start do throw! new Error(\"not filled\"); fi
  }
  pub fill(mut self)(int by): void {
    self.level = self.level + by;
    if self.level > self.limit do self.level = self.limit; fi
    self.fills = self.fills + 1;
    return;
  }
end
";

fn tank(body: &str) -> Option<i64> {
    run(&format!("{TANK}pub fnc main(): int {{ {body} }}"))
}

#[test]
fn a_constructor_checks_arguments_and_fills_through_self() {
    let body = "val t = new Tank(9, 4); t.fill(3); return t.limit * 100 + t.level * 10 + t.fills;";
    assert_eq!(tank(body), Some(975));
    // Each object starts from its own fields.
    let two = "val a = new Tank(5, 2); val b = new Tank(5, 3); a.fill(9); return a.level * 100 + b.level * 10 + b.fills;";
    assert_eq!(tank(two), Some(533));
}

#[test]
fn a_failed_check_stops_construction() {
    assert_eq!(tank("val t = new Tank(0, 0); return t.level;"), None);
    assert_eq!(tank("val t = new Tank(2, 3); return t.level;"), None);
}

#[test]
fn an_unfinished_or_escaping_object_is_rejected() {
    let class = |fields: &str, body: &str| {
        format!(
            "fnc eat(rebind C c): int {{ return 1; }}
             define class C as {fields} pub constructor(int n) {{ {body} }}
             pub bump(mut self)(): void {{ self.b = self.b + 1; return; }} end
             pub fnc main(): int {{ val c = new C(1); return c.b; }}"
        )
    };
    let fields = "pub val int a; pub let int b;";
    assert_eq!(
        run(&class(fields, "self.a = n; self.b = n; self.bump();")),
        Some(2)
    );
    for (body, message) in [
        // `self` before every field has a value
        ("self.a = n; self.bump(); self.b = n;", "unbound name self"),
        (
            "if self.a == 1 do self.bump(); fi self.a = n; self.b = n;",
            "unbound name self",
        ),
        ("self.a = n;", "constructor field was never initialized"),
        ("if n > 0 do self.a = n; fi self.b = n;", "constructor-only"),
        ("self.a = n; self.b = n; self.a = 2;", "initialized twice"),
        (
            "self.a = n; self.b = n; self.bump(); self.b = 2;",
            "initialized twice",
        ),
        ("self.a = n; self.b = n; set self.a <- 2;", ""),
        (
            "self.a = n; if n > 0 do return; fi self.b = n;",
            "return only at its end",
        ),
        (
            "self.a = n; self.b = n; throw! new Error(\"x\");",
            "never completes",
        ),
        ("self.a = n; self.b = n; eat(take! self);", ""),
        ("self.a = n; self.b = n; val x = take! self;", ""),
    ] {
        let error = compile(&class(fields, body)).expect_err(body);
        assert!(
            error.contains("E_NOMINAL_SOURCE") && error.contains(message),
            "{body}\n{error}"
        );
    }
}

#[test]
fn assignment_in_a_method_keeps_the_rules_of_set() {
    for (field, method, message) in [
        (
            "pub val int x = 1;",
            "pub m(mut self)(): void { self.x = 2; return; }",
            "",
        ),
        (
            "pub let int x = 1;",
            "pub m(self)(): void { self.x = 2; return; }",
            "",
        ),
        (
            "pub let int x = 1;",
            "pub m(mut self)(): void { self.x = true; return; }",
            "",
        ),
        (
            "pub let int x = 1;",
            "pub m(mut self)(): void { self.y = 2; return; }",
            "",
        ),
    ] {
        for method in [
            method.to_owned(),
            method
                .replace("self.x =", "set self.x <-")
                .replace("self.y =", "set self.y <-"),
        ] {
            let source = format!(
                "define class C as {field} {method} end pub fnc main(): int {{ return 1; }}"
            );
            let error = compile(&source).expect_err(&source);
            assert!(
                error.contains("E_NOMINAL_SOURCE") && error.contains(message),
                "{source}\n{error}"
            );
        }
    }
    // An unwritten receiver allows the write.
    compile(
        "define class C as pub let int x = 1; pub m(): void { self.x = 2; return; } end
         pub fnc main(): int { return 1; }",
    )
    .unwrap();
}

#[test]
fn a_constructor_may_replace_the_default_of_a_let_field() {
    let class = |fields: &str, body: &str| {
        format!(
            "define class C as {fields} pub constructor(int n) {{ {body} }} end
             pub fnc main(): int {{ val c = new C(6); return c.a * 10 + c.b; }}"
        )
    };
    let fields = "pub let int a = 1; pub let int b = 2;";
    for (fields, body, result) in [
        (fields, "self.a = n;", 62),
        (fields, "if n > 5 do self.b = n; fi", 16),
        (fields, "if n > 6 do self.b = n; fi", 12),
        (fields, "self.a = n; self.a = self.a + 1;", 72),
        // Before `self` exists, because `b` has no value yet.
        (
            "pub let int a = 1; pub val int b;",
            "self.a = n; self.b = 3;",
            63,
        ),
        (
            "pub let int a = 1; pub val int b;",
            "self.b = 3; self.a = n;",
            63,
        ),
    ] {
        assert_eq!(run(&class(fields, body)), Some(result), "{fields} {body}");
    }
    for fields in [
        "pub val int a = 1; pub let int b = 2;",
        "pub final int a = 1; pub let int b = 2;",
    ] {
        let error = compile(&class(fields, "self.a = n;")).expect_err(fields);
        assert!(error.contains("initialized twice"), "{fields}\n{error}");
        let nested = compile(&class(fields, "if n > 1 do self.a = n; fi")).expect_err(fields);
        assert!(nested.contains("constructor-only"), "{fields}\n{nested}");
    }
}

#[test]
fn a_constructor_without_pub_belongs_to_its_module() {
    let ticket = |visibility: &str| {
        format!(
            "define pub module tickets as
              pub define class Ticket as
                pub val int id;
                {visibility}constructor(int id) {{ self.id = id; }}
                pub static fnc first(): Ticket {{ return new Ticket(1); }}
              end
              pub fnc issue(int id): Ticket {{ return new Ticket(id); }}
            end"
        )
    };
    let main = |body: &str| {
        format!("import module tickets from \"./tickets.atto\";\npub fnc main(): int {{ {body} }}")
    };
    let issue = main("val tickets.Ticket made = tickets.issue(41); return made.id + 1;");
    let direct = main("val tickets.Ticket made = new tickets.Ticket(41); return made.id + 1;");
    for visibility in ["", "pub "] {
        assert_eq!(
            run_package(&issue, &[("tickets.atto", &ticket(visibility))]),
            Some(42)
        );
    }
    assert_eq!(
        run_package(&direct, &[("tickets.atto", &ticket("pub "))]),
        Some(42)
    );
    for (program, visibility) in [(&direct, ""), (&direct, "private "), (&issue, "private ")] {
        let error = compile_package(program, &[("tickets.atto", &ticket(visibility))])
            .expect_err("private constructor");
        assert!(error.contains("private explicit constructor"), "{error}");
    }
}
