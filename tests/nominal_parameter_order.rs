//! `int a` and `a: int` declare the same parameter in every kind of callable,
//! and a `fnc` may call a `routine`.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, output, run};

/// Both programs compile to the same object, which returns `value`.
fn same(type_first: &str, name_first: &str, value: i64) {
    let object = |source: &str| compile(source).unwrap_or_else(|e| panic!("{source}\n{e}"));
    assert!(
        object(type_first) == object(name_first),
        "different objects:\n{type_first}\n{name_first}"
    );
    assert_eq!(run(name_first), Some(value), "{name_first}");
}

/// `$1` is replaced by each parameter list in turn.
fn lists(source: &str, type_first: &str, name_first: &str, value: i64) {
    same(
        &source.replace("$1", type_first),
        &source.replace("$1", name_first),
        value,
    );
}

#[test]
fn free_callables_take_both_orders() {
    for kind in ["fnc", "routine"] {
        let source = format!(
            "{kind} hi($1) -> void {{}}
             {kind} pick($1): int {{ return b ? a : 0 - a; }}
             pub fnc main(): int {{ hi(1, true); return pick(42, true); }}"
        );
        for name_first in ["a: int, b: bool", "int a, b: bool", "a: int, bool b"] {
            lists(&source, "int a, bool b", name_first, 42);
        }
    }
}

#[test]
fn methods_take_both_orders() {
    let main = "pub fnc main(): int { val x = new X(); return x.pick(50, 8); }";
    for receiver in ["X self", "self: X", "X"] {
        let source = format!(
            "define class X as end
             pub mtd ({receiver}) pick($1) -> int {{ return a - b; }}
             {main}"
        );
        for name_first in ["a: int, b: int", "int a, b: int", "a: int, int b"] {
            lists(&source, "int a, int b", name_first, 42);
        }
    }
    for source in [
        "define class X as pub pick($1): int { return a - b; } end",
        "define class X as end impl X as pub mtd pick($1): int { return a - b; } end",
        "define class X as end impl X as pub mtd pick(self, $1): int { return a - b; } end",
    ] {
        lists(
            &format!("{source} {main}"),
            "int a, int b",
            "a: int, b: int",
            42,
        );
    }
    lists(
        "define class X as pub static fnc pick($1): int { return a - b; } end
         pub fnc main(): int { return X.pick(50, 8); }",
        "int a, int b",
        "a: int, b: int",
        42,
    );
}

#[test]
fn constructors_interfaces_and_generics_take_both_orders() {
    lists(
        "define class P as
           pub val int a; pub val int b;
           constructor($1) { self.a = a; self.b = b; }
         end
         pub fnc main(): int { val p = new P(50, 8); return p.a - p.b; }",
        "int a, int b",
        "a: int, b: int",
        42,
    );
    // The interface and the class need not agree on the order.
    let interface = |declared: &str, written: &str| {
        format!(
            "define interface Pick as pick({declared}): int; end
             define class X implements Pick as
               pub pick({written}): int {{ return a - b; }}
             end
             fnc use_it(p: Pick): int {{ return p.pick(50, 8); }}
             pub fnc main(): int {{ return use_it(new X()); }}"
        )
    };
    let plain = interface("int a, int b", "int a, int b");
    same(&plain, &interface("a: int, b: int", "int a, int b"), 42);
    same(&plain, &interface("int a, int b", "a: int, b: int"), 42);
    lists(
        "fnc second<A, B>($1): B { return b; }
         pub fnc main(): int { return second<bool, int>(true, 42); }",
        "A a, B b",
        "a: A, b: B",
        42,
    );
}

#[test]
fn modifiers_stay_in_front_of_either_order() {
    lists(
        "define class Cell as pub let int n = 1; end
         fnc use_it($1): int { c.n = 42; return c.n; }
         pub fnc main(): int { val c = new Cell(); return use_it(borrow! c); }",
        "mut Cell c",
        "mut c: Cell",
        42,
    );
    lists(
        "fnc up($1): int { set n <- n + 1; return n; } pub fnc main(): int { return up(41); }",
        "rebind int n",
        "rebind n: int",
        42,
    );
    // A modifier's name can be a parameter's name.
    lists(
        "fnc id($1): int { return rebind; } pub fnc main(): int { return id(42); }",
        "int rebind",
        "rebind: int",
        42,
    );
}

