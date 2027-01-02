//! `pub[pkg]` opens a declaration or a member to the files of its package and
//! to no other package (atto-spec 2026-12-31-module-import-visibility).
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, compile_package, run_object, run_package};

const LIBRARY: &str = "
    pub[pkg] fnc twice(int n): int { return n * 2; }
    pub[pkg] fnc same<T>(T value): T { return value; }
    pub[pkg] define class Inner as pub val int n; end
    define pub[pkg] class Crate<T> as pub val T item; end
    pub[pkg] define struct Point as pub val int x; end
    pub[pkg] define interface Shape as area(): int; end
    pub[pkg] define enum Color as Red, Blue end
    pub[pkg] type Count = int;
    pub[pkg] class Failure extends Error as pub val int level; end
    pub define class Box as
      pub[pkg] val int held;
      pub[pkg] constructor(int value) { self.held = value; }
      pub static fnc make(int value): Box { return new Box(value); }
      pub get(): int { return self.held; }
      pub[pkg] next(): int { return self.held + 1; }
      pub[pkg] pick<T>(T value): T { return value; }
      pub[pkg] static fnc size(): int { return 8; }
    end
    pub define struct Pair as pub val int a; pub[pkg] val int b; end
    pub fnc pair(): Pair { return Pair { a: 1, b: 2 }; }
    pub[pkg] mtd (self: Box) last(): int { return self.held - 1; }";
const MODULE: &str = "define pub module m as
      pub[pkg] fnc align(int n): int { return n; }
      pub fnc open(): int { return align(3); }
    end
    define pub[pkg] module inside as pub fnc one(): int { return 1; } end";

/// What the library offers to its package only: the imports and the program.
const PACKAGE_ONLY: &[(&str, &str, i64)] = &[
    ("fnc twice", "return twice(4);", 8),
    ("fnc same", "return same<int>(5);", 5),
    ("class Inner", "return new Inner(3).n;", 3),
    ("class Crate", "return new Crate<int>(4).item;", 4),
    ("struct Point", "return Point { x: 6 }.x;", 6),
    (
        "enum Color",
        "if Color.Blue == Color.Red do return 1; fi return 2;",
        2,
    ),
    ("type Count", "val Count n = 7; return n;", 7),
    (
        "class Failure",
        "try { throw new Failure(\"x\", 9); } catch (Failure e) { return e.level; }",
        9,
    ),
    ("class Box", "return Box.make(2).held;", 2),
    ("class Box", "return new Box(3).get();", 3),
    ("class Box", "return Box.make(3).next();", 4),
    ("class Box", "return Box.make(3).pick<int>(6);", 6),
    ("class Box", "return Box.make(3).pick(6);", 6),
    ("class Box", "return Box.size();", 8),
    ("class Box", "return Box.make(3).last();", 2),
    ("fnc pair", "return pair().b;", 2),
];

fn from_package(import: &str, main: &str) -> Result<Vec<u8>, String> {
    let app = "[package]\nname = \"@acme.demo.app\"\nversion = \"1.0.0\"\n\
               [dependencies]\n\"@acme.demo.tools\" = { path = \"./tools\" }\n";
    let tools = "[package]\nname = \"@acme.demo.tools\"\nversion = \"1.0.0\"\n[namespaces]\n\
                 default = \"lib.atto\"\nns1 = \"ns1.atto\"\n";
    let module = format!("namespace ns1;\n{MODULE}");
    let source =
        format!("import {import} from pkg \"@acme.demo.tools\";\npub fnc main(): int {{ {main} }}");
    compile_package(
        &source,
        &[
            (".atto.pkg.toml", app),
            ("tools/.atto.pkg.toml", tools),
            ("tools/lib.atto", LIBRARY),
            ("tools/ns1.atto", &module),
        ],
    )
}

#[test]
fn files_of_the_package_use_it() {
    // One program for all of them; it returns the number of the first wrong one.
    let mut imports = Vec::new();
    let (mut cases, mut checks) = (String::new(), String::new());
    for (at, (import, main, expected)) in PACKAGE_ONLY.iter().enumerate() {
        if !imports.contains(import) {
            imports.push(import);
        }
        cases += &format!("fnc case{at}(): int {{ {main} }}\n");
        checks += &format!("if case{at}() != {expected} do return {at}; fi\n");
    }
    let imports = imports.iter().map(ToString::to_string).collect::<Vec<_>>();
    let source = format!(
        "import {} from \"./lib/a.atto\";\n{cases}pub fnc main(): int {{ {checks} return -1; }}",
        imports.join(", ")
    );
    assert_eq!(run_package(&source, &[("lib/a.atto", LIBRARY)]), Some(-1));
    let source = "import module (m, inside) from \"./lib/m.atto\";
        import interface Shape from \"./lib/a.atto\";
        define class Dot implements Shape as pub area(): int { return 9; } end
        fnc size(Shape shape): int { return shape.area(); }
        pub fnc main(): int { return m.align(40) + inside.one() + size(new Dot()); }";
    let files = [("lib/m.atto", MODULE), ("lib/a.atto", LIBRARY)];
    assert_eq!(run_package(source, &files), Some(50));
}

#[test]
fn another_package_does_not() {
    for (import, main, _) in PACKAGE_ONLY {
        let error = from_package(import, main).expect_err(main);
        assert!(error.contains("private"), "{main}: {error}");
    }
    // The `pub` parts of the same declarations work.
    for (import, main, expected) in [
        ("class Box", "return Box.make(5).get();", 5),
        ("fnc pair", "return pair().a;", 1),
        ("module ns1.m", "return ns1.m.open();", 3),
    ] {
        let object = from_package(import, main).unwrap();
        assert_eq!(run_object(object), Some(expected), "{main}");
    }
    for (import, main) in [
        ("module ns1.m", "return ns1.m.align(1);"),
        ("module ns1.inside", "return ns1.inside.one();"),
    ] {
        let error = from_package(import, main).expect_err(main);
        assert!(error.contains("private"), "{main}: {error}");
    }
}

#[test]
fn only_two_visibility_keywords_exist() {
    for declaration in [
        "pub[package] fnc f(): int { return 1; }",
        "pub(pkg) fnc f(): int { return 1; }",
        "pub[] fnc f(): int { return 1; }",
        "internal pub[pkg] fnc f(): int { return 1; }",
    ] {
        let source = format!("{declaration}\npub fnc main(): int {{ return 1; }}");
        let error = compile(&source).expect_err(declaration);
        assert!(error.contains("pub"), "{declaration}: {error}");
    }
    let error = compile("pub[pkg] fnc main(): int { return 1; }").unwrap_err();
    assert!(error.contains("expected public"), "{error}");
}
