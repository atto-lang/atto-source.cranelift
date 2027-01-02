//! `import default as x from pkg '...'` and `import http from pkg '...'` bind a
//! published namespace of another package, with the names that its files publish
//! from others (atto-spec default-namespace-and-reexports-v1).
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile_package, run_object, run_package};
use std::{collections::BTreeMap, iter::Peekable, str::Chars};

/// The acceptance cases of the specification, unchanged.
const CASES: &str = include_str!("fixtures/default-namespace-and-reexports-v1.json");

#[derive(Debug)]
enum Json {
    Text(String),
    List(Vec<Json>),
    Map(BTreeMap<String, Json>),
    Word,
}
impl Json {
    fn read(text: &mut Peekable<Chars<'_>>) -> Self {
        let blank = |c: &char| c.is_whitespace() || matches!(c, ',' | ':');
        while text.next_if(blank).is_some() {}
        match text.next().expect("a value") {
            '"' => {
                let mut read = String::new();
                loop {
                    match text.next().expect("a closing quote") {
                        '"' => return Self::Text(read),
                        '\\' => read.push(match text.next().expect("an escape") {
                            'n' => '\n',
                            c @ ('"' | '\\' | '/') => c,
                            c => panic!("escape {c}"),
                        }),
                        c => read.push(c),
                    }
                }
            }
            open @ ('[' | '{') => {
                let mut items = Vec::new();
                loop {
                    while text.next_if(blank).is_some() {}
                    if text.next_if(|c| matches!(c, ']' | '}')).is_some() {
                        break;
                    }
                    items.push(Self::read(text));
                }
                if open == '[' {
                    return Self::List(items);
                }
                let mut map = BTreeMap::new();
                let mut items = items.into_iter();
                while let (Some(Self::Text(key)), Some(value)) = (items.next(), items.next()) {
                    map.insert(key, value);
                }
                Self::Map(map)
            }
            _ => {
                while text.next_if(|c| c.is_ascii_alphanumeric()).is_some() {}
                Self::Word
            }
        }
    }
    fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Map(map) => map.get(key),
            _ => None,
        }
    }
    fn text(&self, key: &str) -> &str {
        match self.get(key) {
            Some(Self::Text(text)) => text,
            _ => "",
        }
    }
    fn texts(&self, key: &str) -> Vec<(&str, &str)> {
        let Some(Self::Map(map)) = self.get(key) else {
            return Vec::new();
        };
        let keys = map.keys().map(String::as_str);
        keys.map(|key| (key, self.get_in(map, key))).collect()
    }
    fn get_in<'a>(&self, map: &'a BTreeMap<String, Json>, key: &str) -> &'a str {
        match &map[key] {
            Self::Text(text) => text,
            other => panic!("{other:?}"),
        }
    }
}

const APP: &str = "[package]\nname = \"@acme.demo.app\"\nversion = \"1.0.0\"\n\
                   [dependencies]\n\"@acme.bar.baz\" = { path = \"./baz\" }\n";

fn compile(
    source: &str,
    namespaces: &[(&str, &str)],
    files: &[(&str, &str)],
) -> Result<Vec<u8>, String> {
    let mut manifest =
        "[package]\nname = \"@acme.bar.baz\"\nversion = \"1.0.0\"\n[namespaces]\n".to_owned();
    for (name, path) in namespaces {
        manifest += &format!("\"{name}\" = \"{path}\"\n");
    }
    let files: Vec<_> = files
        .iter()
        .map(|(name, text)| (format!("baz/{name}"), *text))
        .collect();
    let mut all = vec![
        (".atto.pkg.toml", APP),
        ("baz/.atto.pkg.toml", manifest.as_str()),
    ];
    all.extend(files.iter().map(|(name, text)| (name.as_str(), *text)));
    compile_package(source, &all)
}

fn specification_cases(expect: &str) -> Vec<Json> {
    let Json::Map(mut all) = Json::read(&mut CASES.chars().peekable()) else {
        panic!("no object");
    };
    let Some(Json::List(cases)) = all.remove("cases") else {
        panic!("no cases");
    };
    let chosen = cases
        .into_iter()
        .filter(|case| case.text("expect") == expect);
    chosen.collect()
}

