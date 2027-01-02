//! `--check SOURCE --index FILE` of sources that import others, have no `main`,
//! or hold statements without a coverage counter.
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

const MATH: &str = "pub fnc square(int x): int { return x * x; }\n";
const TEXT: &str = "define module text as
  pub fnc twice(int x): int { return x + x; }
end
";
const BOX: &str = "define pub class Box as
  pub let int held = 1;
  pub grow(mut self, int by): void { self.held = self.held + by; return; }
end
define pub actor Worker as
  receive(ActorMail<int> mail): void { stdio.println(mail.value); }
end
";

struct Tree(PathBuf);
impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Tree {
    fn new(files: &[(&str, &str)]) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("atto-index-imports-{}-{number}", std::process::id());
        let root = std::env::temp_dir().join(name);
        fs::create_dir(&root).expect("exclusive test directory");
        let manifest = "[package]\nname = \"@acme.demo.app\"\nversion = \"1.0.0\"\n";
        for (path, text) in [(".atto.pkg.toml", manifest)].iter().chain(files) {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        Self(root)
    }
    /// The exit status and the facts.
    fn index(&self, source: &str, unit: &str) -> (Option<i32>, String) {
        let facts = self.0.join("facts.jsonl");
        let _ = fs::remove_file(&facts);
        let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .current_dir(&self.0)
            .args(["--check", source, "--index", "facts.jsonl"])
            .args(["--index-unit", unit])
            .output()
            .unwrap();
        let facts = fs::read_to_string(facts)
            .unwrap_or_else(|_| panic!("{source}: {}", String::from_utf8_lossy(&out.stderr)));
        (out.status.code(), facts)
    }
    fn accepted(&self, unit: &str) -> String {
        let (status, facts) = self.index(unit, unit);
        assert_eq!(status, Some(0), "{unit}: {facts}");
        facts
    }
    /// The only record of a source without facts.
    fn rejected(&self, unit: &str) -> String {
        let (status, facts) = self.index(unit, unit);
        assert_eq!((status, facts.lines().count()), (Some(1), 1), "{facts}");
        assert!(facts.contains(r#""outcome":"rejected""#), "{facts}");
        facts
    }
    fn dependencies(&self, units: &[&str]) -> String {
        let one = |unit: &&str| {
            let hash = orescranelift::sha256::hex_digest(&fs::read(self.0.join(unit)).unwrap());
            format!(r#"{{"unit":"{unit}","sha256":"{hash}"}}"#)
        };
        let units: Vec<_> = units.iter().map(one).collect();
        format!(r#""dependencies":[{}]}}"#, units.join(","))
    }
}

fn field<'a>(row: &'a str, name: &str) -> &'a str {
    let (_, rest) = row.split_once(&format!("\"{name}\":")).unwrap();
    rest.split([',', '}']).next().unwrap().trim_matches('"')
}
fn rows<'a>(facts: &'a str, kind: &str) -> Vec<&'a str> {
    let start = format!("{{\"kind\":\"{kind}\"");
    facts
        .lines()
        .filter(|row| row.starts_with(&start))
        .collect()
}
fn functions(facts: &str) -> Vec<&str> {
    let rows = rows(facts, "function").into_iter();
    rows.map(|row| field(row, "id")).collect()
}
/// `caller kind callee line:column` of every call, in the order of the source.
fn calls(facts: &str) -> Vec<String> {
    let mut calls: Vec<_> = rows(facts, "call")
        .into_iter()
        .map(|row| {
            let value = field(row, "call_kind") == "value";
            let certainty = if value { "MAY" } else { "EXACT" };
            assert_eq!(field(row, "certainty"), certainty, "{row}");
            let place = ["line", "col"].map(|name| field(row, name).parse::<u32>().unwrap());
            let [from, kind, to] = ["fn", "call_kind", "callee"].map(|name| field(row, name));
            (
                place,
                format!("{from} {kind} {to} {}:{}", place[0], place[1]),
            )
        })
        .collect();
    calls.sort();
    calls.into_iter().map(|(_, call)| call).collect()
}

