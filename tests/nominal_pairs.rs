//! `Pair<V>` and `key := value` (atto-spec pair-literals-and-bindings-v3).
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};

fn main_of(body: &str) -> String {
    format!("pub fnc main(): int {{ {body} }}")
}
fn refused(source: &str, code: &str) {
    let message = compile(source).expect_err(source);
    assert!(message.contains(code), "{source}\n{message}");
}

#[test]
fn the_spellings_of_one_pair_are_equal() {
    for declaration in [
        "const x := 5;",
        "const x = x := 5;",
        "const x = \"x\" := 5;",
        "const x = Pair.of(\"x\", 5);",
        "const x = Pair.of<int>(\"x\", 5);",
        "const Pair<int> x = x := 5;",
        "const Pair<string, int> x = x := 5;",
        "const x: Pair<int> = x := 5;",
        "val x := 5;",
        "let x := 5;",
        "const x = (x := 5);",
    ] {
        let body = format!("{declaration} return x.key == \"x\" ? x.value : 99;");
        assert_eq!(run(&main_of(&body)), Some(5), "{declaration}");
    }
}

#[test]
fn the_left_name_is_the_key_and_is_not_read() {
    for (body, expected) in [
        ("const x = y := 5; return x.key == \"y\" ? x.value : 99;", 5),
        (
            "val y = 7; val x = y := 5; return x.key == \"y\" ? x.value + y : 99;",
            12,
        ),
        ("val n = 21; val x := n + n; return x.value;", 42),
        ("val x := 1 < 2 ? 3 : 4; return x.value;", 3),
        (
            "let x := 5; set x <- y := 6; return x.key == \"y\" ? x.value : 99;",
            6,
        ),
    ] {
        assert_eq!(run(&main_of(body)), Some(expected), "{body}");
    }
}