fn compile_case(case: &Json) -> Result<Vec<u8>, String> {
    let used = case.text("use");
    let main = if used.is_empty() {
        "return 0;".to_owned()
    } else {
        format!("return {used}();")
    };
    let source = format!("{}\npub fnc main(): int {{ {main} }}", case.text("import"));
    let package = case.get("package").unwrap();
    compile(
        &source,
        &package.texts("namespaces"),
        &package.texts("files"),
    )
}

#[test]
fn accepted_cases_of_the_specification_run() {
    let cases = specification_cases("accept");
    assert_eq!(cases.len(), 10);
    for case in cases {
        let (path, name) = case.text("resolvesTo").split_once('#').unwrap();
        let files = case.get("package").unwrap().texts("files");
        let text = files.iter().find(|file| file.0 == path).unwrap().1;
        // Every function of the cases returns another number.
        let body = format!("fnc {name}(): int {{ return ");
        let value = text.split_once(&body).unwrap().1.split(';').next().unwrap();
        let object = compile_case(&case).unwrap_or_else(|error| panic!("{case:?}\n{error}"));
        assert_eq!(
            run_object(object),
            Some(value.parse().unwrap()),
            "{}",
            case.text("id")
        );
    }
}

#[test]
fn rejected_cases_of_the_specification_make_no_object() {
    let cases = specification_cases("reject");
    assert_eq!(cases.len(), 29);
    for case in cases {
        let reason = match case.text("diagnostic") {
            "no-default-namespace" => "has no namespace default",
            "unknown-namespace" => "has no namespace baz; it publishes default, http",
            "unreachable-member" => "has no fnc",
            "default-entry-header-conflict" => "is not in the namespace default",
            "default-import-requires-alias" => "no name of its own",
            "default-import-kind" => "`default` is a namespace",
            "default-import-source" => "only a whole package",
            "public-tree-collision" => "both as a namespace",
            "reexport-widens-visibility" => "more visible",
            "unresolved-export" => "has no fnc gone",
            "export-kind-mismatch" => "has no class x",
            "reexport-kind-required" => "write the kind",
            "reexport-star" | "reexport-namespace" => "name each declaration",
            "reexport-source" => "only a file of the same package",
            "reexport-cycle" => "CYCLIC",
            "export-name-conflict" => "declares x itself",
            other => panic!("unknown diagnostic {other}"),
        };
        let id = case.text("id");
        let error = compile_case(&case).expect_err(id);
        let reason = match id {
            // The name exists, but only for its own package.
            "reexport-package-visible-not-external" => "private",
            _ => reason,
        };
        assert!(error.contains(reason), "{id}: {error}");
    }
}

const SHAPES: &str = "
    define pub class Square as pub val int side; pub area(): int { return self.side * self.side; } end
    define pub struct Point as pub val int x; end
    define pub enum Color as Red, Green end
    define pub enum Poll<T> as Ready { value: T }, Pending end
    define pub class Failure extends Error as pub val int level; end
    define pub class Box<T> as pub val T value; pub pick<U>(U other): U { return other; } end
    define pub class Maker as pub static fnc make(int n): Square { return new Square(n); } end
    define pub interface Shape as area(): int; end
    pub type Count = int;
    pub fnc twice(int n): int { return n * 2; }
    pub fnc twice(int n, int m): int { return n * m * 2; }
    pub fnc first<T>(T a): T { return a; }
    pub fnc seen<T>(T a): int { return 4; }
    pub[pkg] fnc near(): int { return 5; }
    fnc plain(): int { return 6; }";

/// Uses of each kind of name through the namespace `x`.
const USES: &[(&str, i64)] = &[
    ("return x.twice(4) + x.twice(1, 2);", 12),
    ("return x.first(8) + x.first<int>(1);", 9),
    ("val x.Square s = new x.Square(3); return s.area();", 9),
    ("return new x.Square(4).side;", 4),
    ("return x.Point { x: 5 }.x;", 5),
    (
        "if x.Color.Red == x.Color.Green do return 0; fi return 1;",
        1,
    ),
    (
        "val x.Color c = x.Color.Green; match c over on x.Color.Red -> { return 1; } on x.Color.Green -> { return 2; } end",
        2,
    ),
    ("return new x.Box<int>(7).value;", 7),
    ("return new x.Box<int>(7).pick(6);", 6),
    ("return x.Maker.make(2).area();", 4),
    ("return size(new Dot());", 9),
    ("return counted(3);", 3),
    (
        "try { throw new x.Failure(\"x\", 3); } catch (x.Failure e) { return e.level; }",
        3,
    ),
    (
        "return doubled(new x.Square(5)) + x.seen(new x.Square(1)) + x.seen<x.Square>(new x.Square(1));",
        58,
    ),
    (
        "val x.Poll<int> p = x.Poll.Ready { value: 6 }; match p over on x.Poll.Ready as r -> { return r.value; } on x.Poll.Pending -> { return 0; } end",
        6,
    ),
];