#[test]
fn a_call_names_the_file_that_declares_what_it_reaches() {
    let main = "import module text from \"./sub/text.atto\";
import square as sq from \"./lib/math.atto\";
import class Box as Crate from \"./box.atto\";
import actor Worker from \"./box.atto\";
fnc square(int x): int { return x; }
pub fnc main(): int {
  let mut b = new Crate();
  b.grow(2);
  val w = spawn Worker();
  w.send(1);
  val n = /* é */ square(1);
  return text.twice(sq(n));
}
";
    let tree = Tree::new(&[
        ("src/lib/math.atto", MATH),
        ("src/sub/text.atto", TEXT),
        ("src/box.atto", BOX),
        ("src/main.atto", main),
    ]);
    let facts = tree.accepted("src/main.atto");
    assert_eq!(functions(&facts), ["square/1", "main/0"]);
    assert_eq!(
        calls(&facts),
        [
            "main/0 call src/box.atto::Box.grow/1 8:4",
            "main/0 spawn src/box.atto::actor:Worker 9:11",
            "main/0 send src/box.atto::Worker.receive/1 10:4",
            "main/0 call square/1 11:19",
            "main/0 call src/sub/text.atto::text.twice/1 12:14",
            "main/0 call src/lib/math.atto::square/1 12:21",
        ]
    );
    let read = ["src/box.atto", "src/lib/math.atto", "src/sub/text.atto"];
    assert!(
        facts
            .lines()
            .next()
            .unwrap()
            .ends_with(&tree.dependencies(&read))
    );
    // The other files have the same functions under the same names.
    assert_eq!(functions(&tree.accepted("src/lib/math.atto")), ["square/1"]);
    assert_eq!(
        functions(&tree.accepted("src/sub/text.atto")),
        ["text.twice/1"]
    );
    let held = tree.accepted("src/box.atto");
    assert_eq!(functions(&held), ["Box.grow/1", "Worker.receive/1"]);
    assert!(!held.contains("dependencies"), "{held}");
}

#[test]
fn a_reexport_and_a_second_import_lead_to_the_declaration() {
    let tree = Tree::new(&[
        ("conn.atto", "pub fnc connect(): int { return 2; }\n"),
        (
            "lib.atto",
            "export pub fnc connect from \"./conn.atto\";\npub fnc version(): int { return 1; }\n",
        ),
        (
            "main.atto",
            "import connect from \"./lib.atto\";\nimport version from \"./lib.atto\";\npub fnc main(): int { return connect() + version(); }\n",
        ),
    ]);
    assert_eq!(
        calls(&tree.accepted("main.atto")),
        [
            "main/0 call conn.atto::connect/0 3:30",
            "main/0 call lib.atto::version/0 3:42",
        ]
    );
    let library = tree.accepted("lib.atto");
    assert!(library.contains(&tree.dependencies(&["conn.atto"])));
    assert_eq!(functions(&library), ["version/0"]);
}

/// Two functions of one name in one statement cannot be told apart.
#[test]
fn an_uncertain_call_has_no_record() {
    let tree = Tree::new(&[
        ("lib/math.atto", MATH),
        (
            "main.atto",
            "import square as sq from \"./lib/math.atto\";\nfnc square(int x): int { return x; }\npub fnc main(): int { return square(1) + sq(2); }\n",
        ),
    ]);
    let facts = tree.accepted("main.atto");
    assert!(calls(&facts).is_empty(), "{facts}");
    let main = rows(&facts, "function")[1];
    assert!(main.contains("unresolved-calls-not-exported"), "{main}");
}

