//! Extension methods (atto-spec extension-methods-v1): declaration, import by
//! name, calls, and what is refused.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile_package, run, run_package};

/// Extensions of int, one of them private, and a function.
const INTS: &str = "use namespace ints;
    pub extension mtd (int self) is_even(): bool { return self.half() * 2 == self; }
    pub extension mtd (self: int) add_twice(int amount): int { return self + twice(amount); }
    extension mtd (int self) half(): int { return Integer.div_trunc(self, 2); }
    pub fnc twice(int n): int { return n * 2; }";
const SHAPES: &str = "use namespace shapes;
    define pub class Point as
      pub let mut int x = 1;
      let int hidden = 7;
      pub constructor(int x) { self.x = x; }
      pub mtd get(): int { return self.x; }
      mtd secret(): int { return self.hidden; }
    end
    define pub enum Color as Red, Blue end
    define pub class Box<T> as pub val T item; end";
const POINTS: &str = "use namespace points;
    import class Point from \"./shapes.atto\";
    pub extension mtd (Point self) doubled(): int { return self.x * 2; }
    pub extension mtd (mut self: Point) move_by(int n): void { self.x = self.x + n; }";

fn main_with(before: &str, body: &str) -> String {
    format!("{before}\npub fnc main(): int {{ {body} }}")
}
fn refused(source: &str, files: &[(&str, &str)]) -> String {
    compile_package(source, files).expect_err(source)
}

#[test]
fn a_call_passes_its_receiver_first() {
    let source = "
        extension mtd (int self) plus(int other): int { return self + other; }
        extension mtd (bool self) flipped(): bool { return !self; }
        extension mtd (double self) whole(): bool { return self > 2.5; }
        extension mtd (int self) total(): int {
          if self < 1 do return 0; fi
          return self + (self - 1).total();
        }
        // `extension` alone is still an ordinary name.
        fnc extension(int n): int { return n + 1; }
        pub fnc main(): int {
          if true.flipped() do return 1; fi
          val d = 3.0;
          if !d.whole() do return 2; fi
          return 3.total().plus(5).plus(extension(30));
        }";
    assert_eq!(run(source), Some(42));
}

#[test]
fn an_import_by_name_activates_an_extension() {
    let files = [("lib/ints.atto", INTS)];
    for (import, body) in [
        (
            "import extension is_even, add_twice from \"./lib/ints.atto\";",
            "if 20.is_even() do return 20.add_twice(11); fi return 0;",
        ),
        (
            "import extension (is_even, add_twice as grow), fnc twice from \"./lib/ints.atto\";",
            "if 21.is_even() do return 0; fi return twice(1).grow(20);",
        ),
        // The name may belong to a function and to an extension of another type.
        (
            "import extension add_twice from \"./lib/ints.atto\";
             extension mtd (string self) add_twice(int n): int { return n; }
             fnc is_even(int n): int { return n; }",
            "return \"a\".add_twice(1) + 1.add_twice(19) + is_even(2);",
        ),
        (
            "import namespace ints from \"./lib/ints.atto\";",
            "if ints.is_even(4) do return ints.add_twice(2, 20); fi return 0;",
        ),
    ] {
        let source = main_with(import, body);
        assert_eq!(run_package(&source, &files), Some(42), "{source}");
    }
}

#[test]
fn an_extension_is_active_only_where_it_is_named() {
    let files = [("lib/ints.atto", INTS)];
    let import = "import extension is_even from \"./lib/ints.atto\";";
    for (before, body, code) in [
        (
            "import namespace ints from \"./lib/ints.atto\";",
            "if 4.is_even() do return 1; fi return 0;",
            "method",
        ),
        (import, "return 1.add_twice(2);", "method"),
        (
            import,
            "if is_even(4) do return 1; fi return 0;",
            "E_UNBOUND",
        ),
        (
            import,
            "if \"a\".is_even() do return 1; fi return 0;",
            "method",
        ),
        (import, "if 4.is_even(1) do return 1; fi return 0;", "arity"),
        (import, "val f = 4.is_even; return 0;", "E_UNSUPPORTED"),
        (
            "import extension half from \"./lib/ints.atto\";",
            "return 1;",
            "E_PRIVATE",
        ),
        (
            "import namespace ints from \"./lib/ints.atto\";",
            "return ints.half(4);",
            "E_PRIVATE",
        ),
        (
            "import extension odd from \"./lib/ints.atto\";",
            "return 1;",
            "E_UNBOUND",
        ),
        (
            "import extension twice from \"./lib/ints.atto\";",
            "return 1;",
            "E_IMPORT_KIND",
        ),
        (
            "import fnc is_even from \"./lib/ints.atto\";",
            "return 1;",
            "E_IMPORT_KIND",
        ),
        (
            "import extension is_even as call from \"./lib/ints.atto\";",
            "return 1;",
            "E_EXTENSION_SHADOWS_MEMBER",
        ),
        (
            "import extension is_even from \"./lib/ints.atto\";
             extension mtd (int self) is_even(): bool { return true; }",
            "return 1;",
            "E_DUPLICATE",
        ),
    ] {
        let source = main_with(before, body);
        let error = refused(&source, &files);
        assert!(error.contains(code), "{source}\n{error}");
    }
}

