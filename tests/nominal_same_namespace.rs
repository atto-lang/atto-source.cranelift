//! Files of one namespace see each other's top-level declarations, except
//! those marked `internal` (atto-spec 2026-12-31-same-namespace-access).
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile_package, run_package};

const IMPORT: &str = "import namespace s from \"./s.atto\";";

fn program(import: &str, main: &str) -> String {
    format!("{import}\npub fnc main(): int {{ {main} }}")
}

/// Compiles a program that must be refused and returns the message.
fn refused(source: &str, files: &[(&str, &str)]) -> String {
    compile_package(source, files).expect_err(source)
}

#[test]
fn unmarked_declarations_are_shared() {
    let shared = "
        fnc twice(int n): int { return n * 2; }
        fnc same<T>(T value): T { return value; }
        define class Square as
          val int side;
          pub area(): int { return self.side * self.side; }
          static fnc corners(): int { return 4; }
          pub static fnc edges(): int { return s_edges(); }
        end
        fnc s_edges(): int { return 4; }
        define interface Shape as area(): int; end
        define enum Color as Red, Blue end
        define class Box<T> as pub val T item; end";
    for (main, expected) in [
        ("return s.twice(21);", 42),
        ("return s.same<int>(7);", 7),
        ("val s.Square q = new s.Square(6); return q.area();", 36),
        ("return s.Square.edges();", 4),
        ("val s.Box<int> b = new s.Box<int>(5); return b.item;", 5),
        (
            "val s.Color c = s.Color.Blue; if c == s.Color.Blue do return 3; fi return 1;",
            3,
        ),
    ] {
        let source = program(IMPORT, main);
        assert_eq!(
            run_package(&source, &[("s.atto", shared)]),
            Some(expected),
            "{main}"
        );
    }
    let shape = "import namespace s from \"./s.atto\";
        define class Dot implements s.Shape as pub area(): int { return 9; } end
        pub fnc main(): int { val s.Shape d = new Dot(); return d.area(); }";
    assert_eq!(run_package(shape, &[("s.atto", shared)]), Some(9));
    // A class member without `pub` stays private.
    let source = program(IMPORT, "return s.Square.corners();");
    assert!(refused(&source, &[("s.atto", shared)]).contains("private static method"));
}

#[test]
fn a_named_namespace_spans_folders() {
    let helper = "use namespace shapes; fnc twice(int n): int { return n * 2; }";
    let source = "use namespace shapes;
        import namespace shapes as s from \"./deep/s.atto\";
        pub fnc main(): int { return s.twice(4); }";
    assert_eq!(run_package(source, &[("deep/s.atto", helper)]), Some(8));
    let bare = "use namespace shapes; pub fnc main(): int { return twice(4); }";
    assert_eq!(run_package(bare, &[("deep/s.atto", helper)]), Some(8));
}

#[test]
fn other_namespaces_and_internal_names_are_not_shared() {
    let plain = "fnc twice(int n): int { return n * 2; }";
    let call = "return s.twice(21);";
    let from = |path: &str| program(&format!("import namespace s from \"{path}\";"), call);
    let own_scope = format!("use file namespace;\n{plain}");
    let internal = "internal fnc twice(int n): int { return n * 2; }";
    for (source, file, text) in [
        // A child folder is a namespace of its own.
        (from("./child/s.atto"), "child/s.atto", plain),
        (from("./s.atto"), "s.atto", own_scope.as_str()),
        (
            format!("use file namespace;\n{}", from("./s.atto")),
            "s.atto",
            plain,
        ),
        (from("./s.atto"), "s.atto", internal),
    ] {
        let error = refused(&source, &[(file, text)]);
        assert!(
            error.contains("private imported function"),
            "{file} {text}: {error}"
        );
    }
    for declaration in [
        "internal define class Hidden as pub val int n; end",
        "internal define interface Hidden as n(): int; end",
        "internal define enum Hidden as One, Two end",
        "internal class Hidden as pub val int n; end",
        "internal define class Hidden<T> as pub val T n; end",
    ] {
        let name = if declaration.contains("<T>") {
            "s.Hidden<int>"
        } else {
            "s.Hidden"
        };
        let source = format!(
            "{IMPORT}\nfnc f({name} h): int {{ return 1; }}\npub fnc main(): int {{ return 1; }}"
        );
        let error = refused(&source, &[("s.atto", declaration)]);
        assert!(error.contains("private"), "{declaration}: {error}");
    }
}

