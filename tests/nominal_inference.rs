//! Calls that leave out their type arguments, `T: Eq`, and module functions
//! named `true` and `false` (atto-spec generic-callables-v1 and
//! standard-assert-module-v1).
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, compile_package, run, run_package};

const COMMON: &str = "
define class Box<T> as
  pub val T value;
  pub constructor(T value) { self.value = value; }
end
define class Point as pub val int x; end
define enum Color as Red, Green end
define interface Source<T> as next(): T; end
define class Ones implements Source<int> as
  pub val int step;
  pub next(): int { return self.step; }
end
fnc same<T: Eq>(T a, T b): bool { return a eq b; }
fnc pick<A, B>(A a, B b): B { return b; }
fnc apply<T>(T value, (fnc(T) => T) change): T { return change(value); }
fnc turn<T, U>(T value, (fnc(T) => U) change): U { return change(value); }
fnc open<T>(Box<T> box): int { return 1; }
fnc size<T>(Array<T> items): int { return items.size; }
fnc keep<T>(rebind Array<T> items): int { return items.size; }
fnc wrap<T>(T value): Box<T> { return new Box<T>(value); }
fnc first<T>(Source<T> source): T { return source.next(); }
fnc twice<T>(T value): T { return pick(value, value); }
fnc one(): int { return 1; }
fnc add_one(int n): int { return n + 1; }
";
fn main_of(body: &str) -> String {
    format!("{COMMON}\npub fnc main(): int {{ {body} }}")
}

#[test]
fn type_arguments_follow_from_the_arguments() {
    let cases = [
        ("return pick(\"a\", one());", 1),
        ("return pick(1 < 2, 3 > 2) ? 7 : 0;", 7),
        // An open call inside another, and a written one inside an open one.
        ("return pick(pick(1, \"a\"), pick(true, 5));", 5),
        ("return pick(pick<int, String>(1, \"a\"), 2);", 2),
        ("return pick(b: 2, a: \"x\");", 2),
        ("val n = pick(0, 4); return n + 1;", 5),
        // Through the parts of a type.
        ("let Box<int> box = new Box<int>(3); return open(box);", 1),
        ("return size(Array.of(1, 2, 3));", 3),
        ("return wrap(6).value + wrap(wrap(1).value).value;", 7),
        // Through an interface that the class implements.
        ("val Ones ones = new Ones(8); return first(ones);", 8),
        // A copy made by inference may itself leave out type arguments.
        ("return twice(twice(9));", 9),
        // Lambdas take their parameter types from the other arguments.
        ("return apply(20, |n| -> n + 1);", 21),
        ("return apply(20, add_one);", 21),
        ("return turn(20, |n| -> n > 3) ? 2 : 0;", 2),
        (
            "return turn(value: 4, change: |int n| : int -> { return n * 2; });",
            8,
        ),
        // An owner moves once, as it would in a call with type arguments.
        (
            "let Array<int> a = Array.of(1, 2); return keep(take! a);",
            2,
        ),
    ];
    // One program, which answers with the number of the first wrong case.
    let mut functions = String::new();
    let mut checks = String::new();
    for (at, (body, expected)) in cases.iter().enumerate() {
        functions += &format!("fnc case_{at}(): int {{ {body} }}\n");
        checks += &format!("if case_{at}() != {expected} do return {}; fi\n", at + 1);
    }
    let source = format!("{COMMON}{functions}pub fnc main(): int {{ {checks} return 0; }}");
    assert_eq!(run(&source), Some(0), "{source}");
}

#[test]
fn a_call_without_type_arguments_compiles_to_the_same_code() {
    let code = |call: &str| {
        let body = format!(
            "val n = {call}; return same{call_eq}(n, 5) ? n : 0;",
            call_eq = if call.contains('<') { "<int>" } else { "" }
        );
        compile(&main_of(&body)).expect(call)
    };
    assert_eq!(code("pick(true, 5)"), code("pick<bool, int>(true, 5)"));
}

#[test]
fn a_local_function_value_hides_a_generic_function() {
    let body = "val (fnc(int, int) => int) pick = |a, b| -> a - b; return pick(9, 2);";
    assert_eq!(run(&main_of(body)), Some(7));
}

#[test]
fn equality_is_checked_for_each_use() {
    let body = "return same(1, 1) && same(\"a\", \"a\") && !same(true, 1 > 2) && same<int>(2, 2)
        && same(Color.Red, Color.Red) && !same(Color.Red, Color.Green) ? 1 : 0;";
    assert_eq!(run(&main_of(body)), Some(1));
}

