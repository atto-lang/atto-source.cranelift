//! `import class Foo from "./x.atto"` and the other kinds bind one declaration
//! of a file, or of a published namespace of another package (atto-spec
//! 2026-12-31-module-import-visibility).
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile_package, run_object, run_package};

const SHARED: &str = "
    pub fnc twice(int n): int { return n * 2; }
    pub fnc same<T>(T value): T { return value; }
    pub define class Square as
      val int side;
      pub area(): int { return self.side * self.side; }
      pub static fnc edges(): int { return 4; }
    end
    pub define class Box<T> as pub val T item; end
    pub define struct Point as pub val int x; end
    pub define interface Shape as area(): int; end
    pub define enum Color as Red, Blue end
    pub type Number = int;
    pub type Crate = Box<Square>;
    fnc near(): int { return 1; }
    internal fnc hidden(): int { return 1; }
    define class Near as pub val int n; end";

/// A program in the parent folder, where only `pub` declarations are visible.
fn program(imports: &[&str], main: &str) -> String {
    let lines: String = imports
        .iter()
        .map(|import| format!("import {import} from \"./lib/s.atto\";\n"))
        .collect();
    format!("{lines}pub fnc main(): int {{ {main} }}")
}
fn refused(source: &str, files: &[(&str, &str)]) -> String {
    compile_package(source, files).expect_err(source)
}

#[test]
fn each_kind_binds_one_declaration() {
    for (imports, main, expected) in [
        (&["fnc twice"][..], "return twice(21);", 42),
        (&["fncs twice as doubled"], "return doubled(4);", 8),
        (&["fnc same as id"], "return id<int>(7);", 7),
        (
            &["class Square as Sq"],
            "val Sq q = new Sq(6); return q.area() + Sq.edges();",
            40,
        ),
        (
            &["class Box as B", "class Square"],
            "val B<Square> b = new B<Square>(new Square(3)); return b.item.area();",
            9,
        ),
        (&["struct Point as P"], "val p = P { x: 5 }; return p.x;", 5),
        (
            &["enum Color as C"],
            "val C c = C.Blue; if c == C.Blue do return 3; fi return 1;",
            3,
        ),
        (&["type Number as N"], "val N n = 3; return n;", 3),
        (
            &["type Crate", "class Square"],
            "val Crate b = new Crate(new Square(2)); return b.item.area();",
            4,
        ),
    ] {
        let source = program(imports, main);
        assert_eq!(
            run_package(&source, &[("lib/s.atto", SHARED)]),
            Some(expected),
            "{main}"
        );
    }
    let source = "import interface Shape as S from \"./lib/s.atto\";
        define class Dot implements S as pub area(): int { return 9; } end
        fnc area_of(S s): int { return s.area(); }
        pub fnc main(): int { return area_of(new Dot()); }";
    assert_eq!(run_package(source, &[("lib/s.atto", SHARED)]), Some(9));
}

#[test]
fn generic_functions_of_one_name_keep_apart() {
    let source = "import fnc same as other from \"./lib/s.atto\";
        fnc same<T>(T value): int { return 100; }
        pub fnc main(): int { return same<int>(1) + other<int>(2); }";
    assert_eq!(run_package(source, &[("lib/s.atto", SHARED)]), Some(102));
}

#[test]
fn a_module_sees_the_imports_of_its_file_and_keeps_them() {
    let source = |main: &str| {
        format!(
            "import fnc twice from \"./lib/s.atto\";
            import class Square from \"./lib/s.atto\";
            define module m as
              pub fnc four(): int {{ return new Square(twice(1)).area(); }}
            end
            pub fnc main(): int {{ {main} }}"
        )
    };
    let files = [("lib/s.atto", SHARED)];
    assert_eq!(run_package(&source("return m.four();"), &files), Some(4));
    for main in ["return m.twice(1);", "return m.Square.edges();"] {
        let error = refused(&source(main), &files);
        assert!(error.contains("private"), "{main}: {error}");
    }
}

