//! Generic enums: one concrete copy per set of type arguments, with the
//! arguments written, expected or read off the fields (atto-spec
//! 02-types-and-patterns and generic-callables-v1).
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, compile_package, run, run_package};

const COMMON: &str = "
define enum Color as Red, Green end
define enum Poll<T> as
  Ready { value: T }
  Pending
end
define enum Either<L, R> { Left { value: L }, Right { value: R } }
define enum Count<T> as Some: T, None end
define enum Step<T> { Go { next: Poll<T>, by: T }, Halt }
define enum Key<K: Eq> { Of { key: K }, Any }
define enum Tag<T> { A, B }
define enum Mark<K: Eq> { On, Off }
define class Box<T> as
  pub val T value;
  pub constructor(T value) { self.value = value; }
end
fnc or_else<T>(Poll<T> poll, T other): T {
  return match poll over on Ready { value } -> value, on Pending -> other end;
}
fnc ready<T>(T value): Poll<T> { return Poll.Ready { value: value }; }
fnc pending<T>(): Poll<T> { return Poll.Pending; }
fnc swap<L, R>(Either<L, R> it): Either<R, L> {
  return match<Either<R, L>> it over
    on Left { value } -> Either.Right { value: value },
    on Right { value } -> Either.Left { value: value }
  end;
}
fnc number(Poll<int> poll): int { return or_else(poll, 0); }
fnc same<T: Eq>(T a, T b): bool { return a eq b; }
";
fn program(body: &str) -> String {
    format!("{COMMON}\npub fnc main(): int {{ {body} }}")
}

