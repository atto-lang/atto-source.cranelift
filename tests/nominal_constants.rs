//! `define const int limit = 5;` in a file or module (atto-spec
//! file-module-const-v1) and its imports (constant-imports-v1).
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, compile_package, run, run_package};
use std::thread;

/// Runs the cases at the same time and compares what `main` returns.
fn check(cases: &[(&str, i64)]) {
    thread::scope(|scope| {
        for (source, expected) in cases {
            scope.spawn(move || assert_eq!(run(source), Some(*expected), "{source}"));
        }
    });
}
/// Compiles programs that must be refused with a message that has `text`.
fn refuse(cases: &[(&str, &str)]) {
    thread::scope(|scope| {
        for (source, text) in cases {
            scope.spawn(move || {
                let message = compile(source).expect_err(source);
                assert!(message.contains(text), "{source}\n{message}");
            });
        }
    });
}

#[test]
fn a_constant_is_computed_by_the_compiler() {
    check(&[
        (
            "define const int flags = 1 <<< 2 | 1; pub fnc main(): int { return flags; }",
            5,
        ),
        (
            "define const bool one = true ^^ false; define const bool none = true xor true; pub fnc main(): int { if one && !none { return 1; } return 0; }",
            1,
        ),
        (
            "define const int five = 5; pub fnc main(): int { return five; }",
            5,
        ),
        (
            "define const int five = 5; define const int ten as five * 2; pub fnc main(): int { return ten; }",
            10,
        ),
        // The order of declarations does not matter.
        (
            "pub fnc main(): int { return b; } define const int b = a + 1; define const int a = 1;",
            2,
        ),
        (
            "define const int low = -5; define const int all = ~0; pub fnc main(): int { return low + all; }",
            -6,
        ),
        (
            "define const int a = 1 <<< 10 ^^ 3; define const int b = a >>> 1 & 511; define const int c = -8 ashr 1; pub fnc main(): int { return a + b + c; }",
            1027 + 1 - 4,
        ),
        (
            "define const double half = 1 / 2; pub fnc main(): int { if half == 0.5 { return 1; } return 0; }",
            1,
        ),
        (
            "define const double x = 2 * 1.5 - 1; pub fnc main(): int { if x == 2.0 { return 1; } return 0; }",
            1,
        ),
        (
            "define const bool on = 3 < 4 && !(1 == 2); pub fnc main(): int { if on { return 1; } return 0; }",
            1,
        ),
        (
            "define const int a = 3; define const int pick = if a > 2 then 7 else 8 fi; pub fnc main(): int { return pick; }",
            7,
        ),
        (
            "define const String a = \"ab\"; define const string b as a + \"c\"; pub fnc main(): int { return b.length; }",
            3,
        ),
        (
            "type Count = int; define const Count n = 4; pub fnc main(): int { return n; }",
            4,
        ),
        (
            "define pub const int a = 1; pub define const int b = 2; internal define const int c = 3; pub fnc main(): int { return a + b + c; }",
            6,
        ),
    ]);
}

#[test]
fn every_spelling_is_the_same_declaration() {
    check(&[
        (
            "define const limit: int = 5; pub fnc main(): int { return limit; }",
            5,
        ),
        (
            "define const limit: int as 5; pub fnc main(): int { return limit; }",
            5,
        ),
        (
            "define const limit = 5; pub fnc main(): int { return limit; }",
            5,
        ),
        (
            "define pub const limit as 2 + 3; pub fnc main(): int { return limit; }",
            5,
        ),
        (
            "define const text = \"abc\"; pub fnc main(): int { return text.length; }",
            3,
        ),
    ]);
    let limits = "internal define const own = 1; internal define const more: int = own; define pub const most = more;";
    let files = [("limits.atto", limits)];
    let source = "pub fnc main(): int { return most; }";
    assert_eq!(run_package(source, &files), Some(1));
    for name in ["own", "more"] {
        let source = format!("pub fnc main(): int {{ return {name} + most; }}");
        let message = compile_package(&source, &files).expect_err(name);
        assert!(
            message.contains(&format!("unbound name {name}")),
            "{message}"
        );
    }
}

#[test]
fn only_the_part_that_runs_can_overflow() {
    let most = "define const int most = 9223372036854775807;";
    let end = "pub fnc main(): int { return a; }";
    for (value, expected) in [
        ("if true then 1 else most + 1 fi", 1),
        ("if most < 0 && most + 1 > 0 then 1 else 2 fi", 2),
        ("if most > 0 || most + 1 > 0 then 1 else 2 fi", 1),
    ] {
        assert_eq!(
            run(&format!("{most} define const int a = {value}; {end}")),
            Some(expected)
        );
    }
    for (value, text) in [
        ("if false then 1 else most + 1 fi", "E_CONST_OVERFLOW"),
        ("if true then 1 else \"x\" fi", "E_CONST_TYPE"),
        ("if 1 then 1 else 2 fi", "E_CONST_TYPE"),
        ("if false && 1 then 1 else 2 fi", "E_CONST_TYPE"),
        ("-(-most - 1)", "E_CONST_OVERFLOW"),
    ] {
        let source = format!("{most} define const int a = {value}; {end}");
        let message = compile(&source).expect_err(&source);
        assert!(message.contains(text), "{source}\n{message}");
    }
}

