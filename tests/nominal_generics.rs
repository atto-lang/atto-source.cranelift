//! Generic classes and functions (atto-spec generic-callables-v1), and taking a
//! field out of a mutable loan by exchanging it.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, compile_package, run, run_package};

const HOLDER: &str = "
define pub class Holder<T> as
  let mut Option<T> slot = None;
  pub let int swaps = 0;
end
pub mtd (Holder<T> self) is_full(): bool { return self.slot.is_some(); }
pub mtd (mut self: Holder<T>) replace(rebind T next): Option<T> {
  self.swaps = self.swaps + 1;
  let Option<T> old = take! self.slot;
  self.slot = Some(take! next);
  return take! old;
}
pub mtd (mut self: Holder<T>) replace_copy(T next): Option<T> {
  let Option<T> old = take! self.slot;
  self.slot = Some(copy! next);
  return take! old;
}
pub mtd (mut self: Holder<T>) empty(): Option<T> {
  let Option<T> old = take! self.slot;
  self.slot = None;
  return take! old;
}
pub fnc holding<T>(rebind T value): Holder<T> {
  let mut Holder<T> result = new Holder<T>();
  result.replace(take! value);
  return take! result;
}
";

fn with_holder(rest: &str) -> String {
    format!("{HOLDER}\n{rest}")
}

#[test]
fn a_generic_class_holds_scalars_and_owned_objects() {
    let source = with_holder(
        "define class Point as pub val int x; pub val int y; end
        fnc x_of(Option<Point> value): int {
          if value.is_none() do return -1; fi
          return value.unwrap().x;
        }
        pub fnc main(): int {
          let mut Holder<int> number = holding<int>(5);
          if number.replace(6).unwrap_or(0) != 5 || number.replace_copy(7).unwrap_or(0) != 6 do return 1; fi
          if number.empty().unwrap_or(0) != 7 || number.is_full() || number.empty().is_some() do return 2; fi
          let Point first = new Point(10, 1);
          let mut Holder<Point> point = holding<Point>(take! first);
          let Point second = new Point(20, 2);
          if x_of(point.replace(take! second)) != 10 do return 3; fi
          if x_of(point.empty()) != 20 || x_of(point.empty()) != -1 do return 4; fi
          return number.swaps * 10 + point.swaps;
        }",
    );
    assert_eq!(run(&source), Some(22));
}

#[test]
fn a_method_is_checked_for_the_types_it_is_called_with() {
    // `replace_copy` cannot copy a Point. Only calling it is an error.
    let source = with_holder(
        "define class Point as pub val int x; end
        pub fnc main(): int {
          let mut Holder<Point> point = new Holder<Point>();
          let Point p = new Point(1);
          point.replace_copy(p);
          return 0;
        }",
    );
    let error = compile(&source).expect_err("copying an object");
    assert!(error.contains("object copy"), "{error}");
}

#[test]
fn an_array_moves_out_of_a_field_and_stays_alive() {
    let source = "
        define class Bag<T> as let mut Array<T> items = new Array<T>(); end
        pub mtd (mut self: Bag<T>) add(rebind T item): void { self.items.add(take! item); return; }
        pub mtd (mut self: Bag<T>) drain(): Array<T> {
          let Array<T> all = take! self.items;
          self.items = new Array<T>();
          return take! all;
        }
        pub fnc main(): int {
          let mut Bag<int> bag = new Bag<int>();
          let int total = 0;
          for (let int round = 0; round < 20; set round <- round + 1) do
            bag.add(round); bag.add(round + 1);
            let Array<int> got = bag.drain();
            // New arrays must not reuse the storage of the one handed out.
            bag.add(1000000);
            bag.drain();
            if got.size != 2 || got.get(1) != round + 1 do return -1; fi
            set total <- total + got.get(0);
          done
          return total;
        }";
    assert_eq!(run(source), Some(190));
}