fn all_uses(import: &str) -> String {
    let (mut cases, mut checks) = (String::new(), String::new());
    for (at, (main, expected)) in USES.iter().enumerate() {
        cases += &format!("fnc case{at}(): int {{ {main} }}\n");
        checks += &format!("if case{at}() != {expected} do return {at}; fi\n");
    }
    format!(
        "{import}
        define class Dot implements x.Shape as pub area(): int {{ return 9; }} end
        fnc size(x.Shape shape): int {{ return shape.area(); }}
        fnc counted(x.Count n): int {{ return n; }}
        fnc doubled(x.Square s): int {{ return s.area() * 2; }}
        {cases}pub fnc main(): int {{ {checks} return -1; }}"
    )
}

const PUBLISHED: &str = "
    export pub class Square, Failure, Box, Maker from './deep/shapes.atto';
    export pub struct Point from './deep/shapes.atto';
    export pub enum Color, Poll from './deep/shapes.atto';
    export pub interface Shape from './deep/shapes.atto';
    export pub type Count from './deep/shapes.atto';
    export pub fnc twice, first, seen from './deep/shapes.atto';";

#[test]
fn every_kind_of_name_is_reached_through_the_namespace() {
    // Declared in the entry file, published by it, and in a second file.
    let second = format!("use default namespace;\n{SHAPES}");
    for files in [
        vec![("src/lib.atto", SHAPES)],
        vec![
            ("src/lib.atto", PUBLISHED),
            ("src/deep/shapes.atto", SHAPES),
        ],
        vec![
            ("src/lib.atto", "pub fnc other(): int { return 1; }"),
            ("src/deep/shapes.atto", second.as_str()),
        ],
    ] {
        let source = all_uses("import default as x from pkg '@acme.bar.baz';");
        let object = compile(&source, &[("default", "src/lib.atto")], &files).unwrap();
        assert_eq!(run_object(object), Some(-1), "{}", files[0].1);
    }
    // The same for a file of the package itself.
    let source = all_uses("import namespace x from \"./lib/all.atto\";");
    let files = [
        ("lib/all.atto", PUBLISHED),
        ("lib/deep/shapes.atto", SHAPES),
    ];
    assert_eq!(run_package(&source, &files), Some(-1));
}

#[test]
fn modules_are_members_of_their_namespace() {
    let library = "
        define pub module sums as
          pub fnc add(int a, int b): int { return a + b; }
          define pub class Total as pub val int n; end
        end
        define module quiet as pub fnc q(): int { return 1; } end
        export pub module net.http as web from './two.atto';";
    let two = "
        define pub module net.http as pub fnc port(): int { return base() + 80; } end
        fnc base(): int { return 8000; }";
    let one = "namespace one;\ndefine pub module one as pub fnc n(): int { return 1; } end";
    let namespaces = [("default", "src/lib.atto"), ("one", "src/one.atto")];
    let files = [
        ("src/lib.atto", library),
        ("src/two.atto", two),
        ("src/one.atto", one),
    ];
    let import = "import default as x, one from pkg '@acme.bar.baz';";
    for (main, expected) in [
        ("return x.sums.add(2, 3) + x.web.port();", 8085),
        ("return new x.sums.Total(4).n;", 4),
        ("val x.sums.Total t = new x.sums.Total(5); return t.n;", 5),
        // The namespace `one` holds the module `one`.
        ("return one.one.n();", 1),
    ] {
        let source = format!("{import}\npub fnc main(): int {{ {main} }}");
        let object = compile(&source, &namespaces, &files);
        let object = object.unwrap_or_else(|error| panic!("{main}: {error}"));
        assert_eq!(run_object(object), Some(expected), "{main}");
    }
    for main in [
        "return x.quiet.q();",
        "return x.net.http.port();",
        "return one.n();",
    ] {
        let source = format!("{import}\npub fnc main(): int {{ {main} }}");
        compile(&source, &namespaces, &files).expect_err(main);
    }
    // A file of the same package may use a module without `pub`.
    let source = "import namespace x from \"./lib/all.atto\";
        pub fnc main(): int { return x.quiet.q() + x.sums.add(1, 1); }";
    let files = [("lib/all.atto", library), ("lib/two.atto", two)];
    assert_eq!(run_package(source, &files), Some(3));
}

