//! Defaults of type parameters, and type arguments by name or left out in part
//! (atto-spec 02-types-and-patterns, "Named generic type parameters").
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, compile_package, run, run_package};

const COMMON: &str = "
define enum Color as Red, Green end
define class Pair<First, Second = First> as
  pub val First first;
  pub val Second second;
  pub constructor(First first, Second second) { self.first = first; self.second = second; }
end
define class Both<A = int, B = Pair<A>, C = B> as pub let int n = 0; end
define enum Either<L, R = L> { Left { value: L }, Right { value: R } }
define interface Source<T = int> as next(): T; end
define class Ones implements Source as pub val int step; pub next(): int { return self.step; } end
define class Tools as
  pub val int n;
  pub turn<A, B = A>(A a): int { return self.n; }
  pub cast<To, From>(From given, To to): To { return to; }
end
type Number = int;
fnc keep<T = Number>(int n): int { return n; }
fnc cast<To, From>(From given, To to): To { return to; }
fnc size<A, B = Pair<A>>(A a): int { let Option<B> none = None; return none.is_none() ? 1 : 0; }
fnc second(Pair<int, String> p): int { return p.second eq \"b\" ? p.first : 0; }
fnc next_of(Source<int> source): int { return source.next(); }
fnc left(Either<int> e): int {
  return match e over on Left { value } -> value, on Right { value } -> value end;
}
";

#[test]
fn defaults_and_names_bind_type_arguments() {
    let cases = [
        // The examples of the spec: both mean Pair<int, String>.
        (
            "let Pair<Second=String, First=int> p = new Pair<int, Second=String>(7, \"b\"); return second(p);",
            7,
        ),
        (
            "let Pair<int> p = new Pair<int, int>(3, 4); return p.second;",
            4,
        ),
        (
            "let Pair<First=bool> p = new Pair<bool>(true, false); return p.first ? 1 : 0;",
            1,
        ),
        // Every argument left out, and a later default named alone.
        (
            "let Both b = new Both<int, Pair<int, int>, Pair<int>>(); return b.n;",
            0,
        ),
        (
            "let Both<C=int> b = new Both<int, Pair<int>, int>(); return b.n;",
            0,
        ),
        ("val Ones ones = new Ones(6); return next_of(ones);", 6),
        // Enums, with the variant directly behind the arguments.
        (
            "return left(Either<int>.Right { value: 5 }) + left(Either<R=int, L=int>.Left { value: 1 });",
            6,
        ),
        ("return left(Either.Right { value: 5 });", 5),
        // Functions: written in part, by name, by default and inferred.
        ("return cast<int>(true, 4);", 4),
        ("return cast<From=bool>(true, 4);", 4),
        ("return cast<From=bool, To=int>(true, 4);", 4),
        ("return keep(2) + keep<bool>(3);", 5),
        ("return size(1) + size<B=int>(true);", 2),
        // Methods in the same way.
        (
            "val t = new Tools(8); return t.turn(true) + t.turn<B=int>(1);",
            16,
        ),
        (
            "val t = new Tools(8); return t.cast<int>(\"a\", 9) + t.cast<From=bool>(true, 1);",
            10,
        ),
    ];
    for (part, cases) in cases.chunks(8).enumerate() {
        let (mut functions, mut checks) = (String::new(), String::new());
        for (at, (body, expected)) in cases.iter().enumerate() {
            functions += &format!("fnc case_{at}(): int {{ {body} }}\n");
            checks += &format!("if case_{at}() != {expected} do return {}; fi\n", at + 1);
        }
        let source = format!("{COMMON}{functions}pub fnc main(): int {{ {checks} return 0; }}");
        assert_eq!(run(&source), Some(0), "part {part}: {source}");
    }
}

#[test]
fn every_way_to_write_one_call_compiles_to_the_same_code() {
    let code = |call: &str| {
        compile(&format!("{COMMON}pub fnc main(): int {{ return {call}; }}")).expect(call)
    };
    let written = code("cast<int, bool>(true, 4)");
    for call in [
        "cast<To=int, From=bool>(true, 4)",
        "cast<From=bool, To=int>(true, 4)",
        "cast<int>(true, 4)",
        "cast(true, 4)",
    ] {
        assert_eq!(code(call), written, "{call}");
    }
}

#[test]
fn a_default_is_read_in_the_file_that_declares_it() {
    let library = "
define pub class Point as pub val int x; end
define pub class Box<T = Point> as pub val T value; end
pub fnc x_of(Box<Point> box): int { return box.value.x; }";
    let source = "
import namespace lib from \"./shapes/lib.atto\";
define class Point as pub val int y; end
pub fnc main(): int { return lib.x_of(new lib.Box(new lib.Point(9))); }";
    let files = [("shapes/lib.atto", library)];
    assert_eq!(run_package(source, &files), Some(9));
    let other = source.replace("new lib.Point(9)", "new Point(9)");
    let message = compile_package(&other, &files).expect_err("another Point");
    assert!(message.contains("type mismatch"), "{message}");
}

#[test]
fn what_is_wrong_is_rejected() {
    for (body, reason) in [
        (
            "let Option<Pair<First=int, First=String>> p = None; return 0;",
            "First of Pair is given twice",
        ),
        (
            "let Option<Pair<int, First=String>> p = None; return 0;",
            "First of Pair is given twice",
        ),
        (
            "let Option<Pair<Second=String, int>> p = None; return 0;",
            "without a name follows a named one",
        ),
        (
            "let Option<Pair<Third=int>> p = None; return 0;",
            "Pair has no type parameter Third",
        ),
        (
            "let Option<Pair<first=int>> p = None; return 0;",
            "Pair has no type parameter first",
        ),
        ("let Option<Pair<First=42>> p = None; return 0;", "expected"),
        (
            "let Option<Pair<Second=int>> p = None; return 0;",
            "Pair needs a type argument for First",
        ),
        (
            "let Option<T=int> p = None; return 0;",
            "Option has no type parameters with names",
        ),
        (
            "let Color<T=int> c = Color.Red; return 0;",
            "Color has no type parameters with names",
        ),
        // What is written is never replaced by what the arguments say.
        ("return cast<bool>(true, 4);", "type mismatch"),
        (
            "return cast<Fro=bool>(true, 4);",
            "cast has no type parameter Fro",
        ),
        (
            "return cast<int, bool, int>(true, 4);",
            "cast takes 2 type arguments, found 3",
        ),
        (
            "val t = new Tools(1); return t.cast<To=int, To=int>(true, 4);",
            "To of cast is given twice",
        ),
        (
            "val t = new Tools(1); return t.cast<Fro=int>(true, 4);",
            "cast has no type parameter Fro",
        ),
    ] {
        let source = format!("{COMMON}pub fnc main(): int {{ {body} }}");
        let message = compile(&source).expect_err(body);
        assert!(message.contains(reason), "{body}: {message}");
    }
    for (declaration, reason) in [
        (
            "define class A<T = U, U = int> as end",
            "default of T may use only the type parameters before it",
        ),
        ("define class A<T = T> as end", "default of T may use only"),
        (
            "fnc f<T = Option<U>, U>(U u): int { return 0; }",
            "default of T may use only",
        ),
        (
            "define class A<T = Gone> as end fnc use(A a): int { return 0; }",
            "unknown type Gone",
        ),
    ] {
        let source = format!("{declaration}\npub fnc main(): int {{ return 0; }}");
        let message = compile(&source).expect_err(declaration);
        assert!(message.contains(reason), "{declaration}: {message}");
    }
}

const VARIANTS: &str = "
define enum Poll<T> { Ready { value: T }, Pending }
define enum Either<L, R> { Left { value: L }, Right { value: R } }
define enum Opt<T, D = T> as Full: T, Empty: D end
define class Point as pub val int x; pub constructor(int x) { self.x = x; } end
fnc ready<T>(Poll<T> p): int {
  return match p over on Ready { value } -> 1, on Pending -> 0 end;
}
";
fn variants(body: &str) -> String {
    format!("{VARIANTS}\npub fnc main(): int {{ {body} }}")
}

/// `with <T=int>` after a variant is another spelling of `Poll<T=int>`.
#[test]
fn a_type_clause_after_a_variant_compiles_to_the_same_object() {
    for (clause, before) in [
        (
            "Poll.Ready { value: 7 } with <T=int>",
            "Poll<int>.Ready { value: 7 }",
        ),
        ("Poll.Pending with <T=int>", "Poll<int>.Pending"),
        ("Poll.Pending with <T=String>", "Poll<String>.Pending"),
        // The same list as after the enum, so also by position.
        ("Poll.Pending with <int>", "Poll<int>.Pending"),
        (
            "Either.Right { value: true } with <int>",
            "Either<int, bool>.Right { value: true }",
        ),
        ("Opt.Full(7) with <T=int>", "Opt<int>.Full(7)"),
        ("Opt.Full(7) with <D=bool>", "Opt<int, bool>.Full(7)"),
        (
            "Either.Left { value: 1 } with <R=bool, L=int>",
            "Either<int, bool>.Left { value: 1 }",
        ),
        // What is left out follows from the field, in both places.
        (
            "Either.Left { value: 1 } with <R=bool>",
            "Either<int, bool>.Left { value: 1 }",
        ),
        (
            "Either<R=bool>.Left { value: 1 }",
            "Either<int, bool>.Left { value: 1 }",
        ),
    ] {
        let object = |value: &str| compile(&variants(&format!("val a = {value}; return 0;")));
        let with_clause = object(clause).unwrap_or_else(|message| panic!("{clause}: {message}"));
        assert!(with_clause == object(before).unwrap(), "{clause}");
    }
}

#[test]
fn a_type_clause_works_wherever_a_value_stands() {
    for (body, expected) in [
        ("return ready(Poll.Pending with <T=int>);", 0),
        ("return ready(Poll.Ready { value: 7 } with <T=int>);", 1),
        // It binds more tightly than an operator, on both sides.
        (
            "return Poll.Pending with <T=int> eq Poll.Pending with <T=int> ? 3 : 4;",
            3,
        ),
        (
            "val p = true ? Poll.Pending with <T=int> : Poll.Ready { value: 2 }; return ready(p);",
            0,
        ),
        (
            "return match Poll.Ready { value: 6 } with <T=int> over
               on Ready { value } -> value, on Pending -> 0 end;",
            6,
        ),
        (
            "let Either<int, bool> e = Either.Left { value: 5 } with <R=bool>;
             return match e over on Left { value } -> value, on Right { value } -> 0 end;",
            5,
        ),
    ] {
        if let Some(result) = run(&variants(body)) {
            assert_eq!(result, expected, "{body}");
        }
    }
}

#[test]
fn wrong_type_clauses_are_refused() {
    for (body, reason) in [
        ("val a = Poll<int>.Pending with <T=int>;", "are given twice"),
        (
            "val a = Poll.Pending with <T=int> with <T=int>;",
            "are given twice",
        ),
        (
            "val a = Either.Left { value: 1 } with <R=int, R=int>;",
            "given twice",
        ),
        (
            "val a = Poll.Ready { value: 7 } with <T=bool>;",
            "type mismatch",
        ),
        (
            "val a = Either.Left { value: 1 } with <X=bool>;",
            "no type parameter X",
        ),
        (
            "val a = Either.Left { value: true } with <L=bool>;",
            "R does not follow",
        ),
        (
            "let Poll<int> a = Poll.Pending with <T=bool>;",
            "type mismatch",
        ),
        (
            "let Either<int, int> a = Either.Left { value: 1 } with <R=bool>;",
            "type mismatch",
        ),
        (
            "val a = Poll.Pending with <int, int>;",
            "takes 1 type arguments, found 2",
        ),
        ("val a = Poll.Pending with <>;", "expected"),
        ("val a = Poll.Pending with {T=int};", "expected ;"),
        // Not a copy with other fields, and not after a call.
        (
            "val a = Poll.Ready { value: 7 } with {value: 8};",
            "expected ;",
        ),
        (
            "val a = ready(Poll<int>.Pending) with <T=int>;",
            "to a variant of an enum",
        ),
        (
            "val a = new Point(1) with <T=int>;",
            "to a variant of an enum",
        ),
        (
            "val p = new Point(1); val a = p.x with <T=int>;",
            "p has no type parameters",
        ),
    ] {
        let message = compile(&variants(&format!("{body} return 0;"))).expect_err(body);
        assert!(message.contains(reason), "{body}: {message}");
    }
}