/// A constant of another file is not listed, and the function says so.
#[test]
fn constants_and_function_values_of_other_files() {
    let tree = Tree::new(&[
        (
            "a.atto",
            "import const LIMIT from \"./b.atto\";
import twice from \"./b.atto\";
define module text as
  define pub const int WIDTH = 8;
  pub fnc half(): int { return WIDTH - 4; }
end
fnc apply(fnc(int)=>int f, int n): int { return f(n); }
fnc cap(): int { return LIMIT; }
pub fnc main(): int { return apply(twice, text.WIDTH) + cap() + text.half(); }
",
        ),
        (
            "b.atto",
            "define pub const int LIMIT = 3;\npub fnc twice(int x): int { return x + x; }\n",
        ),
    ]);
    let facts = tree.accepted("a.atto");
    assert!(
        calls(&facts).contains(&"main/0 value b.atto::twice/1 9:36".to_owned()),
        "{facts}"
    );
    let gaps = |id: &str| {
        let all = rows(&facts, "function");
        let id = format!("\"id\":\"{id}\"");
        let row = all.into_iter().find(|row| row.contains(&id)).unwrap();
        row.contains("constants-and-function-names-not-exported")
    };
    assert!(gaps("cap/0") && !gaps("main/0") && !gaps("text.half/0"));
    let fields: Vec<_> = rows(&facts, "field_ref");
    let of = |function: &str| {
        let function = format!("\"fn\":\"{function}\"");
        let fields = fields.iter().filter(|row| row.contains(&function));
        fields
            .filter(|row| row.contains("field:text.WIDTH"))
            .count()
    };
    assert_eq!((of("text.half/0"), of("main/0")), (1, 1), "{facts}");
}

#[test]
fn a_call_into_the_shared_library_is_one_of_a_built_in() {
    let tree = Tree::new(&[
        (
            "a.atto",
            "import module bounds from \"atto.core/index_bounds\";
import twice from \"./b.atto\";
pub fnc main(): int {
  if bounds.valid_index(1, 3) do
    return twice(21);
  fi
  return 0;
}
",
        ),
        (
            "b.atto",
            "import fnc severity_name from \"atto.std/log\";
pub fnc twice(int x): int { stdio.println(severity_name(9)); return x + x; }
",
        ),
    ]);
    let gap = "unresolved-calls-not-exported";
    let facts = tree.accepted("a.atto");
    assert_eq!(
        calls(&facts),
        [
            "main/0 builtin builtin:valid_index 4:12",
            "main/0 call b.atto::twice/1 5:12"
        ]
    );
    assert!(
        !facts.contains(gap) && !facts.contains("atto.core"),
        "{facts}"
    );
    let facts = tree.accepted("b.atto");
    assert_eq!(
        calls(&facts),
        [
            "twice/1 builtin builtin:stdio.println 2:34",
            "twice/1 builtin builtin:severity_name 2:43"
        ]
    );
    assert!(!facts.contains(gap), "{facts}");
    assert!(!facts.contains("dependencies"), "{facts}");
}

#[test]
fn a_bad_import_is_rejected_with_the_files_to_watch() {
    let using = |name: &str| {
        format!(
            "import {name} from \"./{name}.atto\";\npub fnc main(): int {{ return {name}(); }}\n"
        )
    };
    let tree = Tree::new(&[
        ("bad.atto", "pub fnc bad(): int { return true; }\n"),
        ("uses_bad.atto", &using("bad")),
        ("uses_gone.atto", &using("gone")),
        ("tree/math.atto", MATH),
        (
            "tree/main.atto",
            "import square from \"./math.atto\";\npub fnc main(): int { return square(2); }\n",
        ),
    ]);
    let bad = tree.rejected("uses_bad.atto");
    assert!(bad.contains("expected Int, found Bool"), "{bad}");
    assert!(bad.contains(&tree.dependencies(&["bad.atto"])), "{bad}");
    let gone = tree.rejected("uses_gone.atto");
    let missing = r#""dependencies":[{"unit":"gone.atto","sha256":null}]"#;
    assert!(gone.contains(missing), "{gone}");
    // Without a matching unit there is no honest name for the other file.
    let (status, other) = tree.index("tree/main.atto", "other.atto");
    assert_eq!(status, Some(1));
    assert!(other.contains("E_INDEX_DEPENDENCY_UNVERIFIED"), "{other}");
    assert!(!other.contains("\"dependencies\""), "{other}");
}

