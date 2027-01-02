//! Interfaces as loans: an object is lent as any interface it implements, and
//! an interface as any interface it extends (atto-spec chapter 27).
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run, run_package};

const COUNTERS: &str = "
define interface Source as left(): int; next(mut self)(): int; end
define interface Named as id(): int; end
define interface Both extends Source, Named as end
define class Up implements Source as
  let mut int n = 0;
  pub left(): int { return 9 - self.n; }
  pub next(mut self)(): int { self.n = self.n + 1; return self.n; }
end
define class Down implements Both as
  let mut int n = 100;
  pub left(): int { return self.n; }
  pub next(mut self)(): int { self.n = self.n - 1; return self.n; }
  pub id(): int { return 7; }
end
define class Other as pub let int q = 1; end
fnc peek(Source s): int { return s.left(); }
fnc pull(mut Source s): int { return s.next(); }
fnc pull_three(mut Source s): int { pull(borrow! s); pull(borrow! s); val int last = s.next(); return last * 100 + peek(s); }
";

fn with(rest: &str) -> String {
    format!("{COUNTERS}\n{rest}")
}
fn main_of(body: &str) -> String {
    with(&format!("pub fnc main(): int {{ {body} }}"))
}

#[test]
fn an_object_is_lent_as_its_interface() {
    let source = main_of(
        "val up = new Up(); val down = new Down();
         if pull_three(borrow! up) != 306 do return 1; fi
         if pull_three(borrow! down) != 9797 do return 2; fi
         // The calls changed the objects themselves, not copies.
         return up.left() * 100 + down.left();",
    );
    assert_eq!(run(&source), Some(697));
}

#[test]
fn an_interface_is_lent_as_the_interface_it_extends() {
    let source = with(
        "fnc use_both(mut Both b): int { val int got = pull(borrow! b); return got * 10 + b.id() + peek(b) - got; }
         pub fnc main(): int { val down = new Down(); return use_both(borrow! down); }",
    );
    assert_eq!(run(&source), Some(997));
}

#[test]
fn a_mut_interface_parameter_that_keeps_the_object_accepts_take() {
    let source = with(
        "fnc hold(mut Source s): Source { return s; }
         pub fnc main(): int { val up = new Up(); val Source s = hold(take! up); val int got = s.next(); return got * 10 + s.left(); }",
    );
    assert_eq!(run(&source), Some(18));
}

#[test]
fn an_owned_object_still_converts() {
    let source = main_of(
        "val Source s = new Up(); s.next(); val Both b = new Down(); val int got = pull(borrow! s); return got * 10 + peek(b) + b.id();",
    );
    assert_eq!(run(&source), Some(127));
}

#[test]
fn lending_in_a_long_loop_uses_no_memory() {
    let source = main_of(
        "val up = new Up(); let mut int i = 0;
         while i < 200000 do pull(borrow! up); set i <- i + 1; done
         return 9 - up.left();",
    );
    assert_eq!(run(&source), Some(200000));
}

#[test]
fn generic_interfaces_are_separate_per_argument() {
    let source = "
        define interface Out<T> as send(mut self)(T value): Result<bool, int>; end
        define interface Log<T> extends Out<T> as count(): int; end
        define class Total implements Log<int>, Out<bool> as
          let mut int n = 0;
          pub send(mut self)(int value): Result<bool, int> { self.n = self.n + value; return Ok(true); }
          pub count(): int { return self.n; }
        end
        pub fnc main(): int { return 0; }";
    // One class cannot give one method two parameter types.
    assert!(compile(source).unwrap_err().contains("signature mismatch"));
    let source = source.replace(", Out<bool>", "").replace(
        "pub fnc main(): int { return 0; }",
        "fnc push<T>(mut Out<T> out, T value): bool { match out.send(value) over on Ok(sent) -> { return sent; } on Err(code) -> { return false; } end }
         fnc count(Log<int> log): int { return log.count(); }
         pub fnc main(): int {
           val total = new Total();
           if !push<int>(borrow! total, 40) || !push<int>(borrow! total, 2) do return 1; fi
           return count(total);
         }",
    );
    assert_eq!(run(&source), Some(42));
}