#[test]
fn a_failed_replacement_leaves_the_field_in_place() {
    let source = "
        define class Cell as pub let mut Array<int> items = new Array<int>(); end
        fnc fresh(bool fail): Array<int> {
          if fail do throw! new Error(\"no\"); fi
          return new Array<int>();
        }
        pub mtd (mut self: Cell) swap(bool fail): int {
          let Array<int> old = take! self.items;
          self.items = fresh(fail);
          return old.size;
        }
        pub fnc main(): int {
          let mut Cell cell = new Cell();
          cell.items.add(4);
          cell.items.add(5);
          try { cell.swap(true); return 1; } catch (failure) { cell.items.add(6); }
          if cell.items.size != 3 || cell.items.get(1) != 5 do return 2; fi
          return cell.swap(false) * 10 + cell.items.size;
        }";
    assert_eq!(run(source), Some(30));
}

#[test]
fn functions_overload_by_parameter_count_and_nest() {
    let source = "
        define class Pair<A, B> as pub val A first; pub val B second; end
        fnc pick<T>(T a): T { return a; }
        fnc pick<T>(T a, T b): T { return b; }
        fnc pair<A, B>(A a, B b): Pair<A, B> { return new Pair<A, B>(a, b); }
        fnc sum(Pair<int, Pair<int, bool>> p): int {
          if p.second.second do return p.first + p.second.first; fi
          return 0;
        }
        pub fnc main(): int {
          val Pair<int, bool> inner = pair<int, bool>(pick<int>(3), true);
          if inner.first != 3 do return 0; fi
          val Pair<int, Pair<int, bool>> outer = new Pair<int, Pair<int, bool>>(4, new Pair<int, bool>(5, true));
          // `boolean` and `bool` are one type, so this is the same copy.
          val Pair<int, boolean> same = pair<int, bool>(1, false);
          return sum(outer) * 10 + pick<int>(1, 2);
        }";
    assert_eq!(run(source), Some(92));
}

#[test]
fn comparisons_are_still_comparisons() {
    let source = "
        fnc both(bool a, bool b): int { if a && b do return 1; fi return 0; }
        pub fnc main(): int {
          val int a = 1; val int b = 2; val int c = 9; val int d = 4;
          let int n = 0;
          if a < b do set n <- n + 1; fi
          if a < (b) && c > (d) do set n <- n + 2; fi
          return n + both(a < b, (c) > d) * 4;
        }";
    assert_eq!(run(source), Some(7));
}

#[test]
fn a_type_argument_means_the_same_in_every_file() {
    // Files of two folders declare a Point. Each copy must use the one named by
    // its caller.
    let holder = format!(
        "define pub module holder as {} end",
        HOLDER.replace("pub mtd", "mtd").replace("mtd", "pub mtd")
    );
    let shapes = "
        import module holder from \"../holder.atto\";
        define pub class Point as pub val int x; end
        pub fnc held(): holder.Holder<Point> { return holder.holding<Point>(new Point(7)); }";
    let source = "
        import module holder from \"./holder.atto\";
        import namespace shapes from \"./shapes/shapes.atto\";
        define class Point as pub val int y; end
        fnc theirs(Option<shapes.Point> value): int {
          if value.is_none() do return 0; fi return value.unwrap().x;
        }
        fnc ours(Option<Point> value): int {
          if value.is_none() do return 0; fi return value.unwrap().y;
        }
        pub fnc main(): int {
          let mut holder.Holder<shapes.Point> a = shapes.held();
          let mut holder.Holder<Point> b = holder.holding<Point>(new Point(5));
          return theirs(a.empty()) * 10 + ours(b.empty());
        }";
    let files = [
        ("holder.atto", holder.as_str()),
        ("shapes/shapes.atto", shapes),
    ];
    assert_eq!(run_package(source, &files), Some(75));

    let mixed = source.replace("shapes.held()", "holder.holding<Point>(new Point(5))");
    assert!(compile_package(&mixed, &files).is_err());
}

#[test]
fn what_is_not_supported_is_rejected() {
    let id = "fnc id<T>(T value): T { return value; }";
    let main = "pub fnc main(): int { return 0; }";
    let call = |body: &str| format!("{id} pub fnc main(): int {{ {body} }}");
    let class = |text: &str| format!("{text} {main}");
    let exchange = |body: &str| {
        format!(
            "define class Cell as pub let mut Array<int> items = new Array<int>(); end
            pub mtd (mut self: Cell) swap(): int {{ {body} }}
            pub fnc main(): int {{ let mut Cell c = new Cell(); return c.swap(); }}"
        )
    };
    for (source, message) in [
        (call("return id<int, int>(1);"), "id takes 1 type arguments, found 2"),
        (call("return id<Nothing>(1);"), "unknown type Nothing"),
        (call("return main<int>();"), "no generic function main"),
        (call("return id<int>(true);"), ""),
        (
            format!("define actor A as receive(ActorMail<String> m): void {{ return; }} end {}", call("id<A>(1); return 0;")),
            "an actor cannot be a type argument",
        ),
        (
            class("fnc id<int>(int value): int { return value; }"),
            "int is already a type",
        ),
        (class("fnc id<T, T>(T v): T { return v; }"), "duplicate type parameter T"),
        (class("fnc id<T: Any>(T v): T { return v; }"), "the only limits"),
        (
            class("define class T as pub val int x; end fnc id<T>(T v): T { return v; }"),
            "type parameter T is also a declared type",
        ),
        (
            class("define interface C as pick<T>(T v): T; end"),
            "E_GENERIC_DISPATCH_OPEN",
        ),
        (
            class("define class B<T> as pub val T x; end define class B as pub val int x; end"),
            "E_DUPLICATE",
        ),
        (
            class("define class B<T> as pub val T x; end mtd (B self) get(): int { return 1; }"),
            "must repeat the type parameters",
        ),
        (
            "define class B<T> as pub val T x; end pub fnc main(): int { val B b = new B<int>(1); return 0; }".into(),
            "B needs a type argument for T",
        ),
        // Each copy asks for a larger one.
        (
            "define class P<T> as pub val int x; end
            fnc grow<T>(int n): int { return grow<P<T>>(n); }
            pub fnc main(): int { return grow<int>(1); }"
                .into(),
            "E_GENERIC_LIMIT",
        ),
        (
            "define class P<A, B> as pub val int x; end
            fnc grow<T>(int n): int { return grow<P<T, T>>(n); }
            pub fnc main(): int { return grow<int>(1); }"
                .into(),
            "E_GENERIC_LIMIT",
        ),
        // A copy still ends the use of what it takes, also for scalars.
        (
            "fnc twice<T>(rebind T v): T { val T a = take! v; return take! v; }
            pub fnc main(): int { return twice<int>(1); }"
                .into(),
            "use after move",
        ),
        (
            exchange("let Array<int> old = take! self.items; return old.size;"),
            "must be set again by the next statement",
        ),
        (
            exchange("let Array<int> old = take! self.items; self.items = take! old; return 0;"),
            "cannot be part of the value that replaces it",
        ),
        (
            exchange(
                "let Array<int> old = take! self.items; self.items = Array.of(self.items.size); return 0;",
            ),
            "",
        ),
    ] {
        let error = compile(&source).expect_err(&source);
        assert!(error.contains(message), "{source}\n{error}");
        assert!(!error.contains("panicked"), "{source}\n{error}");
    }
}

/// `replace_copy` cannot copy a `Point`, and nothing calls it for one. Working
/// out what `refill` writes must not count as a call.
#[test]
fn unwritten_receivers_of_generic_methods_are_inferred() {
    let source = |main: &str| {
        with_holder(&format!(
            "define class Point as pub val int x; end
             pub mtd (Holder<T>) refill(T next): void {{ self.replace_copy(next); return; }}
             pub mtd (Holder<T>) drain(): Option<T> {{ return self.empty(); }}
             fnc look(Holder<int> h): void {{ {main} return; }}
             pub fnc main(): int {{
               let mut Holder<int> number = new Holder<int>();
               number.refill(7);
               let Point first = new Point(4);
               let mut Holder<Point> point = holding<Point>(take! first);
               if point.drain().is_none() || point.is_full() do return 0; fi
               return number.drain().unwrap_or(0);
             }}"
        ))
    };
    assert_eq!(run(&source("")), Some(7));
    // Both writes reach the caller, so a read-only borrow cannot call them.
    let error = compile(&source("h.refill(1);")).unwrap_err();
    assert!(error.contains("E_BORROW"), "{error}");
}

#[test]
fn a_result_may_not_be_dropped() {
    let risky = "fnc risky(int value): Result<int, String> {
          if value > 3 do return Err(\"too big\"); fi
          return Ok(value);
        }
        fnc plain(int value): int { return value; }";
    let source = format!("{risky} pub fnc main(): int {{ risky(5); return 42; }}");
    let error = compile(&source).expect_err("nobody looks at the error");
    assert!(error.contains("E_UNUSED: a Result must be used"), "{error}");
    // Every way to look at it is fine, and so is an unused int or Option.
    let source = format!(
        "{risky}
        fnc pass_on(int value): Result<int, String> {{ return risky(value); }}
        pub fnc main(): int {{
          risky(3).unwrap();
          risky(5).is_err();
          plain(1);
          let mut Array<int> values = new Array<int>();
          values.add(1);
          values.pop();
          val Result<int, String> kept = pass_on(5);
          return kept.is_err() ? 42 : 1;
        }}"
    );
    assert_eq!(run(&source), Some(42));
}

/// The answer to a request can fail too (owner ruling of 2027-01-02).
#[test]
fn the_result_of_a_reply_may_not_be_dropped() {
    for name in ["respond_with", "reply"] {
        let actor = |after: &str| {
            format!(
                "define class N implements UnaryRequest<R> as pub val int n; end
                define class R as pub val int r; end
                define serial actor A receives N sends R as
                  receive(ActorMail<N> mail): void {{ {} }}
                end
                pub fnc main(): int {{ return 42; }}",
                after.replace("REPLY", &format!("mail.{name}(new R(1))"))
            )
        };
        let error = compile(&actor("REPLY;")).expect_err("nobody looks at the error");
        assert!(error.contains("E_UNUSED: a Result must be used"), "{error}");
        for used in [
            "REPLY.unwrap();",
            "if REPLY.is_err() do stdio.println(\"late\"); fi",
            "do match REPLY over on Ok() -> {} on Err(e) -> { stdio.println(\"late\"); } end",
        ] {
            compile(&actor(used)).unwrap_or_else(|error| panic!("{used}: {error}"));
        }
    }
}

#[test]
fn unwrap_or_works_on_a_result_as_on_an_option() {
    let half = "fnc half(int value): Result<int, String> {
          if (value & 1) == 1 do return Err(\"odd number\"); fi
          return Ok(value >>> 1);
        }";
    let source = format!(
        "{half}
        pub fnc main(): int {{
          if half(6).unwrap_or(0) != 3 || half(7).unwrap_or(-1) != -1 do return 1; fi
          val Result<bool, int> flag = Err(5);
          if flag.unwrap_or(false) || flag.is_ok() do return 2; fi
          return 42;
        }}"
    );
    assert_eq!(run(&source), Some(42));
    let source = format!("{half} pub fnc main(): int {{ return half(6).unwrap_or(); }}");
    let error = compile(&source).expect_err("no fallback");
    assert!(
        error.contains("E_ARITY: unwrap_or takes 1 argument(s), found 0"),
        "{error}"
    );
}
