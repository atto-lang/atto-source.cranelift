//! `[a, b]` builds an owned array where the program states the array type.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};

fn body(text: &str) -> Option<i64> {
    run(&format!("pub fnc main(): int {{ {text} }}"))
}

#[test]
fn a_literal_builds_an_array_in_order() {
    let text = "val Array<int> a = [40, -3, 7]; return a.size * 1000 + a.get(0) + a[1] + a.get(2);";
    assert_eq!(body(text), Some(3044));
    let bools =
        "val Array<bool> a = [true, false]; if a.get(0) && !a.get(1) do return 1; fi return 2;";
    assert_eq!(body(bools), Some(1));
    // An empty literal takes its element type from the declaration.
    let empty = "let mut Array<int> a = []; a.add(5); return a.size * 10 + a.get(0);";
    assert_eq!(body(empty), Some(15));
}

#[test]
fn elements_run_once_from_left_to_right() {
    let source = "
        define class Counter as
          pub let int n = 0;
          pub next(mut self)(): int { self.n = self.n + 1; return self.n; }
        end
        pub fnc main(): int {
          val c = new Counter();
          val Array<int> a = [c.next(), c.next(), c.next()];
          return a.get(0) * 1000 + a.get(1) * 100 + a.get(2) * 10 + c.n;
        }";
    assert_eq!(run(source), Some(1233));
}

#[test]
fn a_literal_fits_parameters_results_and_fields() {
    let source = "
        define class Bag as
          pub let mut Array<int> items;
          pub constructor() { self.items = [1, 2]; }
        end
        fnc sum(Array<int> values): int {
          let int total = 0;
          for (const value of values) { set total <- total + value; }
          return total;
        }
        fnc pair(int x): Array<int> { return [x, x + 1]; }
        pub fnc main(): int {
          val bag = new Bag();
          bag.items.add(4);
          return sum([10, 20]) * 1000 + sum(pair(5)) * 10 + sum(bag.items);
        }";
    assert_eq!(run(source), Some(30_117));
}

#[test]
fn a_literal_needs_a_type_and_matching_elements() {
    for (text, message) in [
        ("val a = [1, 2]; return 1;", "declared Array type"),
        ("val Array<int> a = [1, true]; return 1;", "type mismatch"),
        ("val int a = [1]; return a;", "declared Array type"),
        (
            "val Array<int> inner = [1]; val Array<Array<int>> a = [inner]; return 1;",
            "",
        ),
    ] {
        let source = format!("pub fnc main(): int {{ {text} }}");
        let error = compile(&source).expect_err(text);
        assert!(
            error.contains("E_NOMINAL_SOURCE") && error.contains(message),
            "{text}\n{error}"
        );
    }
}
