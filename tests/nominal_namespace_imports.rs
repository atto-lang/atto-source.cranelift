//! `import namespace x from "./file.atto"` binds the declarations of a
//! file that declares no module.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile_package, run_package};

const SHAPES: &str = "
define pub class Square as
  pub val int side;
  pub area(): int { return self.side * self.side; }
end
pub fnc unit(): Square { return new Square(1); }
pub fnc doubled(int n): int { return twice(n); }
internal fnc twice(int n): int { return n * 2; }
";

fn using_shapes(import: &str, main: &str) -> String {
    format!("{import}\npub fnc main(): int {{ {main} }}")
}

#[test]
fn functions_and_classes_are_reached_through_the_name() {
    let main = "val shapes.Square s = new shapes.Square(6); return shapes.doubled(s.area()) + shapes.unit().area();";
    for import in [
        "import namespace shapes from \"./shapes.atto\";",
        "import ns shapes from './shapes.atto';",
        "import namespace shapes from \"+shapes.atto\";",
        // The file has no header, so the importer picks the name.
        "import namespace anything as shapes from \"./shapes.atto\";",
    ] {
        let source = using_shapes(import, main);
        assert_eq!(
            run_package(&source, &[("shapes.atto", SHAPES)]),
            Some(73),
            "{import}"
        );
    }
}

#[test]
fn a_file_with_a_header_is_imported_under_that_name() {
    let shapes = format!("use namespace shapes;\n{SHAPES}");
    let files = [("s.atto", shapes.as_str())];
    let good = using_shapes(
        "import namespace shapes as s from \"./s.atto\";",
        "return s.doubled(4);",
    );
    assert_eq!(run_package(&good, &files), Some(8));
    let wrong = using_shapes(
        "import namespace other from \"./s.atto\";",
        "return other.doubled(4);",
    );
    let error = compile_package(&wrong, &files).expect_err("wrong name");
    assert!(
        error.contains("E_NAMESPACE: the file declares namespace shapes"),
        "{error}"
    );
}

#[test]
fn two_files_share_one_imported_file() {
    let middle = "import namespace shapes from \"./shapes.atto\";
        pub fnc grown(shapes.Square s): int { return s.area() + 1; }";
    let source = "import namespace shapes from \"./shapes.atto\";
        import namespace middle from \"./middle.atto\";
        pub fnc main(): int { val s = new shapes.Square(3); return middle.grown(s); }";
    let files = [("shapes.atto", SHAPES), ("middle.atto", middle)];
    assert_eq!(run_package(source, &files), Some(10));
}

#[test]
fn wrong_imports_are_rejected() {
    let module = "define pub module shapes as pub fnc doubled(int n): int { return n * 2; } end";
    let namespace = "import namespace shapes from \"./shapes.atto\";";
    let named = "use namespace shapes; pub fnc doubled(int n): int { return n * 2; }";
    let more = "use namespace shapes; pub fnc extra(): int { return 1; }";
    let both = "import namespace shapes from \"./shapes.atto\";\nimport namespace shapes as more from \"./more.atto\";";
    let one = [("shapes.atto", SHAPES)];
    for (import, main, files, message) in [
        // A file keeps its `internal` declarations to itself.
        (namespace, "return shapes.twice(2);", &one[..], "private"),
        (
            namespace,
            "return shapes.missing(2);",
            &one[..],
            "unknown imported member",
        ),
        // A module and a namespace are different kinds.
        (
            "import module shapes from \"./shapes.atto\";",
            "return shapes.doubled(2);",
            &one[..],
            "import a file without one as a namespace",
        ),
        (
            namespace,
            "return shapes.doubled(2);",
            &[("shapes.atto", module)][..],
            "shapes has no fnc doubled",
        ),
        // Binding one of two files would bind only part of the namespace.
        (
            both,
            "return shapes.doubled(2);",
            &[("shapes.atto", named), ("more.atto", more)][..],
            "E_NAMESPACE_PARTIAL",
        ),
    ] {
        let source = using_shapes(import, main);
        let error = compile_package(&source, files).expect_err(import);
        assert!(error.contains(message), "{import} {main}\n{error}");
    }
}