#[test]
fn what_does_not_fit_is_rejected() {
    for (body, message) in [
        (
            "return same(new Point(1), new Point(1)) ? 1 : 0;",
            "E_EQUALITY: same needs a type with equality, and Point",
        ),
        (
            "return same<Array<int>>(Array.of(1), Array.of(1)) ? 1 : 0;",
            "E_EQUALITY: same needs a type with equality, and Array",
        ),
        ("return same(1, \"a\") ? 1 : 0;", "type mismatch"),
        (
            "return size(None);",
            "write the type arguments of size; T does not follow",
        ),
        ("return size(words);", "unbound name words"),
        ("return size(4);", "write the type arguments of size"),
        ("return pick(a: 1, c: 2);", "unknown named argument c"),
        ("return turn(2, |n| -> missing(n));", "unknown function"),
        (
            "let Array<int> a = Array.of(1); val int n = keep(take! a); return a.size + n;",
            "E_MOVED",
        ),
        ("return apply(new Point(1), |p| -> p).x;", ""),
    ] {
        let error = compile(&main_of(body)).expect_err(body);
        assert!(error.contains(message), "{body}\n{error}");
        assert!(!error.contains("panicked"), "{body}\n{error}");
    }
    let main = "pub fnc main(): int { return 0; }";
    for (source, message) in [
        // `T` is in no parameter.
        (
            "fnc make<T>(): int { return 1; } pub fnc main(): int { return make(); }".to_owned(),
            "write the type arguments of make",
        ),
        (
            format!(
                "define class Set<T: Eq> as pub val T x; end define class P as pub val int y; end
            fnc f(Set<P> s): int {{ return 1; }} {main}"
            ),
            "E_EQUALITY: Set",
        ),
        // A receiver cannot add a limit that its class does not have.
        (
            format!(
                "define class Set<T> as pub val T x; end mtd (Set<T: Eq>) get(): int {{ return 1; }} {main}"
            ),
            "must repeat the type parameters",
        ),
        // Each answer asks for a larger type.
        (
            "define class P<T> as pub val int x; end
          fnc grow<T>(P<T> p): int { return grow(new P<P<T>>(1)); }
          pub fnc main(): int { return grow(new P<int>(1)); }"
                .to_owned(),
            "E_GENERIC_LIMIT",
        ),
        (
            format!("fnc true(bool b): int {{ return 1; }} {main}"),
            "expected identifier, found true",
        ),
    ] {
        let error = compile(&source).expect_err(&source);
        assert!(error.contains(message), "{source}\n{error}");
    }
}

#[test]
fn a_limited_class_works_with_an_unlimited_receiver() {
    let source = "define class Set<T: Eq> as pub val T x; end
        pub mtd (Set<T>) has(T other): bool { return self.x eq other; }
        pub fnc main(): int {
          val Set<String> set = new Set<String>(\"a\");
          return set.has(\"a\") && !set.has(\"b\") ? 1 : 0;
        }";
    assert_eq!(run(source), Some(1));
}

#[test]
fn a_module_can_have_functions_named_true_and_false() {
    let module = "define module check as
          pub fnc true(bool b): int { return b ? 1 : 0; }
          pub fnc false(bool b): int { return b ? 0 : 2; }
          pub fnc equal<T: Eq>(T a, T b): int { return a eq b ? 4 : 0; }
        end";
    let main = "pub fnc main(): int {
          return check.true(true) + check.false(false) + check.equal(\"x\", \"x\") + check.equal(1, 2);
        }";
    assert_eq!(run(&format!("{module}\n{main}")), Some(7));
    let files = [("check.atto", module)];
    let linked = format!("import module check from \"./check.atto\";\n{main}");
    assert_eq!(run_package(&linked, &files), Some(7));
    // The same calls through an import are checked in the same way.
    let wrong = linked.replace("check.equal(1, 2)", "check.equal(1, true)");
    assert!(compile_package(&wrong, &files).is_err());
}

#[test]
fn a_double_is_found_and_has_one_spelling() {
    let source = "define class Box<T> as pub val T item; end
        fnc same<T>(T value): T { return value; }
        fnc boxed<T>(T value): Box<T> { return new Box<T>(value); }
        fnc item_of(Box<double> box): double { return box.item; }
        pub fnc main(): int {
          val Box<f64> box = boxed(same(1.5));
          if item_of(box) eq 1.5 do return 1; fi
          return 0;
        }";
    assert_eq!(run(source), Some(1));
}
