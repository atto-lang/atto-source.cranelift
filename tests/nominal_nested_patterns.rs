//! `on Ok(Some(v))`: variants inside variants in the arms of a `match`.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};

const PRELUDE: &str = "
define class Box as
  pub let int n;
  constructor(int n) { self.n = n; }
end
define enum Color { red, green, blue }
define enum Shape as
  Dot
  Side: Option<int>
  Paint: Color
end
fnc keep(rebind Box b): int { return b.n; }
fnc boxed(int n): Option<Result<Box, string>> {
  if n == 0 do return None; fi
  if n < 0 do return Some(Err(\"bad\")); fi
  return Some(Ok(new Box(n)));
}
";

fn runs(source: &str) -> i64 {
    run(&format!("{PRELUDE}{source}")).expect("guest failed")
}
fn refused(source: &str) -> String {
    compile(&format!("{PRELUDE}{source}")).expect_err(source)
}

#[test]
fn nested_arms_run_in_both_forms_of_match() {
    let source = "
fnc value(Result<Option<int>, string> r): int {
  return match r over on Ok(Some(v)) -> v, on Ok(None) -> 1, on Err(e) -> 2 end;
}
fnc statement(Result<Option<int>, string> r): int {
  do match r over on Err(e) -> { return 2; } on Ok(None) -> { return 1; } on Ok(Some(v)) -> { return v; } end
}
pub fnc main(): int {
  val Result<Option<int>, string> some = Ok(Some(7));
  val Result<Option<int>, string> none = Ok(None);
  val Result<Option<int>, string> err = Err(\"x\");
  if value(some) != 7 || value(none) != 1 || value(err) != 2 do return 1; fi
  if statement(some) != 7 || statement(none) != 1 || statement(err) != 2 do return 2; fi
  return 42;
}";
    assert_eq!(runs(source), 42);
}

#[test]
fn a_later_arm_gets_what_a_nested_one_leaves() {
    let source = "
fnc pick(Result<Option<int>, string> r): int {
  return match r over
    on Ok(Some(v)) when v > 10 -> 100
    on Ok(Some(v)) -> v
    on _ -> 1
  end;
}
fnc whole(Option<Option<int>> o): int {
  return match o over on Some(None) -> 5, on Some(rest) -> rest.unwrap(), on None -> 6 end;
}
pub fnc main(): int {
  val Result<Option<int>, string> big = Ok(Some(11));
  val Result<Option<int>, string> small = Ok(Some(3));
  val Result<Option<int>, string> none = Ok(None);
  if pick(big) != 100 || pick(small) != 3 || pick(none) != 1 do return 1; fi
  val Option<Option<int>> a = Some(None);
  val Option<Option<int>> b = Some(Some(8));
  val Option<Option<int>> c = None;
  if whole(a) != 5 || whole(b) != 8 || whole(c) != 6 do return 2; fi
  return 42;
}";
    assert_eq!(runs(source), 42);
}

#[test]
fn enums_nest_in_sums_and_sums_in_enums() {
    let source = "
fnc color(Option<Color> o): int {
  return match o over on Some(Color.red) -> 1, on Some(Color.green) -> 2, on Some(Color.blue) -> 3, on None -> 4 end;
}
fnc shape(Shape s): int {
  return match s over
    on Dot -> 1
    on Side(Some(n)) -> n
    on Side(None) -> 2
    on Paint(Color.blue) -> 3
    on Paint(c) -> 4
  end;
}
pub fnc main(): int {
  if color(Some(Color.red)) != 1 || color(Some(Color.green)) != 2 || color(Some(Color.blue)) != 3 || color(None) != 4 do return 1; fi
  if shape(Shape.Dot) != 1 || shape(Shape.Side(Some(9))) != 9 || shape(Shape.Side(None)) != 2 do return 2; fi
  if shape(Shape.Paint(Color.blue)) != 3 || shape(Shape.Paint(Color.red)) != 4 do return 3; fi
  return 42;
}";
    assert_eq!(runs(source), 42);
}

#[test]
fn a_nested_arm_reads_a_lent_object_and_owns_a_taken_one() {
    let source = "
fnc read(Option<Result<Box, string>> o): int {
  do match o over on Some(Ok(b)) -> { return b.n; } on Some(Err(e)) -> { return 1; } on None -> { return 2; } end
}
fnc taken(rebind Option<Result<Box, string>> o): int {
  do match take! o over on Some(Ok(b)) -> { return keep(take! b); } on Some(Err(e)) -> { return 1; } on None -> { return 2; } end
}
pub fnc main(): int {
  val o = boxed(5);
  return read(o) + read(o) + read(boxed(0)) + read(boxed(-1)) + taken(take! o) + taken(boxed(24));
}";
    assert_eq!(runs(source), 5 + 5 + 2 + 1 + 5 + 24);
}

#[test]
fn every_nested_case_has_to_be_covered_once() {
    let result = "fnc f(Result<Option<int>, string> r): int { return match r over ARMS end; } pub fnc main(): int { return 0; }";
    let color = "fnc f(Option<Color> o): int { return match o over ARMS end; } pub fnc main(): int { return 0; }";
    for (source, arms, message) in [
        (
            result,
            "on Ok(Some(v)) -> v, on Err(e) -> 2",
            "E_EXHAUSTIVE",
        ),
        (result, "on Ok(None) -> 1, on Err(e) -> 2", "E_EXHAUSTIVE"),
        (
            result,
            "on Ok(Some(v)) when v > 1 -> v, on Ok(None) -> 1, on Err(e) -> 2",
            "E_EXHAUSTIVE",
        ),
        (
            result,
            "on Ok(x) -> 1, on Ok(Some(v)) -> v, on Err(e) -> 2",
            "E_DUPLICATE",
        ),
        (
            result,
            "on Ok(Some(v)) -> v, on Ok(None) -> 1, on Ok(x) -> 3, on Err(e) -> 2",
            "E_DUPLICATE",
        ),
        (
            result,
            "on Ok(Some(v)) -> v, on Ok(Some(w)) -> w, on Ok(None) -> 1, on Err(e) -> 2",
            "E_DUPLICATE",
        ),
        (
            result,
            "on Ok(Some(v)) -> v, on Ok(None) -> 1, on Err(e) -> 2, on _ -> 3",
            "can never run",
        ),
        (
            result,
            "on Ok(Ok(v)) -> v, on Ok(None) -> 1, on Err(e) -> 2",
            "unknown variant Ok",
        ),
        (
            result,
            "on Ok(Some(v)) -> v, on Ok(None) -> 1, on Err(Some(e)) -> 2",
            "needs an Option, Result or enum",
        ),
        (
            color,
            "on Some(Color.red) -> 1, on Some(Color.green) -> 2, on None -> 4",
            "E_EXHAUSTIVE",
        ),
        (
            color,
            "on Some(Shape.Dot) -> 1, on _ -> 2",
            "names another enum",
        ),
    ] {
        let error = refused(&source.replace("ARMS", arms));
        assert!(error.contains(message), "{arms}: {error}");
    }
}

#[test]
fn a_lent_nested_object_cannot_be_taken() {
    let error = refused(
        "fnc f(Option<Result<Box, string>> o): int {
  do match o over on Some(Ok(b)) -> { return keep(take! b); } on Some(Err(e)) -> { return 1; } on None -> { return 2; } end
}
pub fnc main(): int { return f(boxed(1)); }",
    );
    assert!(error.contains("E_BORROW"), "{error}");
}
