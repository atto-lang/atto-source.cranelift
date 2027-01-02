//! `export pub name;` on its own line (atto-spec declarative-exports).
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, compile_package, run_object, run_package};

const LIBRARY: &str = "
    export pub fnc twice;
    export pub Square;
    export pub[pkg] near;
    export pub module a.b;
    fnc twice(int n): int { return n * 2; }
    fnc twice(int n, int m): int { return n * m * 2; }
    fnc near(): int { return 5; }
    define class Square as pub val int side; end
    define struct Point as pub val int x; end
    define interface Shape as area(): int; end
    define enum Color as Red, Blue end
    define class Failure extends Error as pub val int level; end
    type Count = int;
    define module a.b as
      pub fnc one(): int { return 1; }
      fnc hidden(): int { return 2; }
    end
    export pub struct Point;
    export pub interface Shape;
    export pub enum Color;
    export pub class Failure;
    export pub type Count;
    // The same once more changes nothing.
    export pub fnc twice;";

fn program(main: &str) -> String {
    format!("pub fnc main(): int {{ {main} }}")
}
/// Compiles a program that imports `import` from the package of `LIBRARY`.
fn from_package(import: &str, main: &str) -> Result<Vec<u8>, String> {
    let app = "[package]\nname = \"@acme.demo.app\"\nversion = \"1.0.0\"\n\
               [dependencies]\n\"@acme.demo.tools\" = { path = \"./tools\" }\n";
    let tools = "[package]\nname = \"@acme.demo.tools\"\nversion = \"1.0.0\"\n[namespaces]\n\
                 default = \"lib.atto\"\n";
    let source = format!(
        "import {import} from pkg \"@acme.demo.tools\";\n{}",
        program(main)
    );
    compile_package(
        &source,
        &[
            (".atto.pkg.toml", app),
            ("tools/.atto.pkg.toml", tools),
            ("tools/lib.atto", LIBRARY),
        ],
    )
}

#[test]
fn an_exported_declaration_is_used_by_another_package() {
    let object = from_package(
        "(fnc twice, class (Square, Failure), struct Point, enum Color, type Count, module a.b)",
        "val Count n = twice(3) + twice(1, 2);
         if Color.Red == Color.Blue do return 0; fi
         try { throw new Failure(\"x\", 1); }
         catch (Failure e) { return n + new Square(4).side + Point { x: 5 }.x + e.level + a.b.one(); }",
    );
    assert_eq!(run_object(object.unwrap()), Some(21));
    for (import, main) in [
        ("fnc near", "return near();"),
        ("module a.b", "return a.b.hidden();"),
    ] {
        let error = from_package(import, main).expect_err(main);
        assert!(error.contains("private"), "{main}: {error}");
    }
}

#[test]
fn a_package_export_is_used_by_another_folder() {
    let source = format!(
        "import fnc near, twice from \"./lib/a.atto\";\n{}",
        program("return near() + twice(1);")
    );
    assert_eq!(run_package(&source, &[("lib/a.atto", LIBRARY)]), Some(7));
}

#[test]
fn what_an_export_line_cannot_say() {
    for (lines, reason) in [
        ("export pub Missing;", "declares no Missing"),
        ("export pub fnc Foo; define class Foo as end", "not a fnc"),
        (
            "export pub Foo; export pub[pkg] class Foo; define class Foo as end",
            "two different",
        ),
        (
            "pub fnc f(): int { return 1; } export pub[pkg] f;",
            "two different",
        ),
        (
            "define pub module M as end export pub[pkg] module M;",
            "two different",
        ),
        (
            "export pub[world] Foo; define class Foo as end",
            "E_VISIBILITY",
        ),
        ("export Foo; define class Foo as end", "export pub name"),
        (
            "export pub f; internal fnc f(): int { return 1; }",
            "E_VISIBILITY",
        ),
        (
            "export pub M; internal define module M as end",
            "E_VISIBILITY",
        ),
        (
            "define module M as export pub fnc f; fnc f(): int { return 1; } end",
            "E_NOMINAL_SOURCE",
        ),
        (
            "define module M as pub fnc f(): int { return 1; } end export pub fnc M.f;",
            "declares no M.f",
        ),
        (
            "export pub both; fnc both(): int { return 1; } define class both as end",
            "several things",
        ),
    ] {
        let source = format!("{lines}\n{}", program("return 1;"));
        let error = compile(&source).expect_err(lines);
        assert!(error.contains(reason), "{lines}: {error}");
    }
}