#[test]
fn an_imported_function_calls_an_implementation_it_cannot_see() {
    let lib = "define pub module lib as
          define pub interface Out as put(mut self)(int c): Result<int, int>; end
          pub fnc send(mut Out out, int c): int {
            match out.put(c) over on Ok(n) -> { return n; } on Err(e) -> { return -e; } end
          }
        end";
    let main = "import module lib from \"./lib.atto\";
        define class Pipe implements lib.Out as
          let mut int used = 0;
          pub put(mut self)(int c): Result<int, int> {
            let mut int n = 0;
            while n < c do self.used = self.used + 1; set n <- n + 1; done
            if self.used > 6 do return Err(5); fi
            return Ok(n);
          }
        end
        pub fnc main(): int { val pipe = new Pipe(); return lib.send(borrow! pipe, 4) * 10 - lib.send(borrow! pipe, 4); }";
    assert_eq!(run_package(main, &[("lib.atto", lib)]), Some(45));
}

#[test]
fn loans_as_interfaces_keep_the_rules_of_loans() {
    for (body, expected) in [
        (
            "val o = new Other(); return pull(borrow! o);",
            "does not implement",
        ),
        (
            "val up = new Up(); return pull(up);",
            "E_BORROW_MUT_REQUIRED",
        ),
        (
            "val up = new Up(); val view = borrow! up; return pull(borrow! view);",
            "readonly loan",
        ),
        (
            "val up = new Up(); return two(borrow! up, borrow! up);",
            "exclusive object loan",
        ),
        (
            "val up = new Up(); return mixed(borrow! up, up);",
            "exclusive object loan",
        ),
        // The bodies of `keep` and `hold` keep their parameter, so only `take!`
        // reaches it.
        (
            "val up = new Up(); val Source s = keep(up); return s.left();",
            "E_OWNERSHIP: the body keeps parameter s",
        ),
        (
            "val up = new Up(); val Source s = hold(borrow! up); return s.left();",
            "E_OWNERSHIP: the body keeps parameter s",
        ),
    ] {
        let source = with(&format!(
            "fnc two(mut Source a, mut Source b): int {{ return a.next() + b.next(); }}
             fnc mixed(mut Source a, Source b): int {{ return a.next() + b.left(); }}
             fnc keep(rebind Source s): Source {{ return take! s; }}
             fnc hold(mut Source s): Source {{ return s; }}
             pub fnc main(): int {{ {body} }}"
        ));
        let found = compile(&source).expect_err(body);
        assert!(found.contains(expected), "{body}: {found}");
    }
    for (declaration, expected) in [
        (
            "fnc bad(Source s): int { return s.next(); }",
            "readonly loan",
        ),
        (
            "fnc bad(mut Source s): int { return pull_both(borrow! s); } fnc pull_both(mut Both b): int { return b.next(); }",
            "does not implement",
        ),
        (
            "define interface A extends B as end define interface B extends A as end",
            "cannot extend itself",
        ),
        (
            "define interface A extends Other as end",
            "extends requires an interface",
        ),
        (
            "define interface A extends Source, Source as end",
            "duplicate parent",
        ),
        (
            "define interface A extends Source as next(): int; end",
            "two different signatures",
        ),
        (
            "define class Half implements Both as pub left(): int { return 1; } pub id(): int { return 1; } end",
            "missing interface implementation next",
        ),
    ] {
        let source = with(&format!(
            "{declaration} pub fnc main(): int {{ return 0; }}"
        ));
        let found = compile(&source).expect_err(declaration);
        assert!(found.contains(expected), "{declaration}: {found}");
    }
}
