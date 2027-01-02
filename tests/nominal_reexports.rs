//! `export pub fnc f from "./x.atto";` publishes a declaration of another file
//! of the package (atto-spec default-namespace-and-reexports-v1, section 5).
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile_package, run_object, run_package};

const TOOLS: &str = "[package]\nname = \"@acme.demo.tools\"\nversion = \"1.0.0\"\n[namespaces]\n\
                     default = \"src/lib.atto\"\n";
const APP: &str = "[package]\nname = \"@acme.demo.app\"\nversion = \"1.0.0\"\n\
                   [dependencies]\n\"@acme.demo.tools\" = { path = \"./tools\" }\n";

fn program(import: &str, main: &str) -> String {
    format!("import {import};\npub fnc main(): int {{ {main} }}")
}
/// A program that imports `import` from a package whose default namespace is
/// `library`, with the other files of that package.
fn package(
    library: &str,
    others: &[(&str, &str)],
    import: &str,
    main: &str,
) -> Result<Vec<u8>, String> {
    let source = program(&format!("{import} from pkg \"@acme.demo.tools\""), main);
    let others: Vec<_> = others
        .iter()
        .map(|(name, text)| (format!("tools/src/{name}"), *text))
        .collect();
    let mut files = vec![
        (".atto.pkg.toml", APP),
        ("tools/.atto.pkg.toml", TOOLS),
        ("tools/src/lib.atto", library),
    ];
    files.extend(others.iter().map(|(name, text)| (name.as_str(), *text)));
    compile_package(&source, &files)
}

const SHAPES: &str = "
    define pub class Square as pub val int side; pub area(): int { return self.side * self.side; } end
    define pub struct Point as pub val int x; end
    define pub enum Color as Red, Green end
    define pub class Failure extends Error as pub val int level; end
    define pub class Box<T> as pub val T value; end
    pub type Count = int;
    pub fnc twice(int n): int { return n * 2; }
    pub fnc twice(int n, int m): int { return n * m * 2; }
    pub fnc first<T>(T a): T { return a; }
    pub fnc hidden(): int { return 9; }
    pub[pkg] fnc near(): int { return 5; }
    fnc plain(): int { return 6; }
    internal fnc own(): int { return 7; }";

#[test]
fn another_package_imports_what_a_file_publishes() {
    let library = "
        export pub class Square, Failure as Trouble, Box from './deep/shapes.atto';
        export pub struct Point from \"./deep/shapes.atto\";
        export pub enum Color from './deep/shapes.atto';
        pub fnc version(): int { return 1; }
        export pub fnc twice as double_it, // a note
            first from './deep/shapes.atto';
        export pub type Count from './deep/shapes.atto';
        export pub fnc version_two from './middle.atto';
        export pub module sums from './sums.atto';
        export pub fnc twice as double_it from './deep/shapes.atto';";
    let others = [
        ("deep/shapes.atto", SHAPES),
        // A chain changes the name twice.
        (
            "middle.atto",
            "export pub fnc two as version_two from './last.atto';",
        ),
        ("last.atto", "pub fnc two(): int { return 2; }"),
        (
            "sums.atto",
            "define pub module sums as pub fnc add(int a, int b): int { return a + b; } end",
        ),
    ];
    for (import, main, expected) in [
        (
            "fnc double_it",
            "return double_it(4) + double_it(1, 2);",
            12,
        ),
        (
            "fnc version, version_two as v",
            "return version() * 10 + v();",
            12,
        ),
        ("fnc first", "return first(8);", 8),
        ("module sums", "return sums.add(2, 3);", 5),
        ("module sums as s", "return s.add(2, 3);", 5),
        (
            "class (Square, Box), struct Point, enum Color, type Count",
            "val Count n = new Square(3).area();
             if Color.Red == Color.Green do return 0; fi
             return n + new Box<int>(4).value + Point { x: 5 }.x;",
            18,
        ),
        (
            "class Trouble",
            "try { throw new Trouble(\"x\", 3); } catch (Trouble e) { return e.level; }",
            3,
        ),
    ] {
        let object = package(library, &others, import, main).unwrap();
        assert_eq!(run_object(object), Some(expected), "{import}");
    }
    for (import, reason) in [
        // The original name, and what the file does not publish.
        ("fnc twice", "no fnc twice"),
        ("fnc hidden", "no fnc hidden"),
        ("class Failure", "no class Failure"),
        ("struct Square", "no struct Square"),
    ] {
        let error = package(library, &others, import, "return 1;").unwrap_err();
        assert!(error.contains(reason), "{import}: {error}");
    }
}