#[test]
fn internal_works_in_its_own_file() {
    let shared = "internal fnc secret(): int { return 40; }
        internal define class Pair as pub val int n; end
        pub fnc answer(): int { val p = new Pair(1); return secret() + p.n; }";
    // The other file has an `internal` function of the same name.
    let own = "internal define module m as pub fnc one(): int { return 1; } end
        internal fnc secret(): int { return 0; }";
    let source = format!(
        "{IMPORT}\n{own}\npub fnc main(): int {{ return s.answer() + secret() + m.one(); }}"
    );
    assert_eq!(run_package(&source, &[("s.atto", shared)]), Some(42));
    for bad in [
        "internal pub fnc f(): int { return 1; }",
        "internal define pub class C as pub val int n; end",
        "internal mtd (C c) f(): int { return 1; }",
        "pub internal fnc f(): int { return 1; }",
        "define module m as internal fnc f(): int { return 1; } end",
    ] {
        let source = format!("{bad}\npub fnc main(): int {{ return 1; }}");
        refused(&source, &[]);
    }
}

#[test]
fn one_namespace_holds_a_name_once() {
    let source = |own: &str| format!("{IMPORT}\n{own}\npub fnc main(): int {{ return 1; }}");
    for (own, other) in [
        (
            "fnc f(int n): int { return n; }",
            "fnc f(int m): int { return 0; }",
        ),
        (
            "fnc f(int n): int { return n; }",
            "pub fnc f(int n): int { return n; }",
        ),
        (
            "internal fnc f(int n): int { return n; }",
            "fnc f(int n): int { return n; }",
        ),
        (
            "define class C as pub val int n; end",
            "define pub class C as pub val int n; end",
        ),
        (
            "define class C as pub val int n; end",
            "define enum C as One, Two end",
        ),
        ("", "pub fnc main(): int { return 2; }"),
    ] {
        let error = refused(&source(own), &[("s.atto", other)]);
        assert!(error.contains("E_DUPLICATE_NAME"), "{own} {other}: {error}");
        assert!(error.contains("s.atto"), "{error}");
        // A file on its own shares no names.
        let alone = format!("use file namespace;\n{other}");
        compile_package(&source(own), &[("s.atto", &alone)]).expect(own);
    }
    for (own, other) in [
        (
            "fnc f(int n): int { return n; }",
            "fnc f(bool b): int { return 0; }",
        ),
        (
            "internal fnc f(): int { return 1; }",
            "internal fnc f(): int { return 2; }",
        ),
    ] {
        compile_package(&source(own), &[("s.atto", other)]).expect(own);
    }
    // Two files that the program imports from elsewhere share a namespace too.
    let both = "import namespace a from \"./sub/a.atto\";
        import namespace b from \"./sub/b.atto\";
        pub fnc main(): int { return a.f() + b.f(); }";
    let file = "pub fnc f(): int { return 1; }";
    let error = refused(both, &[("sub/a.atto", file), ("sub/b.atto", file)]);
    assert!(error.contains("E_DUPLICATE_NAME"), "{error}");
}

/// Runs `main` beside `s.atto`, without an import.
fn beside(shared: &str, source: &str) -> Option<i64> {
    run_package(source, &[("s.atto", shared)])
}

