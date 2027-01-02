//! Coverage and call counts of programs of several files: every file of the
//! project has its own sites, with the keys and positions of its index.
#![cfg(all(unix, target_pointer_width = "64"))]
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

const COVERAGE: &str = "emit-coverage-nominal-object-v1";
const CALLS: &str = "emit-profile-nominal-object-v1";
const MAIN: &str = r#"import fnc clamp from "./lib/util.atto";
import class Bin from "./lib/util.atto";
import fnc twice from "./other/more.atto";
fnc helper(int n): int { return n + 1; }
pub fnc main(): int {
  val b = new Bin(3);
  return helper(1) + twice(4) + clamp(9) + clamp(2) + b.get();
}
"#;
const UTIL: &str = "/* é */ pub fnc clamp(int n): int {
  if n > 5 { return 5; } else { return n; }
}
fnc never(): int { return 7; }
pub define class Bin as
  pub let int v = 0;
  pub constructor(int v) { self.v = v; }
  pub mtd get(): int { return self.v; }
end
";
const MORE: &str = r#"import fnc clamp from "../lib/util.atto";
fnc helper(int n): int { return n * 2; }
pub fnc twice(int n): int { return helper(clamp(n)); }
"#;
const PROGRAM: [(&str, &str); 3] = [
    ("src/main.atto", MAIN),
    ("src/lib/util.atto", UTIL),
    ("src/other/more.atto", MORE),
];

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
/// A package with these files.
fn package(name: &str, files: &[(&str, &str)]) -> Dir {
    let path = std::env::temp_dir().join(format!("atto-filecov-{name}-{}", std::process::id()));
    fs::create_dir(&path).expect("exclusive test directory");
    let path = path.canonicalize().unwrap();
    let manifest = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n";
    fs::write(path.join(".atto.pkg.toml"), manifest).unwrap();
    for (file, source) in files {
        let file = path.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, source).unwrap();
    }
    Dir(path)
}
impl Dir {
    fn compiler(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap()
    }
    /// The object, and the map that came with it.
    fn emit(&self, mode: &str, file: &str) -> (Vec<u8>, String) {
        let object = ok(self.compiler(&[mode, file, file, "map.json"]));
        let map = fs::read_to_string(self.0.join("map.json")).unwrap();
        fs::remove_file(self.0.join("map.json")).unwrap();
        (object, map)
    }
    /// The result of the program, then its counters.
    fn run(&self, object: &[u8], sites: usize) -> Vec<String> {
        fs::write(self.0.join("host.c"), nominal_guest::HOST).unwrap();
        fs::write(self.0.join("guest.o"), object).unwrap();
        ok(Command::new("cc")
            .current_dir(&self.0)
            .arg(format!("-DCOVERAGE_SITES={sites}"))
            .args(["host.c", "guest.o", "-o", "guest"])
            .output()
            .unwrap());
        let out = ok(Command::new(self.0.join("guest")).output().unwrap());
        let out = String::from_utf8(out).unwrap();
        out.lines().map(String::from).collect()
    }
    /// What the compiler says when it refuses, after it has written nothing.
    fn refusal(&self, mode: &str, file: &str, unit: &str) -> String {
        let out = self.compiler(&[mode, file, unit, "map.json"]);
        assert!(!out.status.success() && out.stdout.is_empty());
        assert!(!self.0.join("map.json").exists());
        String::from_utf8(out.stderr).unwrap()
    }
}
fn ok(out: Output) -> Vec<u8> {
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
    out.stdout
}
/// The value of `name` in one JSON object without nesting.
fn field<'a>(row: &'a str, name: &str) -> &'a str {
    let rest = row.split_once(&format!("\"{name}\":")).expect(name).1;
    let rest = rest.strip_prefix('"').unwrap_or(rest);
    &rest[..rest.find(['"', ',', '}']).unwrap()]
}
/// `unit::key line:column` of every site, in map order.
fn sites(map: &str) -> Vec<String> {
    let (_, sites) = map.split_once("\"sites\":").unwrap();
    let sites = sites.split('{').skip(1).map(|site| {
        let (id, file) = (field(site, "semantic_id"), field(site, "file"));
        assert!(id.starts_with(&format!("{file}::")), "{site}");
        format!("{id} {}:{}", field(site, "line"), field(site, "column"))
    });
    sites.collect()
}