#[test]
fn files_of_one_folder_keep_their_own_extensions() {
    let source = "import fnc twice from \"./middle.atto\";
        import extension step from \"./tens.atto\";
        pub fnc main(): int { return twice(10).step(); }";
    let files = [
        (
            "leaf.atto",
            "pub extension mtd (int self) step(): int { return self + 1; }",
        ),
        (
            "tens.atto",
            "pub extension mtd (int self) step(): int { return self * 10; }",
        ),
        (
            "middle.atto",
            "import extension step from \"./leaf.atto\";
             pub fnc twice(int n): int { return n.step().step(); }",
        ),
    ];
    assert_eq!(run_package(source, &files), Some(120));
    let quiet = source.replace("import extension step from \"./tens.atto\";", "");
    assert!(refused(&quiet, &files).contains("method"));
    let indirect = source.replace("./tens.atto", "./middle.atto");
    assert!(refused(&indirect, &files).contains("E_UNBOUND"));
}

#[test]
fn a_file_can_publish_an_extension_of_another() {
    let source = main_with(
        "import extension even from \"./index.atto\";",
        "if 4.even() do return 42; fi return 0;",
    );
    let index = "export pub extension is_even as even from \"./lib/ints.atto\";";
    let files = [("index.atto", index), ("lib/ints.atto", INTS)];
    assert_eq!(run_package(&source, &files), Some(42));
    // An export line gives an extension its visibility.
    let ints = "use namespace ints;
        export pub extension next;
        extension mtd (int self) next(): int { return self + 1; }";
    let source = main_with(
        "import extension next from \"./lib/ints.atto\";",
        "return 41.next();",
    );
    assert_eq!(run_package(&source, &[("lib/ints.atto", ints)]), Some(42));
    let hidden = ints.replace("export pub extension next;", "");
    assert!(refused(&source, &[("lib/ints.atto", &hidden)]).contains("E_PRIVATE"));
    let hidden = hidden.replace("extension mtd", "internal extension mtd");
    let hidden = hidden.replace("use namespace ints;", "");
    assert!(refused(&source, &[("lib/ints.atto", &hidden)]).contains("E_PRIVATE"));
}

#[test]
fn a_receiver_is_lent_like_that_of_a_method() {
    let files = [("shapes.atto", SHAPES), ("points.atto", POINTS)];
    let before = "import class Point, enum Color from \"./shapes.atto\";
        import extension doubled, move_by from \"./points.atto\";
        import namespace points from \"./points.atto\";
        extension mtd (Color self) code(): int { if self == Color.Blue do return 2; fi return 1; }
        // A private member of the class does not take the name.
        extension mtd (Point self) secret(): int { return self.get(); }
        extension mtd (mut self: Point) add(int n): int { self.move_by(n); return self.x; }
        fnc both(mut Point p): int { p.move_by(1); return p.doubled(); }";
    for (body, expected) in [
        (
            "val p = new Point(20); p.move_by(1); return p.doubled();",
            42,
        ),
        ("return new Point(21).doubled();", 42),
        (
            "val p = new Point(20); points.move_by(borrow! p, 1); return points.doubled(p);",
            42,
        ),
        ("val p = new Point(20); return both(borrow! p);", 42),
        ("val p = new Point(20); return p.add(1) + p.secret();", 42),
        ("val Color c = Color.Blue; return c.code() + 40;", 42),
    ] {
        let source = main_with(before, body);
        assert_eq!(run_package(&source, &files), Some(expected), "{body}");
    }
    for (body, code) in [
        ("const p = new Point(1); p.move_by(1); return p.x;", "E_"),
        (
            "val p = new Point(1); val q = take! p; return p.doubled() + q.x;",
            "use after move",
        ),
    ] {
        let source = main_with(before, body);
        let error = refused(&source, &files);
        assert!(error.contains(code), "{body}\n{error}");
    }
    for extension in [
        "extension mtd (Point self) set_x(int n): void { self.x = n; }",
        "extension mtd (Point self) kept(): Point { return self; }",
        "extension mtd (mut self: Point) kept(): Point { return self; }",
        "extension mtd (Point self) peek(): int { return self.hidden; }",
        "extension mtd (int self) add(): void { self = 1; }",
    ] {
        let import = "import class Point from \"./shapes.atto\";";
        let source = main_with(&format!("{import}\n{extension}"), "return 1;");
        refused(&source, &files);
    }
}