/// The cases of atto-platform-conformance `file-module-const-v1` that read no
/// environment variable. The `if` of one is written with braces, because
/// `then` is only for values (atto-spec, decision of 2027-01-01).
#[test]
fn the_shared_conformance_cases_pass() {
    check(&[
        (
            "define const int foo = 5;\ndefine const int bar as 7;\npub fnc main(): int { return foo + bar; }",
            12,
        ),
        (
            "define const int base = 5;\ndefine const int count as base + 2;\ndefine const int answer = count * 6;\npub fnc main(): int { return answer; }",
            42,
        ),
        (
            "define const bool enabled as true;\npub fnc main(): int { if enabled eq true { return 1; } return 0; }",
            1,
        ),
    ]);
    refuse(&[
        (
            "define const int first = second + 1;\ndefine const int second = first + 1;\npub fnc main(): int { return first; }",
            "E_CONST_CYCLE",
        ),
        (
            "define const int foo = 1;\ndefine const int foo as 2;\npub fnc main(): int { return foo; }",
            "E_DUPLICATE",
        ),
        (
            "define const int foo as os.read_env(\"ATTO_PORT\");\npub fnc main(): int { return foo; }",
            "E_CONST_TYPE",
        ),
        (
            "define const string dynamic_key as os.read_env(\"ATTO_KEY_SOURCE\");\ndefine const string value = os.read_env(dynamic_key);\npub fnc main(): int { return 1; }",
            "E_CONST",
        ),
        (
            "define const int too_big = 9223372036854775807 + 1;\npub fnc main(): int { return too_big; }",
            "E_CONST_OVERFLOW",
        ),
        (
            "define const int value = runtime_number();\nfnc runtime_number(): int { return 5; }\npub fnc main(): int { return value; }",
            "E_CONST",
        ),
        (
            "define const int foo = \"5\";\npub fnc main(): int { return foo; }",
            "E_CONST_TYPE",
        ),
    ]);
}

#[test]
fn a_constant_works_wherever_a_literal_does() {
    check(&[
        (
            "define const int n = 3; define class Box as pub val int a = n; end pub fnc main(): int { val Box b = new Box(); return b.a; }",
            3,
        ),
        (
            "define const int n = 3; fnc plus(int x): int { return x + n; } pub fnc main(): int { return plus(n) * n; }",
            18,
        ),
        (
            "define const int n = 3; fnc same<T>(T x): T { return x; } fnc more<T>(T x): int { return n; } pub fnc main(): int { return same<int>(n) + more<bool>(true); }",
            6,
        ),
        (
            "define const int n = 3; pub fnc main(): int { let mut int sum = 0; for (let int i = 0; i < n; i++) { set sum <- sum + n; } return sum; }",
            9,
        ),
        (
            "define const int n = 3; define class Box as val int a = 1; pub more(): int { return self.a + n; } end pub fnc main(): int { val Box b = new Box(); return b.more(); }",
            4,
        ),
    ]);
}

#[test]
fn a_local_with_the_same_name_is_nearer() {
    check(&[
        (
            "define const int n = 3; fnc id(int n): int { return n; } pub fnc main(): int { return id(5) * 10 + n; }",
            53,
        ),
        (
            "define const int n = 3; pub fnc main(): int { val int before = n; val int n = before + 1; return n * 10 + before; }",
            43,
        ),
        (
            "define const int n = 3; pub fnc main(): int { let mut int sum = 0; if sum == 0 { val int n = 7; set sum <- n; } return sum * 10 + n; }",
            73,
        ),
        (
            "define const int i = 3; pub fnc main(): int { let mut int sum = 0; for (let int i = 0; i < 2; i++) { set sum <- sum + 1; } return sum * 10 + i; }",
            23,
        ),
        (
            "define const int v = 3; define enum E { A { v: int }, B } pub fnc main(): int { val E e = E.A { v: 4 }; val int r = match e over on A { v } -> v, on B -> v end; return r * 10 + v; }",
            43,
        ),
    ]);
}

