//! `<T: Sendable>` (atto-spec, `language/generic-callables-v1.md`): a generic
//! declaration takes only types whose values can go to a task and come back. The
//! proof is the one for the result of a task, so it covers every field.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};

const TYPES: &str = "
    define enum Color { Red, Green }
    define enum Shape { Dot, Sized { size: int, name: String } }
    define class Point as pub val int x; pub let Array<String> names; end
    define class Handler as
      let (fnc(int) => int) f;
      pub constructor(rebind (fnc(int) => int) f) { self.f = take! f; }
    end
    define class Nested as pub val Option<Handler> handler; end
    define class Box<T: Sendable> as
      pub let T item;
      pub constructor(rebind T item) { self.item = take! item; }
    end
    fnc same<T: Sendable>(T value): int { return 42; }
    susp fnc later<T: Sendable>(T value): T {
      val t = task<T> { return value; };
      return await t;
    }";

fn program(body: &str) -> String {
    format!("{TYPES} pub fnc main(): int {{ {body} }}")
}

#[test]
fn values_that_a_task_can_take_are_accepted() {
    for body in [
        "return same(1);",
        "return same(1.5);",
        "return same(true);",
        "return same(\"a\");",
        "return same(Color.Red);",
        "return same(Shape.Dot);",
        "return same(new Point(1, new Array<String>()));",
        "val Array<Point> all = new Array<Point>(); return same(all);",
        "val Option<Array<int>> none = None; return same(none);",
        "return new Box<int>(42).item;",
        "val b = new Box<Array<int>>(Array.of(40, 2)); return b.item[0] + b.item[1];",
    ] {
        let source = program(body);
        assert_eq!(run(&source), Some(42), "{source}");
    }
}

#[test]
fn a_value_that_has_to_stay_is_refused_wherever_it_is_held() {
    for (body, name) in [
        ("return same<fnc(int) => int>(|x| -> x);", "fnc(int) => int"),
        ("return same(new Handler(|x| -> x));", "Handler"),
        ("return same(new Nested(None));", "Nested"),
        (
            "val Array<Handler> all = new Array<Handler>(); return same(all);",
            "Array",
        ),
        (
            "val b = new Box<Handler>(new Handler(|x| -> x)); return 1;",
            "Handler",
        ),
    ] {
        let source = program(body);
        let error = compile(&source).expect_err(&source);
        let expected = ["E_GENERIC_BOUND", "needs a Sendable type", name];
        for part in expected {
            assert!(error.contains(part), "{source}: {error}");
        }
    }
}

#[test]
fn a_task_in_the_body_compiles_for_every_argument() {
    let source = format!(
        "{TYPES} pub susp fnc main(): int {{
           val text = await later(\"ab\");
           val n = await later(40);
           return n + text.length;
         }}"
    );
    compile(&source).unwrap();
}

#[test]
fn a_program_cannot_declare_it_or_ask_for_two_limits() {
    for (source, message) in [
        (
            "fnc f<T: Sendable + Eq>(T v): int { return 1; } pub fnc main(): int { return f(1); }",
            "at most one limit",
        ),
        (
            "fnc f<T: Any>(T v): int { return 1; } pub fnc main(): int { return f(1); }",
            "the only limits",
        ),
    ] {
        let error = compile(source).expect_err(source);
        assert!(error.contains(message), "{source}: {error}");
    }
}

/// A suspended frame may go on in another thread.
#[test]
fn a_suspending_signature_needs_the_limit() {
    for (source, what, name) in [
        ("susp fnc give<T>(T v): int { return 1; }", "function", "T"),
        (
            "susp fnc give<T: Sendable, U>(T v, Array<U> all): int { return 1; }",
            "function",
            "U",
        ),
        (
            "susp fnc make<T>(): Option<T> { return None; }",
            "function",
            "T",
        ),
        (
            "fnc keep<T>(rebind T v): int { val f = susp |int n| : Option<T> -> { return None; }; return 1; }",
            "lambda",
            "T",
        ),
        (
            "fnc keep<T>(rebind T v): int { val f = susp |T n| : int -> { return 1; }; return 1; }",
            "lambda",
            "T",
        ),
    ] {
        let source = format!("{source} pub fnc main(): int {{ return 1; }}");
        let error = compile(&source).expect_err(&source);
        let expected =
            format!("E_GENERIC_BOUND: a suspending {what} takes or returns a value of type {name}");
        assert!(error.contains(&expected), "{source}: {error}");
    }
    compile("susp fnc count<T>(int n): int { return n; } pub susp fnc main(): int { return await count<int>(1); }").unwrap();
}

/// Classes and methods cannot state the limit, so the call proves it.
#[test]
fn a_call_of_a_suspending_method_proves_the_type_arguments() {
    let source = |main: &str| {
        format!(
            "{TYPES}
            define class Shelf<T> as
              pub let T item;
              pub constructor(rebind T item) {{ self.item = take! item; }}
              pub fnc count(): int {{ return 1; }}
              pub susp fnc wait(): int {{ return 1; }}
              pub susp fnc with<U>(U other): int {{ return 1; }}
            end
            fnc handler(): Handler {{ return new Handler(|x| -> x); }}
            pub susp fnc main(): int {{ {main} }}"
        )
    };
    for main in [
        "return await new Shelf<int>(1).wait();",
        "val s = new Shelf<Array<Point>>(new Array<Point>()); return await s.with(\"a\");",
        "val s = new Shelf<Handler>(handler()); return s.count();",
    ] {
        let source = source(main);
        compile(&source).unwrap_or_else(|error| panic!("{source}: {error}"));
    }
    for main in [
        "val s = new Shelf<Handler>(handler()); return await s.wait();",
        "val s = new Shelf<int>(1); return await s.with(handler());",
    ] {
        let source = source(main);
        let error = compile(&source).expect_err(&source);
        let expected = ["E_GENERIC_BOUND", "needs a Sendable type", "Handler"];
        for part in expected {
            assert!(error.contains(part), "{source}: {error}");
        }
    }
}