#[test]
fn what_an_import_cannot_bind() {
    for (import, message) in [
        ("fnc near", "private fnc near"),
        ("fnc hidden", "private fnc hidden"),
        ("class Near", "private class Near"),
        (
            "class missing",
            "E_UNBOUND: the file declares no class missing",
        ),
        ("fnc Square", "E_IMPORT_KIND: Square is not a fnc"),
        ("class Point", "E_IMPORT_KIND: Point is not a class"),
        ("struct Square", "E_IMPORT_KIND: Square is not a struct"),
        ("interface Color", "E_IMPORT_KIND"),
        ("fnc twice as main", "E_DUPLICATE_NAME"),
        ("fnc twice as own", "E_DUPLICATE_NAME"),
        ("class Square as Array", "E_DUPLICATE_NAME"),
        ("trait Shape", "`import trait` is not supported yet"),
        ("class a.Square", "E_LINK_IMPORT_NAME"),
    ] {
        let source = format!(
            "import {import} from \"./lib/s.atto\";
            fnc own(): int {{ return 1; }}
            pub fnc main(): int {{ return own(); }}"
        );
        let error = refused(&source, &[("lib/s.atto", SHARED)]);
        assert!(error.contains(message), "{import}: {error}");
    }
    let twice = program(&["fnc twice", "fnc twice"], "return 1;");
    let error = refused(&twice, &[("lib/s.atto", SHARED)]);
    assert!(error.contains("E_LINK_DUP_BINDING"), "{error}");
}

#[test]
fn files_of_one_namespace_import_each_other() {
    let source = "import fnc near as n from \"./s.atto\";
        import class Near as K from \"./s.atto\";
        pub fnc main(): int { return n() + new K(4).n; }";
    assert_eq!(run_package(source, &[("s.atto", SHARED)]), Some(5));
    let source = "import fnc hidden from \"./s.atto\"; 
        pub fnc main(): int { return hidden(); }";
    refused(source, &[("s.atto", SHARED)]);
    // Two files of another namespace, each for one declaration.
    let source = "import fnc a from \"./lib/a.atto\";
        import fnc b from \"./lib/b.atto\";
        pub fnc main(): int { return a() + b(); }";
    let files = [
        ("lib/a.atto", "namespace n; pub fnc a(): int { return 1; }"),
        ("lib/b.atto", "namespace n; pub fnc b(): int { return 2; }"),
    ];
    assert_eq!(run_package(source, &files), Some(3));
}

/// Builds an app that depends on a package with these files.
fn with_tools(source: &str, files: &[(&str, &str)]) -> Result<Vec<u8>, String> {
    let app = "[package]\nname = \"@acme.demo.app\"\nversion = \"1.0.0\"\n\
               [dependencies]\n\"@acme.demo.tools\" = { path = \"./tools\" }\n";
    let tools = "[package]\nname = \"@acme.demo.tools\"\nversion = \"1.0.0\"\n\
                 [namespaces]\ndefault = \"lib.atto\"\nns1 = \"ns1.atto\"\n";
    let mut all = vec![(".atto.pkg.toml", app), ("tools/.atto.pkg.toml", tools)];
    all.extend_from_slice(files);
    compile_package(source, &all)
}

#[test]
fn another_package_offers_its_namespaces() {
    let files = [
        (
            "tools/lib.atto",
            "pub fnc one(): int { return 1; } fnc secret(): int { return 1; }",
        ),
        // Not named in the manifest, but in the default namespace.
        (
            "tools/more.atto",
            "pub define class More as pub val int n; end
             pub fnc two(): int { return one() + 1; }",
        ),
        (
            "tools/ns1.atto",
            "namespace ns1; pub define class Client as pub val int n; end
             pub fnc three(): int { return 3; }",
        ),
        (
            "tools/inner/own.atto",
            "pub define class Inner as pub val int n; end",
        ),
    ];
    let source = "import fnc one from pkg '@acme.demo.tools';
        import fnc two from pkg '@acme.demo.tools';
        import class More from pkg '@acme.demo.tools';
        import class ns1.Client from pkg '@acme.demo.tools';
        import fnc ns1.three as t from pkg '@acme.demo.tools';
        pub fnc main(): int {
          return one() + two() + new More(10).n + new Client(20).n + t();
        }";
    assert_eq!(run_object(with_tools(source, &files).unwrap()), Some(36));
    for (import, message) in [
        ("fnc secret", "private fnc secret"),
        ("class Client", "use ns1.Client"),
        ("class ns1.More", "publishes no class ns1.More"),
        ("fnc More", "publishes no fnc More"),
        // `inner` is a namespace that the manifest does not name.
        ("class Inner", "publishes no class Inner"),
        ("class inner.Inner", "publishes no class inner.Inner"),
    ] {
        let source = format!(
            "import {import} from pkg '@acme.demo.tools';\npub fnc main(): int {{ return 1; }}"
        );
        let error = with_tools(&source, &files).unwrap_err();
        assert!(error.contains(message), "{import}: {error}");
    }
}

