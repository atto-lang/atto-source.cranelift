//! `match` over `Option` and `Result`, run as native code.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;

const PRELUDE: &str = "
fnc half(int x): Option<int> {
  if (x & 1) == 1 do return None; fi
  return Some(Integer.div_trunc(x, 2));
}
fnc checked(int x): Result<int, int> {
  if x < 0 do return Err(x); fi
  return Ok(x);
}
define class Counter as
  pub let int calls = 0;
  pub next(mut self)(): Option<int> { set self.calls <- self.calls + 1; return Some(self.calls); }
end
";

fn compile(source: &str) -> Result<Vec<u8>, String> {
    nominal_guest::compile(&format!("{PRELUDE}{source}"))
}

fn run(source: &str) -> i64 {
    nominal_guest::run(&format!("{PRELUDE}{source}")).expect("guest failed")
}

#[test]
fn statement_and_value_matches_select_the_right_arm() {
    let source = "
fnc a(Option<int> v): int { match v over on Some(x) -> { return x; } on None -> { return -1; } end }
fnc b(Option<int> v): int { return match v over on None -> -1, on Some(x) -> x end; }
fnc c(int x): int { return match checked(x) over on Ok(v) -> v + 1, on Err(e) -> e - 1 end; }
fnc d(int x): int { match checked(x) over on Err(e) -> { return e; } on Ok(_) -> { return 7; } end }
fnc e(int x): int { return match half(x) over on Some(v) -> v, on _ -> 50 end; }
fnc f(int x): int { return match half(x) over on Some(v) when v > 3 -> 1, on Some(v) -> v, on None -> 9 end; }
pub fnc main(): int {
  if a(half(8)) != 4 || a(half(7)) != -1 do return 1; fi
  if b(half(8)) != 4 || b(half(7)) != -1 do return 2; fi
  if c(5) != 6 || c(-5) != -6 do return 3; fi
  if d(5) != 7 || d(-5) != -5 do return 4; fi
  if e(4) != 2 || e(5) != 50 do return 5; fi
  if f(8) != 1 || f(4) != 2 || f(1) != 9 do return 6; fi
  return 42;
}";
    assert_eq!(run(source), 42);
}

#[test]
fn the_subject_runs_once() {
    let source = "
pub fnc main(): int {
  val c = new Counter();
  let int sum = 0;
  match c.next() over on Some(v) -> { set sum <- sum + v; } on None -> { return 1; } end
  set sum <- sum + match c.next() over on None -> 100, on Some(v) -> v end;
  return c.calls * 10 + sum;
}";
    assert_eq!(run(source), 23);
}