#[test]
fn every_file_of_a_program_counts() {
    let dir = package("hits", &PROGRAM);
    let (object, map) = dir.emit(COVERAGE, "src/main.atto");
    let sites = sites(&map);
    let mut out = dir.run(&object, sites.len()).into_iter();
    assert_eq!(out.next().as_deref(), Some("20"));
    let hits: Vec<_> = sites
        .iter()
        .zip(out)
        .map(|(s, n)| format!("{s} {n}"))
        .collect();
    // `helper` is a function of two files, and each has its own counters.
    assert_eq!(
        hits,
        [
            "src/lib/util.atto::Bin.constructor/1 7:3 1",
            "src/lib/util.atto::Bin.constructor/1/site/0 7:28 1",
            "src/lib/util.atto::Bin.get/0 8:11 1",
            "src/lib/util.atto::Bin.get/0/site/0 8:24 1",
            "src/lib/util.atto::clamp/1 1:17 3",
            "src/lib/util.atto::clamp/1/g0 2:8 1",
            "src/lib/util.atto::clamp/1/g1 2:3 2",
            "src/lib/util.atto::clamp/1/site/0 2:3 3",
            "src/lib/util.atto::clamp/1/site/1 2:14 1",
            "src/lib/util.atto::clamp/1/site/2 2:33 2",
            "src/lib/util.atto::never/0 4:5 0",
            "src/lib/util.atto::never/0/site/0 4:20 0",
            "src/main.atto::helper/1 4:5 1",
            "src/main.atto::helper/1/site/0 4:26 1",
            "src/main.atto::main/0 5:9 1",
            "src/main.atto::main/0/site/0 6:3 1",
            "src/main.atto::main/0/site/1 7:3 1",
            "src/other/more.atto::helper/1 2:5 1",
            "src/other/more.atto::helper/1/site/0 2:26 1",
            "src/other/more.atto::twice/1 3:9 1",
            "src/other/more.atto::twice/1/site/0 3:29 1",
        ]
    );
}

#[test]
fn the_sites_of_each_file_are_those_of_its_index() {
    let dir = package("index", &PROGRAM);
    let (_, map) = dir.emit(COVERAGE, "src/main.atto");
    let all = sites(&map);
    for (unit, _) in PROGRAM {
        ok(dir.compiler(&["--check", unit, "--index", "facts", "--index-unit", unit]));
        let facts = fs::read_to_string(dir.0.join("facts")).unwrap();
        fs::remove_file(dir.0.join("facts")).unwrap();
        let rows = facts.lines().filter(|row| field(row, "kind") == "site");
        let mut indexed: Vec<_> = rows
            .map(|row| {
                let [id, line, column] = ["id", "line", "col"].map(|name| field(row, name));
                format!("{unit}::{id} {line}:{column}")
            })
            .collect();
        indexed.sort_unstable();
        let own = all
            .iter()
            .filter(|site| site.starts_with(&format!("{unit}::")));
        let mut own: Vec<_> = own
            .filter(|site| site.contains("/site/"))
            .cloned()
            .collect();
        own.sort_unstable();
        assert!(!own.is_empty());
        assert_eq!(own, indexed, "{unit}");
    }
}