/// The object holds the message type as text, which a hot upgrade compares.
#[test]
fn actors_and_their_messages_come_from_other_files() {
    let message = "pub define enum Msg as Add { by: int }, Stop end";
    let worker = "pub define actor Worker as
        state { let int total = 0; }
        receive(ActorMail<Msg> mail): void using state.write {
          match mail.value over
            on Msg.Add as r -> { self.handle_state(critical-write |s| -> { s.total = s.total + r.by; }); }
            on Msg.Stop -> { return; }
          end
          return;
        }
      end";
    let main = "pub fnc main(): int {
        val w = spawn Worker(); w.send(Msg.Add { by: 2 }); return 0; }";
    let text = b"enum Msg{";
    let contract = |object: Vec<u8>| {
        let at = object.windows(text.len()).position(|part| part == text);
        let rest = object[at.expect("the contract")..].iter();
        rest.take_while(|byte| **byte != 0)
            .copied()
            .collect::<Vec<u8>>()
    };
    let one_file = compile_package(&format!("{message}\n{worker}\n{main}"), &[]).unwrap();
    let apart = [("msg.atto", message), ("worker.atto", worker)];
    let same_folder = compile_package(main, &apart).unwrap();
    let imported = format!(
        "import actor Worker from \"./worker.atto\";\nimport enum Msg from \"./msg.atto\";\n{main}"
    );
    let imported = compile_package(&imported, &apart).unwrap();
    let expected = contract(one_file);
    assert_eq!(contract(same_folder), expected);
    assert_eq!(contract(imported), expected);
    let hidden = worker.replace("pub define", "define");
    let source = format!("import actor Worker from \"./lib/w.atto\";\n{main}");
    let error = refused(&source, &[("lib/w.atto", &hidden), ("msg.atto", message)]);
    assert!(error.contains("private actor Worker"), "{error}");
}