#[test]
fn a_name_that_is_not_open_stays_closed() {
    let library = format!(
        "{SHAPES}\ninternal fnc own(): int {{ return 7; }}\ndefine class Inner as pub val int n; end\ntype Hidden = int;"
    );
    for (main, reason) in [
        ("return x.near();", "private"),
        ("return x.plain();", "private"),
        ("return x.own();", "private"),
        ("return x.nothing();", "x has no fnc nothing"),
        ("return new x.Inner(1).n;", "E_"),
        ("val x.Inner i = new x.Inner(1); return i.n;", "E_"),
        ("val x.Hidden n = 1; return n;", "E_"),
        ("return x.main();", "x has no fnc main"),
    ] {
        let source = format!(
            "import default as x from pkg '@acme.bar.baz';\npub fnc main(): int {{ {main} }}"
        );
        let files = [("src/lib.atto", library.as_str())];
        let error = compile(&source, &[("default", "src/lib.atto")], &files).expect_err(main);
        assert!(error.contains(reason), "{main}: {error}");
    }
    // What a file only imports, or sees in its namespace, is not a member of it.
    let all = "import fnc one from \"./deep/one.atto\";
        export pub[pkg] fnc two from './deep/one.atto';
        pub fnc three(): int { return one() + near(); }";
    let one = "pub fnc one(): int { return 1; }\npub fnc two(): int { return 2; }";
    let files = [
        ("lib/all.atto", all),
        ("lib/deep/one.atto", one),
        ("lib/near.atto", "pub fnc near(): int { return 4; }"),
    ];
    let program = |main: &str| {
        format!("import namespace x from \"./lib/all.atto\";\npub fnc main(): int {{ {main} }}")
    };
    let good = program("return x.two() * 10 + x.three();");
    assert_eq!(run_package(&good, &files), Some(25));
    for main in ["return x.one();", "return x.near();"] {
        let error = compile_package(&program(main), &files).expect_err(main);
        assert!(error.contains("x has no fnc"), "{main}: {error}");
    }
}

#[test]
fn a_type_is_the_declared_one_by_every_path() {
    let source = "
        import default as x, shapes as s from pkg '@acme.bar.baz';
        import class Square from pkg '@acme.bar.baz';
        fnc area(x.Square q): int { return q.area(); }
        fnc side(s.Square q): int { return q.side; }
        pub fnc main(): int {
          return area(new s.Square(3)) + side(new Square(4)) + area(new Square(1));
        }";
    let namespaces = [
        ("default", "src/lib.atto"),
        ("shapes", "src/deep/shapes.atto"),
    ];
    let named = format!("use namespace shapes;\n{SHAPES}");
    let files = [
        (
            "src/lib.atto",
            "export pub class Square from './deep/shapes.atto';",
        ),
        ("src/deep/shapes.atto", named.as_str()),
    ];
    let object = compile(source, &namespaces, &files).unwrap();
    assert_eq!(run_object(object), Some(14));
}

#[test]
fn a_program_holds_only_what_it_uses() {
    let worker = "pub define actor Worker as
        state { let int total = 0; }
        receive(ActorMail<int> mail): void using state.write {
          val int by = mail.value;
          self.handle_state(critical-write |s| -> { s.total = s.total + by; });
          return;
        }
      end";
    let small = ("src/lib.atto", "export pub fnc twice from './deep/a.atto';");
    let large = (
        "src/lib.atto",
        "export pub fnc twice from './deep/a.atto';
         export pub actor Worker from './deep/w.atto';
         export pub module m from './deep/m.atto';",
    );
    let others = [
        (
            "src/deep/a.atto",
            "pub fnc twice(int n): int { return n * 2; }",
        ),
        ("src/deep/w.atto", worker),
        (
            "src/deep/m.atto",
            "define pub module m as pub fnc f(): int { return 1; } end",
        ),
        // A file of the namespace that does not publish a used name.
        (
            "src/b.atto",
            "use default namespace;\npub fnc unused(): int { return 3; }",
        ),
    ];
    let program = |main: &str| {
        format!("import default as x from pkg '@acme.bar.baz';\npub fnc main(): int {{ {main} }}")
    };
    let object = |library, main: &str| {
        let mut files = others.to_vec();
        files.push(library);
        compile(&program(main), &[("default", "src/lib.atto")], &files).unwrap()
    };
    let main = "return x.twice(3);";
    assert!(
        object(small, main) == object(large, main),
        "unused names are in the program"
    );
    // The actor is there when the program uses it.
    let spawn = "val w = spawn x.Worker(); w.send(2); return 0;";
    assert!(object(large, spawn).len() > object(large, main).len());
}