#[test]
fn a_published_type_is_the_declared_one() {
    let files = [
        ("lib/shapes.atto", SHAPES),
        (
            "lib/all.atto",
            "export pub[pkg] class Square as Box4 from './shapes.atto';
             export pub[pkg] fnc near from './shapes.atto';",
        ),
    ];
    let source = "
        import class Square from \"./lib/shapes.atto\";
        import class Box4, fnc near from \"./lib/all.atto\";
        fnc area(Square s): int { return s.area(); }
        pub fnc main(): int { return area(new Box4(3)) + near(); }";
    assert_eq!(run_package(source, &files), Some(14));
}

#[test]
fn the_file_itself_needs_an_import_to_use_the_name() {
    let others = [("x.atto", "pub fnc one(): int { return 1; }")];
    let using = "export pub fnc one from './x.atto';\npub fnc two(): int { return one() + 1; }";
    let error = package(using, &others, "fnc two", "return two();").unwrap_err();
    assert!(error.contains("one"), "{error}");
    let importing = format!("import fnc one from './x.atto';\n{using}").replace('\'', "\"");
    let object = package(&importing, &others, "fnc one, two", "return one() + two();");
    assert_eq!(run_object(object.unwrap()), Some(3));
}

#[test]
fn what_a_re_export_cannot_do() {
    let others = [
        ("x.atto", SHAPES),
        ("back.atto", "export pub fnc round from './lib.atto';"),
        (
            "mod.atto",
            "define module quiet as pub fnc q(): int { return 1; } end",
        ),
    ];
    for (library, reason) in [
        ("export pub fnc near from './x.atto';", "E_VISIBILITY"),
        ("export pub[pkg] fnc plain from './x.atto';", "E_VISIBILITY"),
        ("export pub fnc own from './x.atto';", "E_VISIBILITY"),
        ("export pub module quiet from './mod.atto';", "E_VISIBILITY"),
        (
            "export pub fnc missing from './x.atto';",
            "has no fnc missing",
        ),
        (
            "export pub struct Square from './x.atto';",
            "is not a struct",
        ),
        ("export pub twice from './x.atto';", "write the kind"),
        ("export fnc twice from './x.atto';", "export pub name"),
        (
            "export pub[world] fnc twice from './x.atto';",
            "E_VISIBILITY",
        ),
        ("export pub fnc round from './back.atto';", "CYCLIC"),
        (
            "export pub fnc twice from pkg '@acme.other.lib';",
            "same package",
        ),
        ("export pub fnc twice from 'https://a.b/x.atto';", "E_"),
        ("export pub * from './x.atto';", "name each declaration"),
        (
            "export pub namespace x from './x.atto';",
            "name each declaration",
        ),
        ("export pub trait T from './x.atto';", "not supported yet"),
        (
            "export pub fnc twice from './x.atto'; pub fnc twice(int n): int { return n; }",
            "declares twice itself",
        ),
        (
            "export pub fnc twice from './x.atto';\nexport pub fnc hidden as twice from './x.atto';",
            "published twice",
        ),
        (
            "export pub fnc twice from './x.atto';\nexport pub[pkg] fnc twice from './x.atto';",
            "published twice",
        ),
        (
            "define pub module m as\nexport pub fnc twice from './x.atto';\nend",
            "E_",
        ),
        (
            "export pub fnc twice from './none.atto';",
            "E_LINK_SOURCE_OPEN",
        ),
    ] {
        // Each of these is an error, also when the program does not use it.
        let library = format!("{library}\npub fnc ok(): int {{ return 1; }}");
        let error = package(&library, &others, "fnc ok", "return ok();").expect_err(&library);
        assert!(error.contains(reason), "{library}: {error}");
    }
    // Published for the package only.
    let library = "export pub[pkg] fnc twice from './x.atto';";
    let error = package(library, &others, "fnc twice", "return twice(1);").unwrap_err();
    assert!(error.contains("private fnc twice"), "{error}");
}