#[test]
fn no_import_is_needed() {
    let shared = "
        fnc twice(int n): int { return n * 2; }
        fnc same<T>(T value): T { return value; }
        define class Square as
          val int side;
          pub area(): int { return self.side * self.side; }
          pub static fnc edges(): int { return 4; }
        end
        define interface Shape as area(): int; end
        define enum Color as Red, Blue end
        define enum Mark as Plain { color: Color }, Empty end
        define class Box<T> as pub val T item; end
        type Side = Square;
        type Crate = Box<Square>;
        type Number = int;
        internal type Hidden = bool;";
    for (main, expected) in [
        ("return twice(21);", 42),
        ("return same<int>(7);", 7),
        ("val Square q = new Square(6); return q.area();", 36),
        ("return Square.edges();", 4),
        ("val Box<int> b = new Box<int>(5); return b.item;", 5),
        (
            "val Box<Square> b = new Box<Square>(new Square(3)); return b.item.area();",
            9,
        ),
        ("val Side q = new Side(6); return q.area();", 36),
        (
            "val Crate b = new Crate(new Square(2)); return b.item.area();",
            4,
        ),
        ("val Number n = 3; return n;", 3),
        (
            "val Color c = Color.Blue; if c == Color.Blue do return 3; fi return 1;",
            3,
        ),
    ] {
        assert_eq!(beside(shared, &program("", main)), Some(expected), "{main}");
    }
    // Every place that names a type.
    let source = "
        define class Dot implements Shape as pub area(): int { return 9; } end
        define class Pair as pub val Square left; pub val Color color; end
        define enum Own as Of { mark: Mark }, Nothing end
        fnc area_of(Shape s): int { return s.area(); }
        pub fnc main(): int {
          val p = new Pair(new Square(2), Color.Red);
          val Own own = Own.Of { mark: Mark.Empty };
          if own == Own.Nothing do return 0; fi
          return area_of(new Dot()) + p.left.area();
        }";
    assert_eq!(beside(shared, source), Some(13));
}

#[test]
fn files_of_a_namespace_use_each_other() {
    // `b` needs `c`, and `c` uses the program's own file.
    let source = "define class Base as pub val int n; end
        pub fnc main(): int { return b(1); }";
    let files = [
        ("b.atto", "fnc b(int n): int { return c(new Base(n)) + 1; }"),
        ("c.atto", "fnc c(Base base): int { return base.n + 10; }"),
        // Another program of the folder, and a file that nothing needs.
        ("other.atto", "pub fnc main(): int { return 0; }"),
        ("broken.atto", "fnc unused( {"),
    ];
    assert_eq!(run_package(source, &files), Some(12));
    // A module in the file sees the namespace, and does not pass it on.
    let module = |main: &str| {
        format!(
            "define module m as pub fnc three(): int {{ return c(new Base(3)); }} end
            define class Base as pub val int n; end
            pub fnc main(): int {{ return {main}; }}"
        )
    };
    assert_eq!(run_package(&module("m.three()"), &files), Some(13));
    let error = refused(&module("m.c(new Base(1)) + c(new Base(1))"), &files);
    assert!(error.contains("private imported function"), "{error}");
}

#[test]
fn an_imported_file_uses_its_own_folder() {
    let files = [
        (
            "deep/s.atto",
            "pub fnc four(): int { return twice(new Two(2)); }",
        ),
        (
            "deep/t.atto",
            "define class Two as pub val int n; end
             fnc twice(Two two): int { return two.n * 2; }",
        ),
    ];
    let import = "import namespace s from \"./deep/s.atto\";";
    assert_eq!(
        run_package(&program(import, "return s.four();"), &files),
        Some(4)
    );
    // The folder's names do not reach the parent folder.
    for main in ["return twice(s.four());", "val Two t = s.four(); return 1;"] {
        let error = refused(&program(import, main), &files);
        assert!(error.contains("unknown"), "{main}: {error}");
    }
}