#[test]
fn wrong_constants_are_refused() {
    refuse(&[
        (
            "define const int a = a; pub fnc main(): int { return 1; }",
            "E_CONST_CYCLE",
        ),
        (
            "define const int a = b; define const int b = a + 1; pub fnc main(): int { return 1; }",
            "E_CONST_CYCLE",
        ),
        (
            "define const int a = 9223372036854775807 + 1; pub fnc main(): int { return 1; }",
            "E_CONST_OVERFLOW",
        ),
        (
            "define const int a = 9223372036854775808; pub fnc main(): int { return 1; }",
            "E_CONST_OVERFLOW",
        ),
        (
            "define const int a = 1 <<< 64; pub fnc main(): int { return 1; }",
            "E_CONST_OVERFLOW",
        ),
        (
            "define const int a = \"x\"; pub fnc main(): int { return 1; }",
            "E_CONST_TYPE",
        ),
        (
            "define const int a = 1 / 2; pub fnc main(): int { return 1; }",
            "E_CONST_TYPE",
        ),
        (
            "define const String a = 1 + \"x\"; pub fnc main(): int { return 1; }",
            "E_CONST_TYPE",
        ),
        (
            "define const Array<int> a = [1]; pub fnc main(): int { return 1; }",
            "E_CONST",
        ),
        (
            "fnc f(): int { return 1; } define const int a = f(); pub fnc main(): int { return a; }",
            "E_CONST",
        ),
        (
            "define const String a = std.env.read_env(); pub fnc main(): int { return 1; }",
            "E_CONST: read_env takes the name of one",
        ),
        (
            "define const String a = std.env.read_env(7); pub fnc main(): int { return 1; }",
            "E_CONST_TYPE",
        ),
        (
            "define const String a = std.env.other(\"A\"); pub fnc main(): int { return 1; }",
            "E_CONST",
        ),
        (
            "define const int a = missing; pub fnc main(): int { return 1; }",
            "E_UNBOUND",
        ),
        (
            "define const int a = 1; define const int a = 2; pub fnc main(): int { return a; }",
            "E_DUPLICATE",
        ),
        (
            "define const int a = 1; fnc a(): int { return 2; } pub fnc main(): int { return a; }",
            "E_DUPLICATE",
        ),
        (
            "define const int A = 1; define class A as val int x = 1; end pub fnc main(): int { return A; }",
            "E_DUPLICATE",
        ),
        (
            "define const int a = 1; pub fnc main(): int { set a <- 2; return a; }",
            "E_ASSIGN_CONST",
        ),
        (
            "define const int a = 1; pub fnc main(): int { set a <- a + 2; return a; }",
            "E_ASSIGN_CONST",
        ),
        (
            "define const int a = 1; fnc f(mut int x): void { } pub fnc main(): int { f(borrow! mut a); return a; }",
            "cannot be used on it",
        ),
        (
            "define const int a = 1; pub fnc main(): int { return a(); }",
            "is not a function",
        ),
        (
            "define const mut int a = 1; pub fnc main(): int { return a; }",
            "E_GLOBAL_MUTABLE",
        ),
        (
            "define const int a; pub fnc main(): int { return 1; }",
            "expected",
        ),
        (
            "let int a = 1; pub fnc main(): int { return 1; }",
            "E_GLOBAL_MUTABLE",
        ),
        (
            "val int a = 1; pub fnc main(): int { return 1; }",
            "E_GLOBAL_MUTABLE",
        ),
        (
            "var int a = 1; pub fnc main(): int { return 1; }",
            "E_GLOBAL_MUTABLE",
        ),
    ]);
}

#[test]
fn a_module_has_its_own_constants() {
    let module = "define module Limits as
            define pub const int most = low * 10;
            define const int low = 2;
            pub fnc least(): int { return low; }
        end ";
    check(&[(
        &format!("{module} pub fnc main(): int {{ return Limits.most + Limits.least(); }}"),
        22,
    )]);
    refuse(&[(
        &format!("{module} pub fnc main(): int {{ return Limits.low; }}"),
        "E_PRIVATE",
    )]);
}

const LIMITS: &str = "define pub const int most = 20;
    define const int shared = 2;
    internal define const int own = 3;
    define pub const String name = \"limits\";
    pub fnc size(): int { return own; }";