#[test]
fn a_cooperating_function_has_its_statements() {
    let source = "define class Counter as
  pub let int count = 0;
end
pub mtd (mut self: Counter) add(int by): void { self.count = self.count + by; return; }
fnc checked(int x): int {
  if x < 0 { throw! Error(\"negative\"); }
  return x;
}
fnc same<T>(T x): T { return x; }
pub fnc main(): int {
  let mut c = new Counter();
  c.add(same<int>(2));
  try { return checked(c.count); } catch (e) { return 1; }
}
susp fnc pause(): void { rt cooperate; return; }
";
    let tree = Tree::new(&[("main.atto", source)]);
    let facts = tree.accepted("main.atto");
    assert_eq!(
        functions(&facts),
        ["Counter.add/1", "checked/1", "same/1", "main/0", "pause/0"]
    );
    assert_eq!(
        calls(&facts),
        [
            "checked/1 builtin builtin:Error.constructor 6:21",
            "main/0 call Counter.add/1 12:4",
            "main/0 call same/1 12:9",
            "main/0 call checked/1 13:16",
        ]
    );
    let sites: Vec<_> = rows(&facts, "site")
        .iter()
        .filter(|row| field(row, "fn") == "pause/0")
        .map(|row| (field(row, "line"), field(row, "col")))
        .collect();
    assert_eq!(sites, [("15", "26"), ("15", "40")]);
    assert!(!rows(&facts, "guard").is_empty());
    let all = rows(&facts, "function");
    let gap = "statements-and-guards-not-exported";
    assert!(!facts.contains(gap), "{facts}");
    assert!(all[0].contains(r#""owner":"class:Counter""#), "{}", all[0]);
    let places: Vec<_> = all
        .iter()
        .map(|row| (field(row, "line"), field(row, "end_line")))
        .collect();
    assert_eq!(
        places,
        [
            ("4", "4"),
            ("5", "7"),
            ("9", "9"),
            ("10", "13"),
            ("15", "15")
        ]
    );
}

#[test]
fn a_suspending_function_says_so() {
    let source = "susp fnc later(int x): int { return x; }
pub susp fnc main(): int { return await later(1); }
fnc now(): int { return 1; }
";
    let facts = Tree::new(&[("main.atto", source)]).accepted("main.atto");
    let suspends: Vec<_> = rows(&facts, "function")
        .iter()
        .map(|row| field(row, "suspends"))
        .collect();
    assert_eq!(suspends, ["true", "true", "false"]);
}

#[test]
fn a_type_has_one_spelling() {
    let shapes = "define module shapes as
  define pub class Square as
    pub let int side = 2;
  end
  pub fnc square(): Square { return new Square(); }
end
";
    let main = "import module shapes from \"./shapes.atto\";
fnc wider(shapes.Square given, Array<int> by): Option<shapes.Square> {
  val kept = shapes.square();
  return Some(take! kept);
}
pub fnc main(): int { return wider(shapes.square(), [1]).is_some() ? 42 : 1; }
";
    let tree = Tree::new(&[("shapes.atto", shapes), ("main.atto", main)]);
    let facts = tree.accepted("main.atto");
    let types: Vec<_> = (rows(&facts, "binding").iter())
        .map(|row| (field(row, "name"), field(row, "type")))
        .collect();
    assert_eq!(
        types,
        [
            ("given", "Square"),
            ("by", "Array<int>"),
            ("kept", "Square")
        ]
    );
    assert_eq!(field(rows(&facts, "function")[0], "ret"), "Option<Square>");
}