#[test]
fn error_classes_are_imported_as_classes() {
    let shared = "pub define class Missing extends Error as pub val int id; end
        pub fnc find(int id): int { throw! new Missing(\"no\", id); }
        define class Near extends Error as end";
    let source = |imports: &[&str]| {
        let main = "try { return find(7); } catch (Gone e) { return e.id; }";
        program(imports, main)
    };
    let imports = ["class Missing as Gone", "fnc find"];
    assert_eq!(
        run_package(&source(&imports), &[("lib/s.atto", shared)]),
        Some(7)
    );
    // The program can extend and throw it under its own name.
    let extended = "import class Missing as Gone from \"./lib/s.atto\";
        define class Lost extends Gone as end
        fnc lost(): int { throw! new Lost(\"lost\", 4); }
        fnc gone(): int { throw! new Gone(\"gone\", 5); }
        pub fnc main(): int {
          try { return lost(); } catch (Gone e) {
            val int first = e.id;
            try { return gone(); } catch (Gone other) { return first * 10 + other.id; }
          }
        }";
    assert_eq!(run_package(extended, &[("lib/s.atto", shared)]), Some(45));
    let near = program(&["class Near"], "return 1;");
    let error = refused(&near, &[("lib/s.atto", shared)]);
    assert!(error.contains("Near"), "{error}");
}

#[test]
fn an_imported_generic_function_finds_its_type_arguments() {
    let shared = "pub define class Box<T> as pub val T item; end
        pub fnc same<T>(T value): T { return value; }
        pub fnc boxed<T>(T value): Box<T> { return new Box<T>(value); }
        pub fnc item_of<T>(Box<T> box): T { return box.item; }";
    for (imports, main, expected) in [
        (&["fnc same as id"][..], "return id(7);", 7),
        (
            &["fnc boxed", "fnc item_of as open"],
            "return open(boxed(5));",
            5,
        ),
        (
            &["class Box as Crate", "fnc item_of"],
            "return item_of(new Crate<int>(3));",
            3,
        ),
        (
            &["fnc same as id", "fnc boxed as wrap"],
            "val b = wrap(id(true)); if b.item do return 2; fi return 1;",
            2,
        ),
        (
            &["fnc same as id"],
            "if id(1.5) > 1.0 do return 2; fi return 1;",
            2,
        ),
    ] {
        let source = program(imports, main);
        let result = run_package(&source, &[("lib/s.atto", shared)]);
        assert_eq!(result, Some(expected), "{main}");
    }
}

#[test]
fn one_import_binds_several_names() {
    let main = "pub fnc main(): int {
        val C c = C.Blue;
        if c != C.Blue do return 0; fi
        return new Square(twice(1)).area() + id<int>(3);
    }";
    let files = [("lib/s.atto", SHARED)];
    for list in [
        "class Square, fnc (twice, same as id), enum Color as C",
        "([class Square], fnc [twice, same as id], enum Color as C,)",
        "// The library.\n  class Square, /* and */\n  (fnc twice, same as id),\n  enum [Color as C]\n ",
    ] {
        let source = format!("import {list} from \"./lib/s.atto\"; // one file\n{main}");
        assert_eq!(run_package(&source, &files), Some(7), "{list}");
    }
    let plain = "import fnc twice, same from \"./lib/s.atto\";
        pub fnc main(): int { return twice(same<int>(4)); }";
    assert_eq!(run_package(plain, &files), Some(8));
    // The file is read once, with what it imports itself.
    let outer = "import fnc twice, same from \"./s.atto\";
        pub fnc four(): int { return twice(2); }
        pub fnc five(): int { return same<int>(5); }";
    let files = [("lib/s.atto", SHARED), ("lib/o.atto", outer)];
    let source = "import fnc five, four from \"./lib/o.atto\";
        import fnc twice from \"./lib/s.atto\";
        pub fnc main(): int { return twice(four()) * 10 + five(); }";
    assert_eq!(run_package(source, &files), Some(85));
    for (list, reason) in [
        ("class Square, fnc twice, same", "needs a kind"),
        ("fnc twice, twice", "E_LINK_DUP_BINDING"),
        ("fnc twice, hidden", "private"),
        ("fnc twice, Square", "E_IMPORT"),
    ] {
        let source = format!("import {list} from \"./lib/s.atto\";\n{main}");
        let error = refused(&source, &files);
        assert!(error.contains(reason), "{list}: {error}");
    }
}

#[test]
fn modules_of_one_file_are_imported_together() {
    let library = "define module a as pub fnc one(): int { return 1; } end
        define module b.c as pub fnc two(): int { return 2; } end
        pub fnc three(): int { return 3; }";
    let source = "import module (a as first, b.c), fnc three from \"./lib/m.atto\";
        pub fnc main(): int { return first.one() * 100 + b.c.two() * 10 + three(); }";
    assert_eq!(run_package(source, &[("lib/m.atto", library)]), Some(123));
    let library = "define module m as pub fnc one(): int { return 1; } end
        pub type Count = int;";
    let source = "import module m, type Count from \"./lib/m.atto\";
        pub fnc main(): int { val Count n = m.one(); return n; }";
    assert_eq!(run_package(source, &[("lib/m.atto", library)]), Some(1));
}

#[test]
fn a_file_imports_many_names() {
    let program = |count: usize| {
        let library: String = (0..count)
            .map(|n| format!("pub fnc f{n}(): int {{ return {n}; }}\n"))
            .collect();
        let names: Vec<String> = (0..count).map(|n| format!("f{n}")).collect();
        let calls: Vec<String> = names.iter().map(|name| format!("{name}()")).collect();
        let source = format!(
            "import fnc {} from \"./lib/m.atto\";\npub fnc main(): int {{ return {}; }}",
            names.join(", "),
            calls.join(" + ")
        );
        (source, library)
    };
    let (source, library) = program(40);
    assert_eq!(run_package(&source, &[("lib/m.atto", &library)]), Some(780));
    let (source, library) = program(65);
    let error = refused(&source, &[("lib/m.atto", &library)]);
    assert!(error.contains("E_LINK_IMPORT_LIMIT"), "{error}");
}