#[test]
fn what_another_file_cannot_use_without_an_import() {
    let plain = "fnc twice(int n): int { return n * 2; }";
    let call = program("", "return twice(21);");
    let alone = format!("use file namespace;\n{call}");
    for (source, file, text) in [
        (&call, "child/s.atto", plain.to_owned()),
        (&call, "s.atto", format!("internal {plain}")),
        (&call, "s.atto", format!("use file namespace;\n{plain}")),
        (&call, "s.atto", format!("namespace other;\n{plain}")),
        (&alone, "s.atto", plain.to_owned()),
        (&call, "child/.atto.pkg.toml", "[package]\n".into()),
        (
            &call,
            "s.atto",
            format!("define class C as {plain} end").replace("fnc twice", "twice"),
        ),
    ] {
        let error = refused(source, &[(file, &text)]);
        assert!(error.contains("unknown function"), "{file} {text}: {error}");
    }
    // `main` belongs to its program.
    let source = "fnc helper(): int { return main(); }";
    let error = refused(source, &[("s.atto", "pub fnc main(): int { return 1; }")]);
    assert!(error.contains("main"), "{error}");
}

#[test]
fn a_file_s_own_names_come_first() {
    let shared = "fnc twice(int n): int { return n * 2; }
        internal define class Base as pub val int n; end
        fnc ten(): int { return new Base(10).n; }";
    let source = "internal define interface Base as n(): int; end
        define class Own implements Base as pub n(): int { return 5; } end
        fnc n_of(Base b): int { return b.n(); }
        pub fnc main(): int { return n_of(new Own()) + ten(); }";
    assert_eq!(beside(shared, source), Some(15));
    // The name is declared twice as soon as both files are read.
    let source = "fnc twice(int n): int { return n; }
        pub fnc main(): int { return twice(1) + ten(); }";
    let error = refused(source, &[("s.atto", shared)]);
    assert!(error.contains("E_DUPLICATE_NAME"), "{error}");
    // The message names the files that were read.
    let source = program("", "return twice(true);");
    let error = refused(&source, &[("s.atto", shared)]);
    assert!(error.contains("also read for the namespace"), "{error}");
}

#[test]
fn type_aliases_are_declarations() {
    let source = program(IMPORT, "val Number n = 4; return n;");
    for (shared, expected) in [
        ("type Number = int;", None),
        ("internal type Number = int;", Some("unknown class")),
        ("internal define type Number as int;", Some("unknown class")),
    ] {
        match expected {
            None => assert_eq!(run_package(&source, &[("s.atto", shared)]), Some(4)),
            Some(message) => {
                let error = refused(&source, &[("s.atto", shared)]);
                assert!(error.contains(message), "{shared}: {error}");
            }
        }
    }
    let own =
        |kind: &str| format!("{IMPORT}\n{kind} Number = int;\npub fnc main(): int {{ return 1; }}");
    let error = refused(&own("type"), &[("s.atto", "type Number = bool;")]);
    assert!(error.contains("E_DUPLICATE_NAME"), "{error}");
    let error = refused(&own("type"), &[("s.atto", "define class Number as end")]);
    assert!(error.contains("E_DUPLICATE_NAME"), "{error}");
    let internal = own("internal type");
    assert_eq!(
        run_package(&internal, &[("s.atto", "internal type Number = bool;")]),
        Some(1)
    );
    // Two files cannot hide a cycle.
    let source = "type A = B; pub fnc main(): int { val A a = 1; return a; }";
    let error = refused(source, &[("s.atto", "type B = A;")]);
    assert!(error.contains("refers to itself"), "{error}");
    // An alias does not open a private type of a module.
    let module = "define module m as class Secret as pub val int n; end end";
    let shared = "import module m from \"./deep/m.atto\";\n        type Open = m.Secret;";
    let source = "fnc f(Open o): int { return o.n; } pub fnc main(): int { return 1; }";
    let error = refused(source, &[("s.atto", shared), ("deep/m.atto", module)]);
    assert!(error.contains("private"), "{error}");
}

