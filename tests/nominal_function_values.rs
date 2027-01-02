//! Function values (atto-spec decision 2026-12-31-function-types-and-async): a
//! lambda or a named function as a local, a parameter or a result.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};
use std::{fs, process::Command};

fn main_returns(body: &str, expected: i64) {
    let source = format!("pub fnc main(): int {{ {body} }}");
    assert_eq!(run(&source), Some(expected), "{source}");
}

#[test]
fn whole_programs_give_their_answer() {
    for source in [
        include_str!("fixtures/nominal-functions/values.atto"),
        include_str!("fixtures/nominal-functions/errors.atto"),
        include_str!("fixtures/nominal-functions/arrays.atto"),
        include_str!("fixtures/nominal-functions/stored.atto"),
    ] {
        assert_eq!(run(source), Some(42), "{source}");
    }
}

#[test]
fn every_spelling_of_a_function_type_is_the_same_type() {
    for ty in [
        "fnc(int, int) => int",
        "(int, int) => int",
        "(int, int) -> int",
        "(int, int). => int",
        "(int, int). -> int",
        "|int, int|. => int",
        "|int, int|. -> int",
        "Fnc<int, (int, int)>",
    ] {
        let source = format!(
            "fnc two((fnc(int, int) => int) f): int {{ return f(20, 1); }}
             pub fnc main(): int {{ val {ty} f = |a, b| -> a * 2 + b; return two(f); }}"
        );
        assert_eq!(run(&source), Some(41), "{ty}");
    }
}

/// A bar starts a lambda, and between two ints it is the bitwise or.
#[test]
fn a_lambda_can_use_the_bitwise_or() {
    let source = "fnc apply(Fnc<int, (int)> f, int x): int { return f(x); }
pub fnc main(): int { return apply(|x| -> x | 8, 2) * 100 + apply(|int x| -> { return 1 | x; }, 4 | 2); }";
    assert_eq!(run(source), Some(1007));
}

#[test]
fn a_capture_keeps_the_value_from_when_the_lambda_was_made() {
    main_returns(
        "let int sum = 0;
         for (let int i = 0; i < 4; i++) { val int k = i * 10; val f = |int x| -> x + k; set sum <- sum + f(1); }
         return sum;",
        64,
    );
}

#[test]
fn generic_functions_and_interface_methods_take_and_return_function_values() {
    let source = "
        fnc id<T>(rebind T x): T { return take! x; }
        fnc apply<T>(T x, (fnc(T) => T) f): T { return f(x); }
        define interface Maker as make(int x): (fnc(int) => int); end
        define class Adder implements Maker as
          pub constructor() {}
          pub make(int x): (fnc(int) => int) { return |y| -> x + y; }
        end
        fnc use_maker(Maker m): int { return m.make(20)(2); }
        pub fnc main(): int {
          val fnc(int) => int f = |x| -> x + 1;
          val g = id<(int) => int>(take! f);
          val a = new Adder();
          return apply<int>(g(18), |x| -> x + 1) + use_maker(a);
        }";
    assert_eq!(run(source), Some(42));
}

#[test]
fn a_kept_function_is_given_away() {
    let program = |argument: &str| {
        format!(
            "fnc seven(int x): int {{ return x + 7; }}
             fnc keep(rebind (fnc(int) => int) f): (fnc(int) => int) {{ return take! f; }}
             pub fnc main(): int {{
               val (fnc(int) => int) local = |x| -> x + 7;
               val kept = keep({argument});
               return kept(35);
             }}"
        )
    };
    // A new lambda and a declared function belong to nobody yet.
    for argument in ["|x| -> x + 7", "seven", "take! local"] {
        assert_eq!(run(&program(argument)), Some(42), "{argument}");
    }
    let error = compile(&program("local")).unwrap_err();
    assert!(error.contains("pass it with take!"), "{error}");
}

/// A function value never changes, so a function may return one that it only borrows.
/// The lender keeps its own, and both names may be called.
#[test]
fn an_owned_function_can_be_returned() {
    for ty in [
        "fnc(int, int) => int",
        "fnc(int, int) -> int",
        "(int, int) => int",
        "(int, int) -> int",
        "(int, int). => int",
        "(int, int). -> int",
        "|int, int|. => int",
        "|int, int|. -> int",
        "Fnc<int, (int, int)>",
        "Fnc<int, .(int, int)>",
        "Fnc<int, (|int, int|)>",
    ] {
        let source = format!(
            "fnc add(int a, int b): int {{ return a * 10 + b; }}
             fnc keep(rebind ({ty}) f): fnc(int, int) => int {{ return f; }}
             fnc pick(bool first, rebind ({ty}) f, rebind ({ty}) g): fnc(int, int) => int {{
               if first do return f; fi
               return g;
             }}
             pub fnc main(): int {{
               val int k = 2;
               val {ty} f = keep(add);
               val {ty} g = |a, b| -> a * k + b;
               if f(1, 2) != 12 || g(20, 1) != 41 do return 0; fi
               val {ty} h = pick(false, take! f, take! g);
               if pick(true, add, |a, b| -> 0)(1, 2) != 12 do return 0; fi
               return h(20, 2);
             }}"
        );
        assert_eq!(run(&source), Some(42), "{ty}");
    }
}