#[test]
fn files_of_the_library_still_see_each_other() {
    let files = [
        (
            "src/lib.atto",
            "export pub fnc deep from './deep/d.atto';
             pub fnc total(): int { return helper() + new Part(2).n; }",
        ),
        (
            "src/b.atto",
            "use default namespace;
             fnc helper(): int { return 30; }
             define class Part as pub val int n; end",
        ),
        (
            "src/deep/d.atto",
            "pub fnc deep(): int { return near() + 1; }",
        ),
        ("src/deep/e.atto", "fnc near(): int { return 6; }"),
    ];
    for (main, expected) in [
        ("return x.total();", 32),
        ("return x.deep();", 7),
        ("return x.total() + x.deep();", 39),
    ] {
        let source = format!(
            "import default as x from pkg '@acme.bar.baz';\npub fnc main(): int {{ {main} }}"
        );
        let object = compile(&source, &[("default", "src/lib.atto")], &files);
        let object = object.unwrap_or_else(|error| panic!("{main}: {error}"));
        assert_eq!(run_object(object), Some(expected), "{main}");
    }
}

/// An enum that owns an object stays an owner when it is named through a
/// namespace, also as a field of another enum.
#[test]
fn an_enum_that_owns_something_cannot_be_copied_through_a_namespace() {
    let shapes = "
        define pub class Crate as pub val int n; end
        define pub enum Shape as Empty, One { item: Crate } end";
    let namespaces = [("default", "src/lib.atto")];
    for files in [
        vec![("src/lib.atto", shapes)],
        vec![
            (
                "src/lib.atto",
                "export pub class Crate from './deep/s.atto'; export pub enum Shape from './deep/s.atto';",
            ),
            ("src/deep/s.atto", shapes),
        ],
    ] {
        let program = |main: &str| {
            format!(
                "import default as x from pkg '@acme.bar.baz';
                define enum Holder as None, Held {{ shape: x.Shape }} end
                fnc size(x.Shape s): int {{
                  return match s over on Empty -> 0, on One {{ item }} -> item.n end;
                }}
                fnc held(Holder h): int {{
                  return match h over on None -> 0, on Held {{ shape }} -> size(shape) end;
                }}
                fnc keep(mut Holder h): int {{ return held(h); }}
                fnc eat(mut x.Shape s): int {{ return size(s); }}
                pub fnc main(): int {{
                  val s = x.Shape.One {{ item: new x.Crate(4) }};
                  {main}
                }}"
            )
        };
        for (main, expected) in [
            ("return size(s) + size(s);", 8),
            ("return eat(take! s);", 4),
            (
                "val h = Holder.Held { shape: take! s }; return held(h) + held(h);",
                8,
            ),
        ] {
            let object = compile(&program(main), &namespaces, &files);
            let object = object.unwrap_or_else(|error| panic!("{main}: {error}"));
            assert_eq!(run_object(object), Some(expected), "{main}");
        }
        for main in [
            "val a = eat(take! s); return a + size(s);",
            "val h = Holder.Held { shape: take! s }; return held(h) + size(s);",
            "val h = Holder.Held { shape: take! s }; val a = keep(take! h); return a + held(h);",
        ] {
            let error = compile(&program(main), &namespaces, &files).expect_err(main);
            assert!(error.contains("E_MOVED"), "{main}: {error}");
        }
    }
}