#[test]
fn the_map_names_the_text_of_every_file() {
    let dir = package("tree", &PROGRAM);
    let tree = |dir: &Dir| {
        let (_, map) = dir.emit(COVERAGE, "src/main.atto");
        field(&map, "source_tree").to_owned()
    };
    // What `sha256sum` prints for the files, sorted by name, and the digest of that.
    let script = "sum() { if command -v sha256sum >/dev/null; then sha256sum \"$@\"; else shasum -a 256 \"$@\"; fi; }; sum src/lib/util.atto src/main.atto src/other/more.atto | sum | cut -c1-64";
    let listed = |dir: &Dir| {
        let out = Command::new("sh")
            .current_dir(&dir.0)
            .args(["-c", script])
            .output();
        format!(
            "sha256:{}",
            String::from_utf8(ok(out.unwrap())).unwrap().trim()
        )
    };
    let first = tree(&dir);
    assert_eq!(first, listed(&dir));
    let changed = MORE.replace("n * 2", "2 * n");
    fs::write(dir.0.join("src/other/more.atto"), changed).unwrap();
    assert_ne!(tree(&dir), first);
    assert_eq!(tree(&dir), listed(&dir));
}

#[test]
fn calls_are_counted_in_every_file() {
    let dir = package("calls", &PROGRAM);
    let (_, map) = dir.emit(CALLS, "src/main.atto");
    let functions: Vec<_> = sites(&map)
        .iter()
        .map(|site| site.split(' ').next().unwrap().to_owned())
        .collect();
    assert_eq!(
        functions,
        [
            "src/lib/util.atto::Bin.constructor/1",
            "src/lib/util.atto::Bin.get/0",
            "src/lib/util.atto::clamp/1",
            "src/lib/util.atto::never/0",
            "src/main.atto::helper/1",
            "src/main.atto::main/0",
            "src/other/more.atto::helper/1",
            "src/other/more.atto::twice/1",
        ]
    );
}

#[test]
fn modules_count_and_libraries_do_not() {
    let source = "define module m as
  pub fnc one(int n): int { if n > 0 { return n; } return 1; }
end
pub fnc main(): int { return m.one(3) + m.one(0); }
";
    let dir = package("modules", &[("p.atto", source)]);
    let (object, map) = dir.emit(COVERAGE, "p.atto");
    let sites = sites(&map);
    let mut out = dir.run(&object, sites.len()).into_iter();
    assert_eq!(out.next().as_deref(), Some("4"));
    let hits: Vec<_> = sites
        .iter()
        .zip(out)
        .map(|(s, n)| format!("{s} {n}"))
        .collect();
    assert_eq!(
        hits,
        [
            "p.atto::m.one/1 2:11 2",
            "p.atto::m.one/1/coverage/4 2:29 1",
            "p.atto::m.one/1/g0 2:34 1",
            "p.atto::m.one/1/site/0 2:29 2",
            "p.atto::m.one/1/site/1 2:40 1",
            "p.atto::m.one/1/site/2 2:52 1",
            "p.atto::main/0 4:9 1",
            "p.atto::main/0/site/0 4:23 1",
        ]
    );
    let library = include_str!("fixtures/files-v1/pass/chosen-order.atto");
    assert!(library.contains("import "));
    let dir = package("library", &[("p.atto", library)]);
    let (_, map) = dir.emit(COVERAGE, "p.atto");
    assert!(
        self::sites(&map)
            .iter()
            .all(|site| site.starts_with("p.atto::"))
    );
}

#[test]
fn what_has_no_map_is_refused() {
    let dir = package("refused", &PROGRAM);
    // The unit does not say where the other files are.
    for mode in [COVERAGE, CALLS] {
        let why = dir.refusal(mode, "src/main.atto", "other/main.atto");
        assert!(why.contains("E_COVERAGE_DEPENDENCY_UNVERIFIED"), "{why}");
    }
    let why = dir.refusal(
        "emit-debug-nominal-object-v1",
        "src/main.atto",
        "src/main.atto",
    );
    assert!(
        why.contains("E_DEBUG_UNSUPPORTED: a program of several files"),
        "{why}"
    );
    let why = dir.refusal("emit-coverage-object-v1", "src/main.atto", "src/main.atto");
    assert!(why.contains("E_COVERAGE_UNSUPPORTED"), "{why}");
}