#[test]
fn an_arm_owns_a_payload_of_plain_values() {
    let source = "
        fnc inner(rebind Option<int> o): int { return match o over on Some(v) -> v, on None -> 0, end; }
        fnc outer(Option<Option<int>> o): int {
          match o over on Some(i) -> { return inner(take! i); } on None -> { return 1; } end
        }
        pub fnc main(): int { return outer(Some(Some(42))); }";
    assert_eq!(run(source), Some(42));
}

#[test]
fn programs_outside_the_profile_are_refused() {
    let f = "val fnc(int) => int f =";
    let id = "|x| -> x;";
    for (name, before, body, expected) in [
        (
            "another result",
            "fnc yes(int x): bool { return true; }",
            format!("{f} yes; return f(1);"),
            "do not match the function type",
        ),
        (
            "another parameter",
            "",
            format!("{f} |bool b| -> 1; return f(1);"),
            "parameter b has another type",
        ),
        (
            "another count",
            "fnc two(int a, int b): int { return a; }",
            format!("{f} two; return f(1);"),
            "does not take 1 parameters",
        ),
        (
            "a wrong body",
            "",
            format!("{f} |x| -> x > 1; return f(1);"),
            "mismatch",
        ),
        (
            "a wrong argument",
            "",
            format!("{f} {id} return f(true);"),
            "mismatch",
        ),
        (
            "too many arguments",
            "",
            format!("{f} {id} return f(1, 2);"),
            "call arity mismatch",
        ),
        (
            "no known types",
            "",
            "val f = |x, y| -> x; return 1;".into(),
            "E_FUNCTION_TYPE",
        ),
        (
            "a moved value",
            "fnc eat(rebind (fnc(int) => int) f): int { return f(1); }",
            format!("{f} {id} val a = eat(take! f); return f(1);"),
            "E_MOVED",
        ),
        (
            "a channel",
            "",
            "val c = Channel<fnc(int) => int>.bounded(1); return 1;".into(),
            "E_FUNCTION_TYPE",
        ),
        ("a number", "", format!("{f} 7; return f(1);"), "mismatch"),
        (
            "arithmetic",
            "",
            format!("{f} {id} return f + 1;"),
            "binary operand",
        ),
        (
            "itself",
            "",
            format!("{f} |x| -> f(x); return 1;"),
            "unknown function or arity f",
        ),
        (
            "a missing return",
            "",
            format!("{f} |x| -> {{ if x > 1 do return 1; fi }}; return f(1);"),
            "missing return",
        ),
        (
            "a tuple result",
            "fnc bad(): (int, int) -> int { return 1; }",
            "return 1;".into(),
            "expected ;",
        ),
        (
            "a Future",
            "susp fnc make(): (fnc(int) => int) { return |x| -> x; } susp fnc use_it(): int { val f = await make(); return f(1); }",
            "return 1;".into(),
            "E_FUNCTION_TYPE",
        ),
        (
            "a suspending function",
            "susp fnc s(int x): int { return x; }",
            format!("{f} s; return f(1);"),
            "may wait",
        ),
    ] {
        let source = format!("{before}\npub fnc main(): int {{ {body} }}");
        let error = compile(&source).expect_err(name);
        assert!(error.contains(expected), "{name}: {error}");
        assert!(!error.contains("panicked"), "{name}: {error}");
    }
}

