//! Type aliases, tuple values and taking a tuple apart in nominal programs.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};

const MAIN: &str = "pub fnc main(): int { return 1; }";

#[test]
fn an_alias_is_a_second_name_for_a_type() {
    let source = "
        type Row = Array<Number>;
        type Number = int;
        define type Place as Point;
        define class Point as pub val Number x; end
        define class Box<T> as pub val T value; end
        fnc first(Row row): Number { return row[0]; }
        fnc hold<T>(T value): Box<T> { return new Box<T>(value); }
        pub fnc main(): int {
          val Row row = [40, 2];
          val Box<int> held = hold<Number>(1);
          val Point p = new Place(held.value);
          val (Number, Number) pair = (row[1], 0);
          return first(row) + p.x + pair[0];
        }";
    assert_eq!(run(source), Some(43));
}

#[test]
fn an_alias_can_name_a_function_type() {
    let source = "
        type Change = fnc(Number, Number) => Number;
        type Pair = (Number, Number);
        type Number = int;
        fnc add(int a, int b): int { return a + b; }
        fnc keep(rebind Change f): fnc(int, int) -> int { return f; }
        fnc first(fnc(int, int) => Pair f): int { val (a, b) = f(1, 42); return a - b; }
        pub fnc main(): int {
          val Change a = keep(add);
          val |int, int|. => int b = a;
          val Change c = |Number x, Number y| : Number -> x * y;
          return b(4, 2) + c(4, 2) + first(|int a, int b| : Pair -> (b, a))
            + first(|int a, int b| : (int, int) -> (a, b));
        }";
    assert_eq!(run(source), Some(6 + 8 + 41 - 41));
    // A field takes the alias as it takes the written type.
    let field = "
        type Change = fnc(int) => int;
        define class Step as pub val Change run; end
        pub fnc main(): int {
          val step = new Step(|int x| -> x + 1);
          return step.run(41);
        }";
    assert_eq!(run(field), Some(42));
    // An alias hides nothing: a lent function still cannot leave the call.
    let refusal = compile(
        "type Change = fnc(int) => int;
        fnc keep(Change f): Change { return f; }
        pub fnc main(): int { return 1; }",
    )
    .expect_err("returning a lent function");
    assert!(refusal.contains("E_BORROW"), "{refusal}");
}

#[test]
fn a_wrong_alias_is_refused() {
    for (alias, text) in [
        ("type A = B; type B = A;", "refers to itself"),
        ("type A = Array<A>;", "refers to itself"),
        ("type A = int; type A = bool;", "E_DUPLICATE"),
        ("type int = bool;", "E_DUPLICATE"),
        ("type Option = bool;", "E_DUPLICATE"),
        (
            "define class A as pub val int x; end type A = int;",
            "E_DUPLICATE",
        ),
        ("type P<T> = T;", "E_GENERIC"),
        (
            "type A = int; fnc f(A<int> a): int { return 1; }",
            "E_GENERIC",
        ),
        ("type A = int where self > 0;", "expected ;"),
        (
            "type A = int; fnc f(A a): int { return a; } fnc g(): int { return f(true); }",
            "type",
        ),
    ] {
        let refusal = compile(&format!("{alias} {MAIN}")).expect_err(alias);
        assert!(refusal.contains(text), "{alias}\n{refusal}");
    }
}

#[test]
fn a_tuple_literal_is_a_value_and_can_be_taken_apart() {
    let source = "
        fnc order(int a, int b): (int, int) { if a < b do return (a, b); fi return (b, a); }
        fnc names(): (String, String, String) { return (\"a\", \"bb\", \"ccc\"); }
        pub fnc main(): int {
          let (low, high) = order(9, 4);
          set low <- low * 10;
          val (x, y, z) = names();
          const (p, q) = (true, false);
          if !p || q do return 0; fi
          val pair = (1, 2);
          return low + high + x.length + y.length * z.length + pair[1];
        }";
    assert_eq!(run(source), Some(40 + 9 + 1 + 6 + 2));
    for body in [
        "val (a, b) = (1, 2, 3); return a;",
        "val (a, a) = (1, 2); return a;",
        "val (a, b) = 3; return a;",
        "val (a, b) = (1, 2); a = 3; return a;",
        "val (a, b) = (1, true); return a;",
    ] {
        let source = format!("pub fnc main(): int {{ {body} }}");
        assert!(compile(&source).is_err(), "{body}");
    }
}

#[test]
fn an_alias_can_name_an_error_class_and_its_parts() {
    let source = "type Base = Error;
        type Id = int;
        define class Missing extends Base as pub val Id id; end
        type Gone = Missing;
        pub fnc main(): int {
          try { throw! new Gone(\"no\", 42); } catch (Gone e) { return e.id; }
        }";
    assert_eq!(run(source), Some(42));
    let source = "define class Missing extends Error as end
        type Missing = int;
        pub fnc main(): int { return 1; }";
    assert!(compile(source).unwrap_err().contains("E_DUPLICATE"));
}