#[test]
fn a_pair_is_passed_returned_and_evaluated_once() {
    let source = "
        define class Counter as pub let int n = 0; end
        fnc next(mut Counter c): int { c.n = c.n + 1; return c.n; }
        fnc total(Pair<int> p, int more): int { return p.value + more; }
        fnc named(rebind String key, int n): Pair<int> { return Pair.of(take! key, n); }
        pub fnc main(): int {
          let mut c = new Counter();
          const x := next(borrow! mut c);
          val r = named(\"k\", 30);
          if r.key != \"k\" do return 99; fi
          return total(a := 4, 3) * 1000 + total(x, x.value) * 100 + r.value + c.n;
        }";
    assert_eq!(run(source), Some(7_000 + 200 + 30 + 1));
}

#[test]
fn a_pair_owns_its_value() {
    let source = "
        define class Box as pub let int n; end
        fnc unpack(rebind Pair<Box> p): int { return p.value.n; }
        pub fnc main(): int {
          const text := \"ab\";
          const yes := true;
          let Array<int> items = [1, 2, 3];
          val list := take! items;
          let sum = 0;
          for (let int i = 0; i < 20; set i <- i + 1) {
            val box := new Box(i);
            set sum <- sum + unpack(take! box);
          }
          val nested = outer := (inner := 6);
          if text.value != \"ab\" || !yes.value || nested.value.key != \"inner\" do return 99; fi
          return sum * 100 + list.value.size * 10 + nested.value.value;
        }";
    assert_eq!(run(source), Some(190 * 100 + 36));
}

#[test]
fn the_name_pair_can_belong_to_the_program() {
    let source = "
        define struct Pair as val int key; val int value; end
        pub fnc main(): int {
          val p = Pair{key: 1, value: 2};
          const x := 5;
          return x.key == \"x\" ? x.value * 100 + p.key * 10 + p.value : 99;
        }";
    assert_eq!(run(source), Some(512));
    let generic = "
        define class Pair<A, B> as pub val A first; pub val B second; end
        pub fnc main(): int { val p = new Pair<int, bool>(4, true); return p.second ? p.first : 99; }";
    assert_eq!(run(generic), Some(4));
}

#[test]
fn a_pair_is_not_its_value() {
    for (body, code) in [
        ("const x := 5; return x;", "expected Int"),
        ("const x := 5; const int n = x; return n;", "expected Int"),
        ("const x := 5; return x + 1;", "E_NOMINAL_SOURCE"),
        ("const Pair<bool> x = x := 5; return 0;", "E_NOMINAL_SOURCE"),
        ("let x := 5; set x <- 6; return 0;", "E_NOMINAL_SOURCE"),
    ] {
        refused(&main_of(body), code);
    }
    let call = format!(
        "fnc f(int n): int {{ return n; }} {}",
        main_of("return f(x := 5);")
    );
    refused(&call, "E_NOMINAL_SOURCE");
}

#[test]
fn wrong_pairs_are_refused() {
    for (body, code) in [
        ("const x = a := b := 5; return 0;", "E_PAIR_CHAIN"),
        ("const x := y := 5; return 0;", "E_PAIR_CHAIN"),
        ("const x := x; return 0;", "x"),
        ("const x := 5; const x := 6; return 0;", "duplicate"),
        // A second `let` may replace a number, but not an object, and a pair is one.
        ("let x := 5; let x := 6; return 0;", "duplicate"),
        ("let x := 5; x.value = 6; return 0;", "fixed"),
        ("let x := 5; x.key = \"y\"; return 0;", "fixed"),
        ("val x = Pair.of(\"a\"); return 0;", "E_ARITY"),
        ("val x = Pair.of(\"a\", 1, 2); return 0;", "E_ARITY"),
        ("val x = Pair.of(1, 2); return 0;", "E_NOMINAL_SOURCE"),
        ("val x = 1 := 2; return 0;", "E_NOMINAL_SOURCE"),
        ("val x = 1 + a := 2; return 0;", "E_NOMINAL_SOURCE"),
        ("const Pair<int, int> x = a := 5; return 0;", "E_TYPE"),
        ("const x : = 5; return 0;", "E_NOMINAL_SOURCE"),
        (
            "val Pair = 42; val p = Pair.of(\"a\", 5); return 0;",
            "E_NOMINAL_SOURCE",
        ),
    ] {
        refused(&main_of(body), code);
    }
}

#[test]
fn files_share_one_pair_type() {
    let other = "
        pub define class Row as pub let int n; end
        pub fnc made(int n): Pair<int> { return made := n; }
        pub fnc value_of(Pair<int> p): int { return p.value; }
        pub fnc row(int n): Pair<Row> { return row := new Row(n); }
    ";
    let other = other.replace("pub define class", "define pub class");
    let source = "
        import namespace rows from \"./rows.atto\";
        pub fnc main(): int {
          const y := 5;
          const made = rows.made(30);
          const row = rows.row(200);
          const Pair<int> again = rows.made(1000);
          return rows.value_of(y) + made.value + row.value.n + again.value;
        }";
    let files = [("rows.atto", other.as_str())];
    assert_eq!(nominal_guest::run_package(source, &files), Some(1235));

    // The other file's own Pair stays its own.
    let other = "
        define pub class Pair as pub val int n; end
        pub fnc own(): Pair { return new Pair(7); }";
    let source = "
        import namespace rows from \"./rows.atto\";
        pub fnc main(): int { const y := 5; return y.value * 10 + rows.own().n; }";
    assert_eq!(
        nominal_guest::run_package(source, &[("rows.atto", other)]),
        Some(57)
    );
}

#[test]
fn generic_code_uses_pairs() {
    let source = "
        fnc keyed<T>(rebind T value): Pair<T> { return item := take! value; }
        fnc value_of<T>(rebind Pair<T> p): Option<T> { return Some(take! p.value); }
        fnc longest(Array<Pair<int>> items): int {
          let best = 0;
          for (let int i = 0; i < items.size; set i <- i + 1) {
            if items[i].value > best do set best <- items[i].value; fi
          }
          return best;
        }
        pub fnc main(): int {
          let Array<Pair<int>> items = [a := 3, b := 9, c := 4];
          val one = keyed(5);
          val word = keyed(\"abc\");
          if word.value != \"abc\" || one.key != \"item\" do return 99; fi
          return longest(items) * 10 + one.value;
        }";
    assert_eq!(run(source), Some(95));
}

/// The host stops the program at 64 live arrays, and after 256 texts.
#[test]
fn each_pair_frees_its_value() {
    let source = "
        fnc filled(int n): Pair<Array<int>> {
          let Array<int> items = [n, n + 1];
          return items := take! items;
        }
        pub fnc main(): int {
          let sum = 0;
          for (let int i = 0; i < 100; set i <- i + 1) {
            val p = filled(i);
            let Array<int> more = [i];
            val q := take! more;
            set sum <- sum + p.value.size + q.value.size;
          }
          return sum;
        }";
    assert_eq!(run(source), Some(300));
}

/// Some features need a program of one file, and the built-in pairs are not one.
#[test]
fn a_program_with_pairs_is_still_one_file() {
    let source = "
        define type Count as Pair<string, int>;
        define class Inner as pub let int n = 4; end
        define class Outer as pub val mut Inner inner = new Inner(); end
        pub fnc main(): int {
          const outer = new Outer();
          const Count y = y := outer.inner.n;
          return y.value;
        }";
    assert_eq!(run(source), Some(4));
}