#[test]
fn a_thread_starts_a_function_of_another_file() {
    let source = |import: &str, entry: &str| {
        format!(
            "{import}
            define module m as pub fnc one(int n): int {{ return n; }} end
            pub susp fnc main(): int {{
              return await thread.create({entry}, 21).run().join();
            }}"
        )
    };
    let shared = "fnc twice(int n): int { return n * 2; }
        pub fnc open(int n): int { return n; }
        internal fnc hidden(int n): int { return n; }";
    let files = [("s.atto", shared)];
    for (import, entry) in [("", "twice"), (IMPORT, "s.twice"), (IMPORT, "s.open")] {
        compile_package(&source(import, entry), &files).unwrap();
    }
    for (import, entry) in [("", "hidden"), (IMPORT, "s.hidden"), ("", "m.open")] {
        let error = refused(&source(import, entry), &files);
        assert!(error.contains("E_THREAD: a thread starts"), "{error}");
    }
}

#[test]
fn error_classes_follow_the_same_rules() {
    let shared = "define class Missing extends Error as pub val int id; end
        fnc find(int id): int { throw! new Missing(\"no\", id); }";
    let caught = "try { return s.find(7); } catch (s.Missing e) { return e.id; }";
    let source = program(IMPORT, caught);
    assert_eq!(run_package(&source, &[("s.atto", shared)]), Some(7));
    let hidden = shared.replacen("define", "internal define", 1);
    assert!(refused(&source, &[("s.atto", &hidden)]).contains("private class Missing"));
    let twice = program(
        &format!("{IMPORT}\ndefine class Missing extends Error as end"),
        "return 1;",
    );
    assert!(refused(&twice, &[("s.atto", shared)]).contains("E_DUPLICATE_NAME: Missing"));
}

#[test]
fn error_classes_need_no_import() {
    let shared = "define class Missing extends Error as pub val int id; end
        type Absent = Missing;
        fnc find(int id): int { throw! new Missing(\"no\", id); }";
    let source = "define class Gone extends Missing as end
        fnc lost(): int { throw! new Gone(\"gone\", 5); }
        fnc made(): int { throw! new Absent(\"made\", 3); }
        fnc id_of(int at): int {
          try {
            if at == 0 do return find(7); fi
            if at == 1 do return lost(); fi
            return made();
          } catch (Missing e) { return e.id; }
        }
        pub fnc main(): int { return id_of(0) * 100 + id_of(1) * 10 + id_of(2); }";
    assert_eq!(beside(shared, source), Some(753));
    let hidden = shared.replacen("define", "internal define", 1);
    let source = program(
        "",
        "try { return find(7); } catch (Missing e) { return 1; }",
    );
    let error = refused(&source, &[("s.atto", &hidden)]);
    assert!(error.contains("unknown class"), "{error}");
}

#[test]
fn type_arguments_are_found_across_files() {
    let shared = "define class Box<T> as pub val T item; end
        define interface Holds<T> as held(): T; end
        define class Cup implements Holds<int> as pub held(): int { return 6; } end
        fnc same<T>(T value): T { return value; }
        fnc boxed<T>(T value): Box<T> { return new Box<T>(value); }
        fnc item_of<T>(Box<T> box): T { return box.item; }
        fnc held_by<T>(Holds<T> holder): T { return holder.held(); }
        fnc twice_boxed<T>(T value): Box<T> { return boxed(same(value)); }";
    for (main, expected) in [
        ("return same(7);", 7),
        ("return item_of(boxed(5));", 5),
        ("return item_of(twice_boxed(4));", 4),
        ("return item_of(new Box<int>(3));", 3),
        ("return held_by(new Cup());", 6),
        (
            "val b = boxed(same(true)); if b.item do return 2; fi return 1;",
            2,
        ),
        (
            "val b = boxed(same(1.5)); if b.item > 1.0 do return 2; fi return 1;",
            2,
        ),
    ] {
        assert_eq!(beside(shared, &program("", main)), Some(expected), "{main}");
    }
    // The generic function and the type it names are in different files.
    let files = [
        (
            "s.atto",
            "fnc item_of<T>(Box<T> box): T { return box.item; }",
        ),
        ("t.atto", "define class Box<T> as pub val T item; end"),
    ];
    let source = program("", "return item_of(new Box<int>(8));");
    assert_eq!(run_package(&source, &files), Some(8));
}

#[test]
fn modules_need_no_import() {
    // One module, several modules, and modules beside other declarations.
    let files = [
        (
            "one.atto",
            "define module one as
               pub fnc next(int n): int { return two.twice(n) + 1; }
               pub define class Item as pub val int n; end
             end",
        ),
        (
            "two.atto",
            "define module two as pub fnc twice(int n): int { return n * 2; } end
             define pub module net.http as pub fnc port(): int { return base() + 80; } end
             fnc base(): int { return 8000; }",
        ),
        ("broken.atto", "define module other as fnc unused( { end"),
    ];
    for (main, expected) in [
        ("return one.next(4);", 9),
        ("return two.twice(4);", 8),
        ("return net.http.port();", 8080),
        ("val one.Item item = new one.Item(6); return item.n;", 6),
        ("return base() + two.twice(1);", 8002),
    ] {
        let found = run_package(&program("", main), &files);
        assert_eq!(found, Some(expected), "{main}");
    }
    // An import of a module is accepted beside it, also under another name.
    for import in [
        "import module two from \"./two.atto\";",
        "import module two as double_it from \"./two.atto\";",
        "import fnc base from \"./two.atto\";",
    ] {
        let source = program(import, "return two.twice(base());");
        assert_eq!(run_package(&source, &files), Some(16000), "{import}");
    }
    let source = program(
        "import module two as pair from \"./two.atto\";",
        "return pair.twice(3);",
    );
    assert_eq!(run_package(&source, &files), Some(6));
}

#[test]
fn what_a_module_of_another_file_keeps_to_itself() {
    let module = "define module m as
          pub fnc open(): int { return hidden(); }
          fnc hidden(): int { return 3; }
        end";
    let open = program("", "return m.open();");
    assert_eq!(beside(module, &open), Some(3));
    let error = refused(&program("", "return m.hidden();"), &[("s.atto", module)]);
    assert!(error.contains("private imported function"), "{error}");
    // No other namespace sees the module, and `internal` hides it.
    let internal = module.replacen("define", "internal define", 1);
    let alone = format!("use file namespace;\n{module}");
    for (file, text) in [
        ("child/s.atto", module),
        ("s.atto", &internal),
        ("s.atto", &alone),
    ] {
        refused(&open, &[(file, text)]);
    }
    let both = format!("{internal}\nfnc other(): int {{ return m.open(); }}");
    let source = program("", "return other();");
    assert_eq!(beside(&both, &source), Some(3));
    refused(
        &program("", "return other() + m.open();"),
        &[("s.atto", &both)],
    );
    // A module does not pass on the modules it sees.
    let outer = "define module outer as pub fnc run(): int { return m.open(); } end";
    let files = [("s.atto", module), ("o.atto", outer)];
    let source = program("", "return outer.run();");
    assert_eq!(run_package(&source, &files), Some(3));
    refused(&program("", "return outer.m.open();"), &files);
}

#[test]
fn a_module_name_is_unique_in_its_namespace() {
    let module = "define module m as pub fnc one(): int { return 1; } end";
    let source = program("", "return m.one();");
    let error = refused(&source, &[("s.atto", module), ("t.atto", module)]);
    assert!(error.contains("E_DUPLICATE_MODULE"), "{error}");
    let class = "define class m as pub val int n; end";
    let error = refused(&source, &[("s.atto", module), ("t.atto", class)]);
    assert!(error.contains("E_DUPLICATE_NAME: m"), "{error}");
    // The program's own module comes first and hides an `internal` one.
    let own = format!(
        "{}\n{source}",
        module.replacen("define", "internal define", 1)
    );
    let other = "internal define module m as pub fnc one(): int { return 2; } end
        fnc ten(): int { return m.one() * 10; }";
    let own = own.replace("m.one();", "m.one() + ten();");
    assert_eq!(beside(other, &own), Some(21));
}