#[test]
fn generic_enums_are_made_matched_and_compared() {
    let cases = [
        // Type arguments that are written.
        ("return number(Poll<int>.Ready { value: 7 });", 7),
        ("return number(Poll<int>.Pending);", 0),
        (
            "return or_else(Poll<String>.Ready { value: \"a\" }, \"b\") eq \"a\" ? 1 : 0;",
            1,
        ),
        // From the type that is expected.
        ("let Poll<int> p = Poll.Pending; return or_else(p, 3);", 3),
        (
            "let Poll<bool> p = Poll.Ready { value: true }; return or_else(p, false) ? 4 : 0;",
            4,
        ),
        ("return number(Poll.Ready { value: 5 });", 5),
        (
            "return number(1 > 2 ? Poll.Pending : Poll.Ready { value: 6 });",
            6,
        ),
        // From the fields.
        ("val p = Poll.Ready { value: 8 }; return number(p);", 8),
        ("return or_else(Poll.Ready { value: 2 }, 9);", 2),
        ("return or_else(Poll.Pending, 9);", 9),
        (
            "return or_else(ready(ready(4)), Poll.Pending) eq Poll<int>.Ready { value: 4 } ? 1 : 0;",
            1,
        ),
        ("return or_else(pending<int>(), 2);", 2),
        // Two parameters change places.
        (
            "let Either<int, bool> e = Either.Left { value: 3 };
             return match swap(e) over on Left { value } -> 0, on Right { value } -> value end;",
            3,
        ),
        // One unnamed payload, and variants named like those of Option.
        (
            "val c = Count.Some(6); return match c over on Some(n) -> n, on None -> 0 end;",
            6,
        ),
        // An enum inside an enum, in one unnamed step and two.
        (
            "val s = Step.Go { next: Poll.Pending, by: 2 };
             return match s over on Go { next, by } -> or_else(next, by + 1), on Halt -> 0 end;",
            3,
        ),
        // Other declared types as arguments, and the enum as an argument.
        (
            "let Poll<Color> p = Poll.Ready { value: Color.Green };
             return or_else(p, Color.Red) eq Color.Green ? 1 : 0;",
            1,
        ),
        (
            "val b = new Box<Poll<int>>(Poll.Ready { value: 5 }); return number(b.value);",
            5,
        ),
        (
            "let Option<Poll<int>> o = Some(Poll.Ready { value: 5 }); return match o over on Some(p) -> number(p), on None -> 0 end;",
            5,
        ),
        // A pattern may name the enum, and bind the whole variant.
        (
            "val p = Poll<int>.Ready { value: 2 };
             return match p over on Poll.Ready as r -> r.value, on Poll.Pending -> 0 end;",
            2,
        ),
        // In a guard, which may not call anything.
        (
            "val p = Poll<int>.Pending;
             return match 1 over on 1 when p eq Poll<int>.Pending -> 1, on _ -> 2 end;",
            1,
        ),
        // Equality, also through a limit.
        (
            "return same(Poll<int>.Ready { value: 1 }, Poll<int>.Ready { value: 1 }) ? 1 : 0;",
            1,
        ),
        (
            "return Poll<int>.Ready { value: 1 } eq Poll<int>.Pending ? 1 : 0;",
            0,
        ),
        (
            "val k = Key.Of { key: \"a\" }; return k eq Key<String>.Any ? 0 : 1;",
            1,
        ),
        (
            "let Tag<int> t = Tag.B; return match t over on A -> 0, on B -> 1 end;",
            1,
        ),
        // A local of the same name wins, as it does over any other type.
        ("val Box<int> Poll = new Box<int>(4); return Poll.value;", 4),
    ];
    // Programs of eight cases, because the test runtime is small. Each answers
    // with the number of the first wrong case.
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
fn unwritten_type_arguments_compile_to_the_same_code() {
    let code = |value: &str| compile(&program(&format!("return number({value});"))).expect(value);
    assert_eq!(
        code("Poll.Ready { value: 5 }"),
        code("Poll<int>.Ready { value: 5 }")
    );
    assert_eq!(code("Poll.Pending"), code("Poll<int>.Pending"));
}

#[test]
fn a_comparison_is_still_a_comparison() {
    assert_eq!(
        run(&program("val a = 1; val b = 2; return a < b ? 1 : 0;")),
        Some(1)
    );
}

#[test]
fn a_type_argument_means_the_same_in_every_file() {
    let library = "
define pub enum Color as Red, Green end
define pub enum Poll<T> { Ready { value: T }, Pending }
define pub enum Outer<T> { Wrap { inner: Poll<T> } }
define enum Hidden<T> { Only { value: T } }
pub fnc green(): Poll<Color> { return Poll.Ready { value: Color.Green }; }
pub fnc is_green(Poll<Color> p): bool { return p eq green(); }";
    let main = |body: &str| {
        format!(
            "import namespace lib from \"./shapes/lib.atto\";
define enum Color as Blue, Green end
pub fnc main(): int {{ {body} }}"
        )
    };
    for body in [
        "return lib.is_green(lib.Poll.Ready { value: lib.Color.Green }) ? 1 : 0;",
        "return lib.is_green(lib.Poll<lib.Color>.Ready { value: lib.Color.Green }) ? 1 : 0;",
        "let lib.Poll<Color> p = lib.Poll.Ready { value: Color.Green };
         return match p over on lib.Poll.Ready { value } -> value eq Color.Green ? 1 : 0, on Pending -> 0 end;",
        "val o = lib.Outer.Wrap { inner: lib.Poll.Ready { value: 1 } };
         return match o over on Wrap { inner } -> (match inner over on Ready { value } -> value, on Pending -> 0 end) end;",
    ] {
        let source = main(body);
        assert_eq!(
            run_package(&source, &[("shapes/lib.atto", library)]),
            Some(1),
            "{body}"
        );
    }
    for (body, reason) in [
        // The two files declare different colors.
        (
            "return lib.is_green(lib.Poll<Color>.Ready { value: Color.Green }) ? 1 : 0;",
            "type mismatch",
        ),
        (
            "val h = lib.Hidden.Only { value: 1 }; return 0;",
            "private enum Hidden",
        ),
        (
            "val h = lib.Hidden<int>.Only { value: 1 }; return 0;",
            "private enum Hidden",
        ),
    ] {
        let source = main(body);
        let message = compile_package(&source, &[("shapes/lib.atto", library)]).expect_err(body);
        assert!(message.contains(reason), "{body}: {message}");
    }
}

#[test]
fn what_is_wrong_is_rejected() {
    for (body, reason) in [
        (
            "val p = Poll.Pending; return 0;",
            "T does not follow from the expected type or the fields",
        ),
        (
            "val e = Either.Left { value: 1 }; return 0;",
            "R does not follow",
        ),
        (
            "let Poll<int> p = Poll.Ready { value: \"a\" }; return 0;",
            "type mismatch",
        ),
        (
            "let Poll<int> p = Poll<bool>.Pending; return 0;",
            "type mismatch",
        ),
        (
            "let Poll<int> p = Poll<int, int>.Pending; return 0;",
            "takes 1 type arguments, found 2",
        ),
        (
            "let Poll p = Poll.Pending; return 0;",
            "Poll needs a type argument for T",
        ),
        ("let Color<int> c = Color.Red; return 0;", "generic type"),
        ("val p = Poll.Gone; return 0;", "unknown enum variant Gone"),
        (
            "val p = Poll<int>.Gone; return 0;",
            "unknown enum variant Gone",
        ),
        (
            "val p = Poll.Ready { other: 1 }; return 0;",
            "E_TYPE: enum variant Ready field",
        ),
        ("let Poll<int> p = Poll.Ready; return 0;", "field count"),
        ("val k = Mark<Box<int>>.On; return 0;", "E_EQUALITY"),
        (
            "return match Poll<int>.Pending over on Ready { value } -> value end;",
            "E_EXHAUSTIVE",
        ),
        (
            "return match Poll<int>.Pending over on Tag.A -> 1, on _ -> 0 end;",
            "pattern names another enum",
        ),
        (
            "let Poll<Future<int>> p = Poll.Pending; return 0;",
            "enum fields are int, double, bool, String, an enum, an object",
        ),
        ("return Poll<int>;", "E_NOMINAL_SOURCE"),
        (
            "return Color<int>.Red eq Color.Red ? 1 : 0;",
            "a generic type is not a value",
        ),
    ] {
        let message = compile(&program(body)).expect_err(body);
        assert!(message.contains(reason), "{body}: {message}");
    }
}

#[test]
fn wrong_declarations_are_rejected() {
    for (declaration, reason) in [
        (
            "define enum Tree<T> { Node { left: Tree<T>, right: Tree<T> } }
          fnc use(Tree<int> t): int { return 0; }",
            "every variant of Tree contains another Tree",
        ),
        (
            "define enum Grow<T> { More { next: Grow<Poll<T>> }, End }
          define enum Poll<T> { Ready { value: T } }
          fnc use(Grow<int> t): int { return 0; }",
            "E_GENERIC_LIMIT",
        ),
        ("define enum Two<T, T> { A }", "duplicate type parameter T"),
        (
            "define enum Poll<T> { A } define enum Poll<U> { B }",
            "E_DUPLICATE: generic enum Poll",
        ),
        (
            "define enum Poll<T> { A } define class Poll as pub val int x; end",
            "E_DUPLICATE",
        ),
        (
            "define class Box<T> as pub val T x; end define enum Box<T> { A }",
            "E_DUPLICATE",
        ),
        (
            "define enum T { A } define enum Poll<T> { B { x: T } }",
            "also a declared type",
        ),
        (
            "define enum Option<T> { Some { value: T } }",
            "E_DUPLICATE: generic enum Option",
        ),
    ] {
        let source = format!("{declaration}\npub fnc main(): int {{ return 0; }}");
        let message = compile(&source).expect_err(declaration);
        assert!(message.contains(reason), "{declaration}: {message}");
    }
}

/// The printable texts in an object that describe an enum.
fn enum_texts(object: &[u8]) -> Vec<String> {
    let texts = object.split(|byte| !(b' '..=b'~').contains(byte));
    let mut texts: Vec<_> = texts
        .map(|text| String::from_utf8(text.to_vec()).unwrap())
        .filter(|text| text.contains("enum Poll"))
        .collect();
    texts.sort();
    texts
}

#[test]
fn an_actor_keeps_its_contract_when_an_import_is_added() {
    let files = [
        (
            "colors/colors.atto",
            "define pub enum Color as Red, Green end",
        ),
        ("extra/extra.atto", "pub fnc one(): int { return 1; }"),
    ];
    let source = "
import namespace colors from \"./colors/colors.atto\";
define enum Poll<T> { Ready { value: T }, Pending }
define actor Keeper receives Poll<colors.Color> as
  state { let Poll<Poll<colors.Color>> last = Poll.Pending; }
  receive(ActorMail<Poll<colors.Color>> mail): void using state.write {
    val next = mail.value;
    self.handle_state(critical-write |s| -> { s.last = Poll.Ready { value: next }; });
    return;
  }
end
pub fnc main(): int {
  val keeper = spawn Keeper();
  keeper.send(Poll.Ready { value: colors.Color.Green });
  return 0;
}";
    let moved = format!("import namespace extra from \"./extra/extra.atto\";{source}");
    let before = enum_texts(&compile_package(source, &files).unwrap());
    let after = enum_texts(&compile_package(&moved, &files).unwrap());
    assert_eq!(before, after);
    assert!(
        before
            .iter()
            .any(|text| text.contains("enum Poll<Poll<Color>>{")),
        "{before:?}"
    );
}

#[test]
fn an_upgrade_block_may_make_a_generic_enum() {
    let program = |block: &str| {
        format!(
            "
define enum Poll<T> {{ Ready {{ value: T }}, Pending }}
define enum Old {{ Done {{ by: int }}, Waiting }}
fnc zero(): int {{ return 0; }}
define actor Keeper receives int as
  state {{ let Poll<int> last = Poll.Pending; }}
  upgrade from (Old was) as |old, s| -> {{ {block} }}
  receive(ActorMail<int> mail): void {{ return; }}
end
pub fnc main(): int {{ val keeper = spawn Keeper(); keeper.send(1); return 0; }}"
        )
    };
    for poll in ["Poll", "Poll<int>"] {
        let block = format!(
            "s.last = match old.was over
               on Done {{ by }} -> {poll}.Ready {{ value: by }}, on Waiting -> {poll}.Pending
             end;"
        );
        compile(&program(&block)).expect(&block);
    }
    let call = "s.last = Poll.Ready { value: zero() }; drop! old.was;";
    let message = compile(&program(call)).expect_err(call);
    assert!(message.contains("E_UPGRADE_MIGRATE_IMPURE"), "{message}");
}

/// Files of one namespace share declarations, and one declaration can be
/// imported under another name. Each name means the same generic enum.
#[test]
fn generic_declarations_are_used_from_other_files() {
    let shared = "
define enum Color as Red, Green end
define enum Poll<T> { Ready { value: T }, Pending }
define enum Nested<T> { One { poll: Poll<T> }, Nothing }
define class Box<T> as
  pub val T item;
  pub constructor(T item) { self.item = item; }
  pub map<U>((fnc(T) => U) change): Box<U> { return new Box<U>(change(self.item)); }
  pub first<U, V = U>(U first, V second): U { return first; }
  pub poll<U>(Poll<U> poll, U other): U {
    return match poll over on Poll.Ready { value } -> value, on Poll.Pending -> other end;
  }
end
fnc or_else<T>(Poll<T> poll, T other): T {
  return match poll over on Ready { value } -> value, on Pending -> other end;
}";
    let files = [("s.atto", shared)];
    let body = "
  let P<int> none = P.Pending;
  val some = P.Ready { value: 7 } with <T=int>;
  val color = P<C>.Ready { value: C.Green };
  val box = new B<int>(3);
  val big = box.map(|n| -> n > 2);
  val nested = N.One { poll: some };
  val inner = match nested over
    on N.One { poll } -> match poll over on P.Ready { value } -> value, on P.Pending -> 0 end,
    on N.Nothing -> 0 end;
  val seen = match color over on P.Ready { value } -> value eq C.Green ? 1 : 2, on P.Pending -> 3 end;
  val last = big.item ? box.first(5, \"a\") : 0;
  return OR(none, 1) * 10000 + box.poll(some, 1) * 1000 + inner * 100 + seen * 10 + last;";
    let named = |names: [&str; 5]| {
        ["P<", "P.", "C.", "<C>", "B<", "N.", "OR("]
            .into_iter()
            .fold(body.to_owned(), |body, mark| {
                let [poll, color, class, nested, function] = names;
                let to = match mark {
                    "P<" => format!("{poll}<"),
                    "P." => format!("{poll}."),
                    "C." => format!("{color}."),
                    "<C>" => format!("<{color}>"),
                    "B<" => format!("{class}<"),
                    "N." => format!("{nested}."),
                    _ => format!("{function}("),
                };
                body.replace(mark, &to)
            })
    };
    let imports = "import enum Poll as Wait from \"./s.atto\";
import enum Color as Paint from \"./s.atto\";
import enum Nested as Deep from \"./s.atto\";
import class Box as Crate from \"./s.atto\";
import fnc or_else as fallback from \"./s.atto\";";
    for (import, names) in [
        ("", ["Poll", "Color", "Box", "Nested", "or_else"]),
        (
            "import namespace s from \"./s.atto\";",
            ["s.Poll", "s.Color", "s.Box", "s.Nested", "s.or_else"],
        ),
        (imports, ["Wait", "Paint", "Crate", "Deep", "fallback"]),
    ] {
        let source = format!("{import}\npub fnc main(): int {{ {} }}", named(names));
        if let Some(result) = run_package(&source, &files) {
            assert_eq!(result, 17715, "{source}");
        }
    }
    let own = "define enum Poll<T> as Mine: T, Other end
pub fnc main(): int { val p = Poll.Mine(4); return match p over on Poll.Mine(n) -> n, on Poll.Other -> 0 end; }";
    if let Some(result) = run_package(own, &files) {
        assert_eq!(result, 4);
    }
    let hidden = [(
        "s.atto",
        "internal define enum Poll<T> { Ready { value: T }, Pending }",
    )];
    let source = "pub fnc main(): int { val p = Poll.Ready { value: 1 }; return 0; }";
    compile_package(source, &hidden).expect_err("an internal enum of another file");
}