/// The refusals in atto-spec decisions 2027-01-01-stored-function-values and
/// 2027-01-01-objects-in-lambdas.
#[test]
fn a_function_value_has_one_owner() {
    let button = "define class Button as
      pub let (fnc(int) => int) on_press;
      pub constructor(rebind (fnc(int) => int) on_press) { self.on_press = take! on_press; }
      pub fnc swap(rebind (fnc(int) => int) other): int { self.on_press = take! other; return 1; }
    end
    define class Shelf as pub let int n; pub constructor(int n) { self.n = n; } pub fnc grow(): void { self.n = self.n + 1; } end
    fnc keep(rebind Shelf shelf): int { return shelf.n; }";
    let f = "val fnc(int) => int f = |x| -> x;";
    let mut wrong = Vec::new();
    let shelf = "val shelf = new Shelf(1);";
    for (name, before, body, expected) in [
        (
            "a name after it moved into a field",
            "",
            format!("{f} val b = new Button(take! f); return f(1);"),
            "E_MOVED",
        ),
        (
            "a name given without take!",
            "",
            format!("{f} val b = new Button(f); return b.on_press(1);"),
            "pass it with take!",
        ),
        (
            "a lent function that is stored",
            "fnc store((fnc(int) => int) f): Button { return new Button(f); }",
            "return 1;".into(),
            "pass it with take!",
        ),
        (
            "a lent function that is returned",
            "fnc same((fnc(int) => int) f): (fnc(int) => int) { return f; }",
            "return 1;".into(),
            "E_BORROW",
        ),
        (
            "a lent function in a lambda that is returned",
            "fnc more((fnc(int) => int) f): (fnc(int) => int) { return |x| -> f(x); }",
            "return 1;".into(),
            "E_CAPTURE: f is only lent here",
        ),
        (
            "a second name that is stored",
            "",
            format!("{f} val g = f; val b = new Button(take! g); return f(1);"),
            "E_BORROW",
        ),
        (
            "a method and a field with one name",
            "define class Two as val (fnc() => int) f; pub constructor() { self.f = || -> 1; } pub fnc f(): int { return 2; } end",
            "return 1;".into(),
            "both a method and a function field named f",
        ),
        (
            "an object after it moved into a lambda",
            "",
            format!("{shelf} val g = |int x| -> x + shelf.n; return shelf.n + g(1);"),
            "E_MOVED",
        ),
        (
            "an object that is only lent",
            "fnc wrong(Shelf shelf): fnc(int) => int { return |int x| -> x + shelf.n; }",
            "return 1;".into(),
            "E_CAPTURE: shelf is only lent here",
        ),
        (
            "giving away a captured object",
            "",
            format!("{shelf} val g = |int x| -> x + keep(take! shelf); return g(1);"),
            "E_BORROW",
        ),
        (
            "returning a captured object",
            "",
            format!("{shelf} val g = || : Shelf -> shelf; return 1;"),
            "E_BORROW",
        ),
        (
            "changing a captured object",
            "",
            "let mut shelf = new Shelf(1); val g = |int x| : int -> { shelf.grow(); return x; }; return g(1);".into(),
            "E_BORROW",
        ),
        (
            "setting an outer variable that is not `let`",
            "",
            "val int n = 1; val g = |int x| : int -> { set n <- x; return n; }; return g(1);".into(),
            "E_CAPTURE: a function value cannot set n",
        ),
        (
            "replacing a function while it is called",
            "",
            "let mut b = new Button(|x| -> x); return b.on_press(b.swap(|x| -> x + 1));".into(),
            "E_BORROW",
        ),
        (
            "moving the owner while its function is called",
            "fnc end_it(rebind Button b): int { val c = take! b; return 1; }",
            "val b = new Button(|x| -> x); return b.on_press(end_it(take! b));".into(),
            "E_BORROW",
        ),
        (
            "equality",
            "",
            format!("{f} val g = f == f; return 1;"),
            "invalid operator ==",
        ),
        (
            "a union",
            "fnc u(int | (fnc(int) => int) v): int { return 1; }",
            "return 1;".into(),
            "E_FUNCTION_TYPE",
        ),
        (
            "a frozen object",
            "fnc s(Shared<Button> b): int { return 1; }",
            "return 1;".into(),
            "Shared",
        ),
        (
            "a channel of an object with a function",
            "",
            "val c = Channel<Button>.bounded(1); return 1;".into(),
            "Sendable",
        ),
        (
            "a task that gives an Option with a function",
            "susp fnc t(): int { val x = task<Option<fnc(int) => int>> { return Some(|int n| -> n); }; return 1; }",
            "return 1;".into(),
            "Sendable",
        ),
        (
            "a task that uses an object with a function",
            "susp fnc t(): int { val b = new Button(|int n| -> n + 2); val x = task<int> { return b.on_press(40); }; return await x; }",
            "return 1;".into(),
            "E_",
        ),
        (
            "actor state with a function inside",
            "define actor Worker as state { let Option<fnc(int) => int> f = None; } receive(ActorMail<int> mail): void { } end",
            "return 1;".into(),
            "E_",
        ),
        (
            "a message with a function inside",
            "define class Job as pub val (fnc(int) => int) f; pub constructor() { self.f = |x| -> x; } end
             define actor Worker as receive(ActorMail<Job> mail): void { } end",
            "return 1;".into(),
            "Sendable",
        ),
    ] {
        let source = format!("{button}\n{before}\npub fnc main(): int {{ {body} }}");
        match compile(&source) {
            Ok(_) => wrong.push(format!("{name}: accepted")),
            Err(error) if !error.contains(expected) || error.contains("panicked") => {
                wrong.push(format!("{name}: {error}"));
            }
            Err(_) => {}
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A stored row can lend its fields and its methods to a function value, but not
/// itself, as with a call through an interface.
#[test]
fn stored_rows_work_with_function_values() {
    let class = "define inverted class Particle as
      pub let int x;
      pub constructor(int x) { self.x = x; }
      pub shift((fnc(int) => int) f): int { return f(self.x); }
    end";
    let rows = "const mut ps = new InvertedArray<Particle>(); ps.push(new Particle(20)); ps.push(new Particle(1));";
    let source = format!(
        "{class} pub fnc main(): int {{ {rows}
           val (fnc(int) => int) f = |n| -> n * 2;
           let int sum = 0;
           for (const p of ps) {{ set sum <- sum + f(p.x); }}
           return sum - ps[1].shift(f) + ps[1].shift(|n| -> n + 1);
         }}"
    );
    assert_eq!(run(&source), Some(42));
    let source = format!(
        "{class} fnc first((fnc(Particle) => int) f): int {{ {rows} return f(ps[0]); }}
         pub fnc main(): int {{ return first(|p| -> p.x); }}"
    );
    let error = compile(&source).expect_err(&source);
    assert!(error.contains("E_INVERTED_ESCAPE"), "{error}");
}

/// Coverage and index facts know no lambdas yet, and say so. A program that only
/// passes named functions has both.
#[test]
fn coverage_and_index_refuse_a_lambda_and_take_a_named_function() {
    let directory = std::env::temp_dir().join(format!("atto-fnvalues-{}", std::process::id()));
    fs::create_dir(&directory).unwrap();
    let call = "fnc call((fnc(int) => bool) f): int { if f(3) { return 1; } return 0; }";
    let named = "fnc odd(int n): bool { return n == 3; }";
    let mut results = Vec::new();
    for (name, main) in [("lambda", "|n| -> n == 3"), ("named", "odd")] {
        let source = format!("{call}\n{named}\npub fnc main(): int {{ return call({main}); }}\n");
        let file = format!("{name}.atto");
        fs::write(directory.join(&file), source).unwrap();
        for args in [
            vec!["--index-nominal-facts-v1", &file, &file],
            vec!["emit-coverage-nominal-object-v1", &file, &file, name],
        ] {
            let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
                .current_dir(&directory)
                .args(args)
                .output()
                .unwrap();
            results.push((
                out.status.success(),
                String::from_utf8_lossy(&out.stdout).into_owned(),
                String::from_utf8_lossy(&out.stderr).into_owned(),
            ));
        }
    }
    fs::remove_dir_all(&directory).unwrap();
    for (success, output, error) in &results[..2] {
        assert!(
            !success && output.is_empty() && error.contains("a lambda"),
            "{error}"
        );
    }
    assert!(
        results[2].0 && results[3].0,
        "{}{}",
        results[2].2,
        results[3].2
    );
    assert!(
        results[2].1.contains(r#""type":"fnc(int)=>bool""#),
        "{}",
        results[2].1
    );
}

#[test]
fn a_second_name_borrows_a_function() {
    let source = "
        fnc keep(rebind (fnc(int) => int) f): (fnc(int) => int) { return take! f; }
        fnc both((fnc(int) => int) f): int { val g = f; val h = g; return g(1) + h(2) + f(3); }
        pub fnc main(): int {
          val int k = 10;
          val (fnc(int) => int) a = |int x| -> x + k;
          val b = a;
          val first = b(1) + both(b);
          val c = keep(take! a);
          return first + c(1);
        }";
    assert_eq!(run(source), Some(11 + 36 + 11));
}

/// The suite stored-function-values-v1 of atto-platform-conformance, without its
/// `print("ran")`, which the small host here does not have.
#[test]
fn the_conformance_programs_give_their_answer() {
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/stored-function-values-v1"
    );
    let mut counts = [0, 0];
    for file in fs::read_dir(folder).unwrap() {
        let path = file.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        let source = fs::read_to_string(&path).unwrap();
        let source = source.replace("print(\"ran\");", "");
        let refused = name.starts_with("reject-");
        counts[usize::from(refused)] += 1;
        if refused {
            let error = compile(&source).expect_err(name);
            assert!(!error.contains("panicked"), "{name}: {error}");
            println!("{name}: {error}");
        } else {
            assert_eq!(run(&source), Some(42), "{name}");
        }
    }
    assert_eq!(counts, [6, 10]);
}