#[test]
fn constants_are_members_of_their_namespace() {
    let library = "define pub const int most = low + 18;
        define const int low = 2;
        define pub module sizes as define pub const int page = 4; define const int own = 1; end
        export pub const far as near from './two.atto';";
    let files = [
        ("src/lib.atto", library),
        ("src/two.atto", "define pub const int far = 100;"),
    ];
    let build = |source: &str| compile(source, &[("default", "src/lib.atto")], &files);
    let whole = "import default as x from pkg '@acme.bar.baz';";
    let named = "import const most, near as far from pkg '@acme.bar.baz';";
    for (import, main, expected) in [
        (whole, "return x.most + x.near + x.sizes.page;", 124),
        (named, "return most + far;", 120),
    ] {
        let source = format!("{import}\npub fnc main(): int {{ {main} }}");
        let object = build(&source).unwrap_or_else(|error| panic!("{main}: {error}"));
        assert_eq!(run_object(object), Some(expected), "{main}");
    }
    for (import, main, reason) in [
        (whole, "return x.low;", "x has no constant low"),
        (whole, "return x.far;", "x has no constant far"),
        (whole, "return x.sizes.own;", "E_PRIVATE"),
        (named, "return low;", "low"),
        (
            "import const low from pkg '@acme.bar.baz';",
            "return low;",
            "E_PRIVATE: private const low",
        ),
    ] {
        let source = format!("{import}\npub fnc main(): int {{ {main} }}");
        let message = build(&source).expect_err(main);
        assert!(message.contains(reason), "{main}: {message}");
    }
}

/// The cases of `[toolchain]` in the specification, unchanged.
const TOOLCHAIN: &str = include_str!("fixtures/toolchain-requirements-v1.json");

fn toml(value: &Json) -> String {
    match value {
        Json::Text(text) => format!("\"{text}\""),
        Json::Word => "2".to_owned(),
        Json::List(items) => {
            let items: Vec<_> = items.iter().map(toml).collect();
            format!("[{}]", items.join(", "))
        }
        Json::Map(map) => {
            let items: Vec<_> = map
                .iter()
                .map(|(key, value)| format!("{key} = {}", toml(value)))
                .collect();
            format!("{{ {} }}", items.join(", "))
        }
    }
}

/// Uses the table in the package that is built, and then in its dependency.
fn with_toolchain(table: &str) -> [Result<Vec<u8>, String>; 2] {
    let package = "[package]\nname = \"@acme.bar.baz\"\nversion = \"1.0.0\"\n[namespaces]\ndefault = \"lib.atto\"\n";
    let source =
        "import default as x from pkg '@acme.bar.baz';\npub fnc main(): int { return x.one(); }";
    [(table, ""), ("", table)].map(|(app, dependency)| {
        compile_package(
            source,
            &[
                (".atto.pkg.toml", &format!("{app}{APP}")),
                ("baz/.atto.pkg.toml", &format!("{dependency}{package}")),
                ("baz/lib.atto", "pub fnc one(): int { return 1; }"),
            ],
        )
    })
}

/// The form is checked. The versions are not compared, since `attoc` is another compiler.
#[test]
fn toolchain_tables_follow_the_specification() {
    let all = Json::read(&mut TOOLCHAIN.chars().peekable());
    let list = |key: &str| match all.get(key) {
        Some(Json::List(items)) => items,
        other => panic!("{key}: {other:?}"),
    };
    for requirement in list("requirements") {
        let text = requirement.text("text");
        let table = format!("[toolchain]\nattoc = \"{text}\"\natto = '{text}'\n");
        for built in with_toolchain(&table) {
            built.unwrap_or_else(|error| panic!("'{text}': {error}"));
        }
    }
    for built in with_toolchain("[toolchain]\n") {
        built.expect("an empty table");
    }
    let bad_texts = list("invalidRequirements").iter().map(|text| {
        let key = format!("attoc = {}", toml(text));
        format!("[toolchain]\n{key}\n")
    });
    let bad_tables = list("invalidTables")
        .iter()
        .map(|case| format!("toolchain = {}\n", toml(case.get("toolchain").unwrap())));
    let bad: Vec<_> = bad_texts.chain(bad_tables).collect();
    assert_eq!(bad.len(), 41);
    for table in bad {
        for built in with_toolchain(&table) {
            let error = built.expect_err(&table);
            let no_table = ["toolchain = \"", "toolchain = ["];
            let code = if no_table.iter().any(|start| table.starts_with(start)) {
                "E_LINK_INVALID_MANIFEST"
            } else {
                "E_PACKAGE_MANIFEST: "
            };
            assert!(error.contains(code), "{table}{error}");
        }
    }
}