#[test]
fn a_declaration_has_a_plain_receiver_and_a_free_name() {
    let files = [("shapes.atto", SHAPES)];
    let import = "import class Point, Box from \"./shapes.atto\";
        define class Own as pub val int x; end
        define interface Shape as area(): int; end
        define actor Worker as
          susp receive(ActorMail<String> mail): void { return; }
        end";
    for (extension, code) in [
        (
            "extension mtd (Own self) f(): int { return 1; }",
            "E_EXTENSION_OWNED",
        ),
        (
            "extension mtd (Shape self) f(): int { return 1; }",
            "E_EXTENSION_RECEIVER",
        ),
        (
            "extension mtd (Worker self) f(): int { return 1; }",
            "E_EXTENSION_RECEIVER",
        ),
        (
            "extension mtd (Box<int> self) f(): int { return 1; }",
            "E_EXTENSION_RECEIVER",
        ),
        (
            "extension mtd (Array<int> self) f(): int { return 1; }",
            "E_EXTENSION_RECEIVER",
        ),
        (
            "type Ints = Array<int>; extension mtd (Ints self) f(): int { return 1; }",
            "E_EXTENSION_RECEIVER",
        ),
        (
            "extension mtd (mut self: int) f(): int { return 1; }",
            "E_EXTENSION_RECEIVER",
        ),
        (
            "extension mtd (mut self: string) f(): int { return 1; }",
            "E_EXTENSION_RECEIVER",
        ),
        (
            "extension mtd (Point self) x(): int { return 1; }",
            "E_EXTENSION_SHADOWS_MEMBER",
        ),
        (
            "extension mtd (Point self) get(int n): int { return n; }",
            "E_EXTENSION_SHADOWS_MEMBER",
        ),
        (
            "extension mtd (string self) trim(): int { return 1; }",
            "E_EXTENSION_SHADOWS_MEMBER",
        ),
        (
            "extension mtd (int self) receive(): int { return 1; }",
            "E_EXTENSION_SHADOWS_MEMBER",
        ),
        (
            "extension mtd (int self) f<T>(T n): int { return 1; }",
            "E_UNSUPPORTED",
        ),
        (
            "extension mtd (int value) f(): int { return 1; }",
            "receiver",
        ),
        ("extension mtd (int) f(): int { return 1; }", "receiver"),
        (
            "extension mtd (int self) f(): int { return 1; }
             extension mtd (string self) f(): int { return 1; }",
            "E_DUPLICATE",
        ),
        (
            "extension mtd (int self) f(): int { return 1; } fnc f(int a, int b): int { return a; }",
            "E_DUPLICATE",
        ),
    ] {
        let source = main_with(&format!("{import}\n{extension}"), "return 1;");
        let error = refused(&source, &files);
        assert!(error.contains(code), "{extension}\n{error}");
    }
}

/// atto-spec decisions/2027-01-02-struct-fields-are-public.md. `let` decides
/// who may write a field, and only `private` or `pub[pkg]` hides one.
#[test]
fn struct_fields_are_public_and_class_fields_are_private() {
    let dots = "use namespace dots;
        define pub struct Dot as let int x; int y; end
        define pub struct Half as int shown; private int kept; end
        define pub class Box as
          val int kept;
          pub constructor(int kept) { self.kept = kept; }
        end
        pub fnc half(): Half { return Half{shown: 1, kept: 2}; }";
    let steps = "use namespace steps;
        import struct Dot from \"./dots.atto\";
        pub extension mtd (Dot self) sum(): int { return self.x + self.y; }
        pub extension mtd (mut self: Dot) move_by(int n): void { self.x = self.x + n; }
        pub extension mtd (Dot self) moved(int n): Dot { return Dot{x: self.x + n, y: self.y}; }";
    let files = [("dots.atto", dots), ("steps.atto", steps)];
    let import = "import struct Dot, struct Half, class Box, fnc half from \"./dots.atto\";
        import extension sum, move_by, moved from \"./steps.atto\";";
    let source = main_with(
        import,
        "let mut d = Dot{x: 1, y: 2}; d.move_by(10); d.x = d.x + 20;
         val h = half(); return d.moved(5).sum() + d.y + h.shown;",
    );
    assert_eq!(run_package(&source, &files), Some(41));
    for (body, message) in [
        ("let mut d = Dot{x: 1, y: 2}; d.y = 3; return 0;", "fixed"),
        ("val h = half(); return h.kept;", "private field"),
        ("val h = Half{shown: 1, kept: 2}; return 0;", "private"),
        ("val b = new Box(3); return b.kept;", "private field"),
    ] {
        let found = refused(&main_with(import, body), &files);
        assert!(found.contains(message), "{body}: {found}");
    }
}