#[test]
fn interfaces_and_actors_are_published_too() {
    let shape = "define pub interface Shape as area(): int; end";
    let worker = "pub define actor Worker as
        state { let int total = 0; }
        receive(ActorMail<int> mail): void using state.write {
          val int by = mail.value;
          self.handle_state(critical-write |s| -> { s.total = s.total + by; });
          return;
        }
      end";
    let library = "export pub interface Shape from './deep/shape.atto';
                   export pub actor Worker as Adder from './deep/worker.atto';";
    let others = [("deep/shape.atto", shape), ("deep/worker.atto", worker)];
    let source = "import interface Shape from pkg \"@acme.demo.tools\";
        define class Side implements Shape as
          pub val int n;
          pub area(): int { return self.n * self.n; }
        end
        fnc area(Shape s): int { return s.area(); }
        pub fnc main(): int { return area(new Side(3)); }";
    let files = [
        (".atto.pkg.toml", APP),
        ("tools/.atto.pkg.toml", TOOLS),
        ("tools/src/lib.atto", library),
        ("tools/src/deep/shape.atto", shape),
        ("tools/src/deep/worker.atto", worker),
    ];
    assert_eq!(
        run_object(compile_package(source, &files).unwrap()),
        Some(9)
    );
    // The small C host of these tests runs no actors, but a program is the same
    // whether it imports the actor from its own file or a published name.
    let main = "val w = spawn Adder(); w.send(2); return 0;";
    let published = package(library, &others, "actor Adder", main).unwrap();
    let direct = package(worker, &[], "actor Worker as Adder", main).unwrap();
    assert!(published == direct, "the programs differ");
}

#[test]
fn a_program_does_not_grow_with_what_a_library_publishes() {
    let one = "export pub fnc twice from './x.atto';\n";
    let others = [
        ("x.atto", "pub fnc twice(int n): int { return n * 2; }"),
        (
            "y.atto",
            "pub fnc helped(int n): int { return n + helper(); }",
        ),
        ("z.atto", "pub fnc helper(): int { return 100; }"),
    ];
    let small = package(one, &others, "fnc twice", "return twice(2);").unwrap();
    let all = format!(
        "{one}export pub fnc helped from './y.atto';\nexport pub fnc helper from './z.atto';"
    );
    let large = package(&all, &others, "fnc twice", "return twice(2);").unwrap();
    assert!(small == large, "unused names are in the program");
    // y.atto uses a name of z.atto, which is in its namespace, without an import.
    let object = package(&all, &others, "fnc helped", "return helped(2);");
    assert_eq!(run_object(object.unwrap()), Some(102));
}

#[test]
fn a_published_module_keeps_the_rest_of_its_file() {
    let others = [(
        "two.atto",
        "define pub module net.http as pub fnc port(): int { return base() + 80; } end
         define pub module other as pub fnc no(): int { return 0; } end
         fnc base(): int { return 8000; }",
    )];
    let library = "export pub module net.http as web from './two.atto';";
    let object = package(library, &others, "module web", "return web.port();");
    assert_eq!(run_object(object.unwrap()), Some(8080));
}