#[test]
fn constants_are_shared_and_imported() {
    let folder = [("limits.atto", LIMITS)];
    let child = [("deep/limits.atto", LIMITS)];
    let file = |files: &[(&str, &str)], source: &str| run_package(source, files);
    assert_eq!(
        file(&folder, "pub fnc main(): int { return most + shared; }"),
        Some(22)
    );
    for (source, expected) in [
        (
            "import const most, shared as two from \"./limits.atto\";\npub fnc main(): int { return most + two; }",
            22,
        ),
        (
            "import namespace l from \"./limits.atto\";\npub fnc main(): int { return l.most + l.shared + l.size(); }",
            25,
        ),
        (
            "import namespace l from \"./limits.atto\";\ndefine const int more = l.most + 1; pub fnc main(): int { return more; }",
            21,
        ),
    ] {
        assert_eq!(file(&folder, source), Some(expected), "{source}");
    }
    let source = "import consts most, name from \"./deep/limits.atto\";
        define const int next = most + 1;
        pub fnc main(): int { return next + name.length; }";
    assert_eq!(file(&child, source), Some(27));
    for (files, source, text) in [
        (&folder, "pub fnc main(): int { return own; }", "own"),
        (
            &folder,
            "import const own from \"./limits.atto\";\npub fnc main(): int { return own; }",
            "E_PRIVATE: private const own",
        ),
        (
            &folder,
            "import namespace l from \"./limits.atto\";\npub fnc main(): int { return l.own; }",
            "E_PRIVATE",
        ),
        (
            &folder,
            "import const size from \"./limits.atto\";\npub fnc main(): int { return 1; }",
            "E_IMPORT_KIND",
        ),
        (
            &folder,
            "import fnc most from \"./limits.atto\";\npub fnc main(): int { return 1; }",
            "E_IMPORT_KIND",
        ),
        (
            &folder,
            "import class most from \"./limits.atto\";\npub fnc main(): int { return 1; }",
            "E_IMPORT_KIND",
        ),
        (
            &folder,
            "import const none from \"./limits.atto\";\npub fnc main(): int { return 1; }",
            "E_UNBOUND",
        ),
        (
            &folder,
            "import const most as a, shared as a from \"./limits.atto\";\npub fnc main(): int { return a; }",
            "E_LINK_DUP_BINDING",
        ),
        (
            &folder,
            "import const most from \"./limits.atto\";\npub fnc main(): int { set most <- 1; return most; }",
            "E_ASSIGN_CONST",
        ),
        (
            &folder,
            "define const int most = 1; pub fnc main(): int { return most + shared; }",
            "E_DUPLICATE_NAME",
        ),
        (
            &folder,
            "import namespace l from \"./limits.atto\";\npub fnc main(): int { set l.most <- 1; return 1; }",
            "E_ASSIGN_CONST",
        ),
        (&child, "pub fnc main(): int { return most; }", "most"),
        (
            &child,
            "import const shared from \"./deep/limits.atto\";\npub fnc main(): int { return shared; }",
            "E_PRIVATE: private const shared",
        ),
    ] {
        let message = compile_package(source, files).expect_err(source);
        assert!(message.contains(text), "{source}\n{message}");
    }
}

#[test]
fn a_constant_can_be_published_again() {
    let files = [
        ("deep/limits.atto", LIMITS),
        (
            "api/all.atto",
            "export pub const most, name as title from \"../deep/limits.atto\";",
        ),
        (
            "api/line.atto",
            "define const int seven = 7; export pub const seven;",
        ),
    ];
    let source = "import const most, title from \"./api/all.atto\";
        import const seven from \"./api/line.atto\";
        import namespace api from \"./api/all.atto\";
        pub fnc main(): int { return most + title.length + seven + api.most; }";
    assert_eq!(run_package(source, &files), Some(53));
}

/// Its value is the runtime's, so `tests/fixtures/env-v1` runs such programs.
/// Here the object only has to ask for it, and only if the program does.
#[test]
fn a_constant_from_the_environment_is_imported() {
    let files = [(
        "api/settings.atto",
        "define pub const string host = std.env.read_env(\"APP_HOST\");
         define const string own = os.read_env(\"APP_OWN\");
         define pub const int size = 3;",
    )];
    let asks = |source: &str| {
        let object = compile_package(source, &files).expect(source);
        let name = b"atto_source_env_text";
        object.windows(name.len()).any(|part| part == name)
    };
    for source in [
        "import const host from \"./api/settings.atto\";\npub fnc main(): int { return host.length; }",
        "import const host as h from \"./api/settings.atto\";\npub fnc main(): int { return h.length; }",
        "import namespace s from \"./api/settings.atto\";\npub fnc main(): int { return s.host.length; }",
    ] {
        assert!(asks(source), "{source}");
    }
    assert!(!asks(
        "import const size from \"./api/settings.atto\";\npub fnc main(): int { return size; }"
    ));
    for (source, text) in [
        (
            "import const own from \"./api/settings.atto\";\npub fnc main(): int { return own.length; }",
            "E_PRIVATE",
        ),
        (
            "import const host from \"./api/settings.atto\";\ndefine const string url = host + \"/\"; pub fnc main(): int { return 1; }",
            "E_CONST: host has its value when the program starts",
        ),
    ] {
        let message = compile_package(source, &files).expect_err(source);
        assert!(message.contains(text), "{source}\n{message}");
    }
}