#[test]
fn a_borrowed_value_can_be_matched_again_and_returned() {
    let source = "
fnc either(Option<int> left, Option<int> right): Option<int> {
  match left over on Some(v) -> { return Some(v); } on None -> { return right; } end
}
fnc keep(Result<bool, String> value): Result<bool, String> { return value; }
pub fnc main(): int {
  val Option<int> value = half(6);
  let int sum = 0;
  match value over on Some(v) -> { set sum <- v; match value over on Some(w) -> { set sum <- sum + w; } on None -> { return 6; } end } on None -> { return 1; } end
  match value over on Some(v) -> { set sum <- sum + v; } on None -> { return 2; } end
  val Option<int> none = half(1);
  val int first = match either(none, value) over on Some(v) -> v, on None -> -1 end;
  val int again = match either(value, none) over on Some(v) -> v, on None -> -1 end;
  val Result<bool, String> bad = keep(Err(\"x\"));
  match bad over on Ok(v) -> { return 3; } on Err(e) -> { if e != \"x\" do return 4; fi } end
  match bad over on Ok(v) -> { return 5; } on Err(e) -> { set sum <- sum + 100; } end
  return sum + first + again;
}";
    assert_eq!(run(source), 3 + 3 + 3 + 100 + 3 + 3);
}

#[test]
fn an_arm_owns_the_object_of_a_value_that_the_match_takes() {
    let source = "
fnc keep(rebind Counter c): int { return 5; }
pub fnc main(): int {
  let int sum = match Some(new Counter()) over on Some(c) -> c.calls + 1, on None -> 100 end;
  let Option<Counter> made = Some(new Counter());
  set sum <- sum + match made over on Some(c) -> c.calls + 10, on None -> 200 end;
  set sum <- sum + match take! made over on Some(c) -> keep(take! c), on None -> 300 end;
  return sum;
}";
    assert_eq!(run(source), 16);
}

#[test]
fn incomplete_or_mistyped_matches_are_rejected() {
    for (body, message) in [
        (
            "match half(1) over on Some(v) -> { return v; } end return 0;",
            "E_EXHAUSTIVE",
        ),
        (
            "match checked(1) over on Ok(v) -> { return v; } end return 0;",
            "E_EXHAUSTIVE",
        ),
        (
            "return match half(1) over on Some(v) when v > 1 -> v, on None -> 0 end;",
            "E_EXHAUSTIVE",
        ),
        (
            "return match half(1) over on None -> 1, on None -> 0 end;",
            "E_DUPLICATE",
        ),
        (
            "return match half(1) over on Ok(v) -> v, on Err(e) -> e end;",
            "unknown variant Ok",
        ),
        (
            "return match checked(1) over on Some(v) -> v, on None -> 0 end;",
            "unknown variant Some",
        ),
        (
            "return match half(1) over on Some -> 1, on None -> 0 end;",
            "malformed payload",
        ),
        (
            "return match half(1) over on Some(v) -> v, on None(v) -> v end;",
            "malformed payload",
        ),
        (
            "return match half(1) over on 1 -> 1, on _ -> 0 end;",
            "names a variant",
        ),
        (
            "return match half(1) over on _ -> 1, on None -> 0 end;",
            "must come last",
        ),
        (
            "return match half(1) over on Some(v) -> v, on None -> 0, on _ -> 1 end;",
            "can never run",
        ),
        (
            "return match half(1) over on Some(v) -> v, on None -> true end;",
            "type mismatch",
        ),
        (
            "match half(1) over on Some(v) -> { } on None -> { } end return v;",
            "unbound name v",
        ),
        (
            "return match Some(later()) over on Some(c) -> 1, on None -> 0 end;",
            "requires int, bool, String, enum, or nested",
        ),
    ] {
        let error = compile(&format!(
            "fnc later(): Future<int> {{ return task {{ return 1; }}; }} pub fnc main(): int {{ {body} }}"
        ))
        .expect_err(body);
        assert!(
            error.contains("E_NOMINAL_SOURCE") && error.contains(message),
            "{body}\n{error}"
        );
    }
}

#[test]
fn a_nested_payload_can_be_matched_passed_and_returned() {
    let source = "
        fnc staged(int kind): Option<Option<int>> {
          if kind == 0 do return None; fi
          if kind == 1 do return Some(None); fi
          return Some(Some(kind));
        }
        fnc value(Option<int> made): int {
          match made over
            on Some(v) -> { return v; }
            on None -> { return -1; }
          end
        }
        fnc published(Option<Option<int>> result): int {
          match result over
            on Some(root) -> { return value(root) + value(root); }
            on None -> { return -2000; }
          end
        }
        fnc inner(Option<Option<int>> result): Option<int> {
          match result over
            on Some(root) -> { return root; }
            on None -> { return Some(7); }
          end
        }
        fnc deep(Result<Option<int>, String> made): int {
          return match made over
            on Ok(found) -> match found over on Some(v) -> v, on None -> 1 end,
            on Err(reason) -> 2
          end;
        }
        pub fnc main(): int {
          if published(staged(0)) != -2000 || published(staged(1)) != -2 || published(staged(9)) != 18 do return 1; fi
          if value(inner(staged(0))) != 7 || value(inner(staged(1))) != -1 || value(inner(staged(9))) != 9 do return 2; fi
          if deep(Ok(Some(5))) != 5 || deep(Ok(None)) != 1 || deep(Err(\"no\")) != 2 do return 3; fi
          return 42;
        }";
    assert_eq!(run(source), 42);
}

const BOX: &str = "
define pub class Packet as
  pub val Array<int> data;
  pub constructor(rebind Array<int> data) { self.data = take! data; }
end
fnc filled(int count): Array<int> {
  let mut Array<int> made = new Array<int>();
  for (let int i = 0; i < count; set i <- i + 1) { made.add(i + 5); }
  return take! made;
}
fnc keep(rebind Option<Array<int>> gone): int { return 0; }
";

#[test]
fn a_borrowed_owned_payload_is_lent_to_the_arm() {
    let source = format!(
        "{BOX}
        fnc read(int count): Result<Packet, String> {{
          if count == 0 do return Err(\"empty\"); fi
          return Ok(new Packet(filled(count)));
        }}
        fnc total(Result<Packet, String> result): int {{
          match result over
            on Ok(found) -> {{ return found.data.get(0) * 100 + found.data.size; }}
            on Err(reason) -> {{ return reason eq \"empty\" ? -1 : -2; }}
          end
        }}
        fnc size(Option<Array<int>> maybe): int {{
          return match maybe over on Some(a) if a.size > 3 -> 100, on Some(a) -> a.size, on None -> -1 end;
        }}
        fnc first(Option<Array<int>> maybe): int {{
          match maybe over
            on Some(a) -> {{ let int sum = 0; for (const x of a) {{ set sum <- sum + x; }} return sum; }}
            on None -> {{ return 0; }}
          end
        }}
        pub fnc main(): int {{
          val Result<Packet, String> good = read(2);
          if total(good) != 502 || total(good) != 502 || total(read(0)) != -1 do return 1; fi
          val Option<Array<int>> some = Some(filled(3));
          if size(some) != 3 || size(some) != 3 || size(None) != -1 || first(some) != 18 do return 2; fi
          if size(Some(filled(4))) != 100 do return 3; fi
          return 42;
        }}"
    );
    assert_eq!(run(&source), 42);
}

#[test]
fn a_named_result_is_lent_and_take_gives_it_to_the_arm() {
    let source = format!(
        "{BOX}
        fnc made(int count): Result<Packet, String> {{
          if count == 0 do return Err(\"empty\"); fi
          return Ok(new Packet(filled(count)));
        }}
        fnc risky(int n): int {{ if n == 0 do throw! new Error(\"zero\"); fi return n; }}
        fnc passed_on(int n): int {{
          val attempt = trap! risky(n);
          match take! attempt over on Ok(v) -> {{ return v; }} on Err(e) -> {{ throw! e; }} end
        }}
        fnc size(rebind Packet packet): int {{ return packet.data.size; }}
        pub fnc main(): int {{
          val Result<Packet, String> held = made(3);
          let int sum = 0;
          do match held over on Ok(p) -> {{ set sum <- sum + p.data.size; }} on Err(e) -> {{ }} end
          do match held over on Ok(p) -> {{ set sum <- sum + p.data.size; }} on Err(e) -> {{ }} end
          set sum <- sum + match held over on Ok(p) -> p.data.size, on Err(e) -> 100 end;
          do match take! held over on Ok(p) -> {{ set sum <- sum + size(take! p); }} on Err(e) -> {{ }} end
          try {{ set sum <- sum + passed_on(0); }} catch (e) {{ set sum <- sum + 30; }}
          return sum;
        }}"
    );
    assert_eq!(run(&source), 42);
}

#[test]
fn a_lent_payload_cannot_outlive_or_change_its_owner() {
    for (parts, message) in [
        (
            "fnc f(Option<Array<int>> maybe): Array<int> {
              match maybe over on Some(a) -> { return a; } on None -> { return filled(1); } end
            }",
            "E_BORROW",
        ),
        (
            "fnc f(Option<Array<int>> maybe): Array<int> {
              match maybe over on Some(a) -> { return take! a; } on None -> { return filled(1); } end
            }",
            "E_BORROW",
        ),
        (
            "fnc f(Option<Array<int>> maybe): int {
              match maybe over on Some(a) -> { a.add(1); return 1; } on None -> { return 0; } end
            }",
            "E_BORROW",
        ),
        (
            "fnc f(): int {
              val Option<Array<int>> held = Some(filled(1));
              match held over
                on Some(a) -> { keep(take! held); return a.size; }
                on None -> { return 0; }
              end
            }",
            "E_BORROW",
        ),
        (
            "fnc f(): int {
              let mut Option<Array<int>> held = Some(filled(1));
              match held over
                on Some(a) -> { set held <- None; return a.size; }
                on None -> { return 0; }
              end
            }",
            "E_BORROW: held cannot be set while a borrows it",
        ),
        (
            "define class Slot as let mut Option<Array<int>> item = None; end
            pub mtd (mut self: Slot) f(): int {
              match self.item over
                on Some(a) -> {
                  let Option<Array<int>> old = take! self.item;
                  self.item = None;
                  return a.size;
                }
                on None -> { return 0; }
              end
            }",
            "E_BORROW",
        ),
        (
            "fnc f(): Array<int> {
              val Result<Array<int>, String> made = Ok(filled(2));
              match made over on Ok(a) -> { return take! a; } on Err(e) -> { return filled(1); } end
            }",
            "E_BORROW",
        ),
        (
            "fnc f(): int {
              val Result<Array<int>, String> made = Ok(filled(2));
              match made over on Ok(a) -> { let Array<int> own = take! a; return own.size; } on Err(e) -> { return 1; } end
            }",
            "E_BORROW",
        ),
        (
            "fnc f(): int {
              val Result<Array<int>, String> made = Ok(filled(2));
              do match take! made over on Ok(a) -> { } on Err(e) -> { } end
              return made.is_ok() ? 1 : 0;
            }",
            "E_",
        ),
        (
            "fnc f(Result<Array<int>, String> made): Array<int> {
              match made over on Ok(a) -> { return a; } on Err(e) -> { return filled(1); } end
            }",
            "E_BORROW",
        ),
        (
            "fnc f(Result<Array<int>, String> made): int {
              match made over on Ok(a) -> { a.add(1); return 1; } on Err(e) -> { return 0; } end
            }",
            "E_BORROW",
        ),
        (
            "fnc f(Option<Option<Array<int>>> maybe): Option<Array<int>> {
              match maybe over on Some(a) -> { return a; } on None -> { return None; } end
            }",
            "E_BORROW",
        ),
    ] {
        let source = format!("{BOX}\n{parts}\npub fnc main(): int {{ return 0; }}");
        let error = compile(&source).expect_err(parts);
        assert!(error.contains(message), "{parts}\n{error}");
    }
}

const NESTED: &str = "
define class Step as
  pub let Option<Counter> item;
  pub let int n = 1;
  constructor() { self.item = Some(new Counter()); }
end
define class Outer as
  pub let Step step;
  pub let Step other;
  constructor() { self.step = new Step(); self.other = new Step(); }
end
fnc keep(rebind Counter c): int { return c.calls + 5; }
";

#[test]
fn a_field_of_a_field_can_be_taken() {
    let source = format!(
        "{NESTED}
fnc taken(rebind Outer o): int {{
  return match take! o.step.item over on Some(c) -> keep(take! c), on None -> 100 end;
}}
pub fnc main(): int {{
  val Outer o = new Outer();
  let int sum = o.step.n;
  match take! o.step.item over on Some(c) -> {{ set sum <- sum + keep(take! c); }} on None -> {{ return 200; }} end
  set sum <- sum + o.other.n;
  val Option<Counter> left = take! o.other.item;
  match left over on Some(c) -> {{ set sum <- sum + c.calls + 10; }} on None -> {{ return 300; }} end
  set o.step <- new Step();
  set sum <- sum + o.step.n;
  return sum + taken(new Outer());
}}"
    );
    assert_eq!(run(&source), 1 + 5 + 1 + 10 + 1 + 5);
}

#[test]
fn a_field_of_a_field_is_taken_once_and_only_from_an_owner() {
    for body in [
        // Twice, or a part of what was taken.
        "fnc f(rebind Outer o): int { val a = take! o.step.item; val b = take! o.step.item; return 0; }",
        "fnc f(rebind Outer o): int { val a = take! o.step.item; return o.step.n; }",
        "fnc f(rebind Outer o): int { val a = take! o.step; val b = take! o.step.item; return 0; }",
        "fnc f(rebind Outer o): int { val a = take! o.step.item; val b = take! o; return 0; }",
        // In a loop, the second round would take it again.
        "fnc f(rebind Outer o): int { for (let int i = 0; i < 2; set i <- i + 1) { val a = take! o.step.item; } return 0; }",
        // The caller keeps what it lent.
        "fnc f(Outer o): int { val a = take! o.step.item; return 0; }",
        // A loan of the object is still in use.
        "fnc f(rebind Outer o): int { const view = borrow! o; val a = take! o.step.item; return view.step.n; }",
        // A number is not owned.
        "fnc f(rebind Outer o): int { return take! o.step.n; }",
    ] {
        let source = format!("{NESTED}{body} pub fnc main(): int {{ return f(new Outer()); }}");
        let error = compile(&source).expect_err(body);
        assert!(
            error.contains("field move requires") || error.contains("E_MOVED"),
            "{body}: {error}"
        );
    }
}

#[test]
fn several_taken_fields_can_be_set_again_one_by_one() {
    let source = format!(
        "{NESTED}
fnc size(Outer o): int {{ return o.step.n + o.other.n; }}
pub fnc main(): int {{
  val Outer o = new Outer();
  val a = take! o.step;
  val b = take! o.other;
  set o.step <- new Step();
  set o.other <- new Step();
  return size(o) + a.n + b.n + size(o);
}}"
    );
    assert_eq!(run(&source), 6);
    for body in [
        "val a = take! o.step; val b = take! o.other; set o.step <- new Step(); return size(o);",
        "val a = take! o.step; val b = take! o.other; set o.step <- new Step(); return o.other.n;",
    ] {
        let source = format!(
            "{NESTED}
fnc size(Outer o): int {{ return o.step.n + o.other.n; }}
pub fnc main(): int {{ val Outer o = new Outer(); {body} }}"
        );
        let error = compile(&source).expect_err(body);
        assert!(!error.contains("E_MUTABILITY"), "{body}: {error}");
    }
}