#[test]
fn a_named_argument_finds_a_parameter_of_either_order() {
    for call in ["pick(b: 8, a: 50)", "pick(b = 8, a = 50)", "pick(50, b: 8)"] {
        lists(
            &format!(
                "fnc pick($1): int {{ return a - b; }} pub fnc main(): int {{ return {call}; }}"
            ),
            "int a, int b",
            "a: int, b: int",
            42,
        );
    }
}

#[test]
fn the_order_does_not_make_an_overload() {
    let main = "pub fnc main(): int { return 0; }";
    let pair = |before: &str| {
        format!(
            "{before} hi(int a, bool b) -> void {{}}
             {before} hi(a: int, b: bool) -> void {{}}"
        )
    };
    for source in [
        format!("{} {main}", pair("fnc")),
        format!("{} {main}", pair("routine")),
        format!("define class X as end {} {main}", pair("pub mtd (X self)")),
        format!("define class X as end {} {main}", pair("pub mtd (self: X)")),
        format!("define class X as {} end {main}", pair("pub")),
        format!("fnc hi(a: int, int a): void {{}} {main}"),
    ] {
        let error = compile(&source).expect_err(&source).to_lowercase();
        assert!(error.contains("duplicate"), "{source}\n{error}");
    }
}

#[test]
fn a_broken_parameter_is_still_refused() {
    for list in [
        "a:",
        "a: , int b",
        ": int",
        "a int: b",
        "a: int b",
        "a: b: int",
        "int a: int",
        "a: nothing",
        "a: void",
        "a: int,",
        "mut a: int mut",
        "a: mut int",
        "a: take! int",
        "rebind take! a: int",
        "a",
        "1: int",
        "fnc: int",
    ] {
        let source = format!("fnc hi({list}): void {{}} pub fnc main(): int {{ return 0; }}");
        assert!(compile(&source).is_err(), "{source}");
    }
}

#[test]
fn any_callable_may_call_a_routine() {
    let print = "routine log(line: String): void { stdio.println(line); }";
    assert_eq!(
        output(&format!(
            "{print} pub fnc main(): int {{ log(\"a\"); log(\"b\"); return 42; }}"
        )),
        "a\nb\n42\n"
    );
    assert_eq!(
        output(&format!(
            "{print}
             routine both(a: int, int b): int {{ log(\"both\"); return a - b; }}
             fnc middle(int n): int {{ return both(n, 8); }}
             define class X as pub pick(n: int): int {{ log(\"pick\"); return middle(n); }} end
             pub fnc main(): int {{ val x = new X(); return x.pick(50); }}"
        )),
        "pick\nboth\n42\n"
    );
    // A failure in the routine is still a checked failure of the program.
    assert_eq!(
        run(
            "routine far(n: int): int { return n * 9223372036854775807; }
             pub fnc main(): int { return far(2); }"
        ),
        None
    );
}

#[test]
fn a_routine_still_cannot_recurse_or_be_a_value() {
    for source in [
        "routine r(n: int): int { return n < 1 ? 0 : r(n - 1); } pub fnc main(): int { return r(3); }",
        "routine r(n: int): int { return f(n); } fnc f(n: int): int { return n < 1 ? 0 : r(n - 1); }
         pub fnc main(): int { return f(3); }",
    ] {
        let error = compile(source).expect_err(source);
        assert!(error.contains("E_NOMINAL_RECURSIVE_ROUTINE"), "{error}");
    }
    let error = compile(
        "routine r(n: int): int { return n; } fnc apply(f: Fnc<int, int>): int { return f(1); }
         pub fnc main(): int { return apply(r); }",
    )
    .unwrap_err();
    assert!(error.contains("E_FUNCTION_TYPE"), "{error}");
}
