//! `emit-coverage-nominal-object-v1`: counters compiled into a nominal object
//! count each hook of atto.tool-hooks.v1 and do not change the guest.
//! `fixtures/coverage-nominal/*.expected` was written from the map and counters
//! that atto-source.rs gives the same source: the result, then
//! `key kind line:column hits` for each site.
#![cfg(all(unix, target_pointer_width = "64"))]
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn dir(name: &str, source: &str) -> Dir {
    let path = std::env::temp_dir().join(format!("atto-nomcov-{name}-{}", std::process::id()));
    fs::create_dir(&path).expect("exclusive test directory");
    fs::write(path.join("p.atto"), source).unwrap();
    Dir(path)
}
fn compiler(dir: &Dir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .current_dir(&dir.0)
        .args(args)
        .output()
        .unwrap()
}
fn cover(dir: &Dir) -> Output {
    compiler(
        dir,
        &[
            "emit-coverage-nominal-object-v1",
            "p.atto",
            "u/p.atto",
            "map.json",
        ],
    )
}
fn ok(o: Output) -> Vec<u8> {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    o.stdout
}
/// The value of `name` in one site of the map.
fn field<'a>(site: &'a str, name: &str) -> &'a str {
    let rest = site.split_once(&format!("\"{name}\":")).expect(name).1;
    let rest = rest.strip_prefix('"').unwrap_or(rest);
    &rest[..rest.find(['"', ',', '}']).unwrap()]
}
/// `key kind line:column` of every site, in map order.
fn sites(map: &str) -> Vec<String> {
    let (_, sites) = map.split_once("\"sites\":").unwrap();
    sites
        .split('{')
        .skip(1)
        .map(|site| {
            let key = field(site, "semantic_id").strip_prefix("u/p.atto::");
            let (kind, line, column) = (
                field(site, "kind"),
                field(site, "line"),
                field(site, "column"),
            );
            format!("{} {kind} {line}:{column}", key.unwrap())
        })
        .collect()
}
/// The result, then `key kind line:column hits` for each site.
fn counted(name: &str, source: &str) -> String {
    let dir = dir(name, source);
    let object = ok(cover(&dir));
    let sites = sites(&fs::read_to_string(dir.0.join("map.json")).unwrap());
    fs::write(dir.0.join("host.c"), nominal_guest::HOST).unwrap();
    fs::write(dir.0.join("guest.o"), object).unwrap();
    ok(Command::new("cc")
        .current_dir(&dir.0)
        .arg(format!("-DCOVERAGE_SITES={}", sites.len()))
        .args(["host.c", "guest.o", "-o", "guest"])
        .output()
        .unwrap());
    let out = ok(Command::new(dir.0.join("guest")).output().unwrap());
    let out = String::from_utf8(out).unwrap();
    let (result, hits) = out.split_once('\n').unwrap();
    let rows = sites.iter().zip(hits.lines());
    let rows: String = rows
        .map(|(site, hits)| format!("{site} {hits}\n"))
        .collect();
    format!("{result}\n{rows}")
}
fn check(name: &str) {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/coverage-nominal");
    let source = fs::read_to_string(base.join(format!("{name}.atto"))).unwrap();
    let expected = fs::read_to_string(base.join(format!("{name}.expected"))).unwrap();
    assert_eq!(counted(name, &source), expected, "{name}");
    let plain = nominal_guest::run(&source).map(|value| value.to_string());
    let result = expected.lines().next().unwrap();
    assert_eq!(plain.as_deref().unwrap_or("checked failure"), result);
}

#[test]
fn conditional_forms_count_as_in_the_reference_compiler() {
    ["elif", "conditional-forms", "negated", "guard"]
        .into_iter()
        .for_each(check);
}

#[test]
fn loops_and_classes_count_as_in_the_reference_compiler() {
    ["loops", "class"].into_iter().for_each(check);
}

#[test]
fn matches_count_as_in_the_reference_compiler() {
    [
        "option-match",
        "int-match",
        "returned-match",
        "returned-blocks",
        "early-return",
    ]
    .into_iter()
    .for_each(check);
}

#[test]
fn a_checked_failure_keeps_the_hits_before_it() {
    check("checked-failure");
}

#[test]
fn a_counter_does_not_split_a_field_exchange() {
    // The reference compiler refuses this program. Each statement runs twice.
    let counts = counted(
        "exchange",
        "define class Holder as
    pub let mut Array<int> items = new Array<int>();
end
fnc swap(mut Holder h): int {
    let Array<int> old = take! h.items;
    set h.items <- new Array<int>();
    return old.size;
}
pub fnc main(): int {
    let mut Holder h = new Holder();
    return swap(borrow! mut h) + swap(borrow! mut h);
}
",
    );
    assert_eq!(
        counts,
        "0
main/0 function 9:9 1
main/0/site/0 region 10:5 1
main/0/site/1 region 11:5 1
swap/1 function 4:5 2
swap/1/site/0 region 5:5 2
swap/1/site/1 region 6:5 2
swap/1/site/2 region 7:5 2
"
    );
}

#[test]
fn ordinary_objects_have_no_counters_and_builds_repeat() {
    let source = "fnc f(int a): int { if a > 3 { return 5; } return 2; }
pub fnc main(): int { return f(1); }
";
    let dir = dir("plain", source);
    let named = |object: &[u8]| object.windows(20).any(|w| w == b"atto_cov_counters_v1");
    let plain = ok(compiler(&dir, &["emit-hosted-nominal-object-v1", "p.atto"]));
    let covered = ok(cover(&dir));
    assert!(!named(&plain) && named(&covered));
    // A map belongs to one object and is never overwritten.
    let again = cover(&dir);
    assert!(!again.status.success() && again.stdout.is_empty());
    let map = fs::read(dir.0.join("map.json")).unwrap();
    fs::remove_file(dir.0.join("map.json")).unwrap();
    assert_eq!(ok(cover(&dir)), covered);
    assert_eq!(fs::read(dir.0.join("map.json")).unwrap(), map);
}

#[test]
fn programs_without_a_counter_lowering_are_refused() {
    let main = "pub fnc main(): int { return 0; }";
    for (name, source) in [
        (
            "try",
            "fnc f(int a): int { try { return a; } catch (e) { return 7; } }",
        ),
        ("generic", "fnc first<T>(T a, T b): T { return a; }"),
        (
            "value-match",
            "fnc f(Option<int> o): int { val int x = match o over on Some(v) -> v, on None -> 1, end; return x; }",
        ),
        (
            "receiver",
            "define class C as pub let int v = 0; end pub mtd (C self) get(): int { return self.v; }",
        ),
    ] {
        let dir = dir(name, &format!("{source}\n{main}\n"));
        ok(compiler(&dir, &["emit-hosted-nominal-object-v1", "p.atto"]));
        let refused = cover(&dir);
        let message = String::from_utf8_lossy(&refused.stderr).into_owned();
        assert!(
            !refused.status.success() && refused.stdout.is_empty(),
            "{name}"
        );
        assert!(
            message.contains("E_COVERAGE_UNSUPPORTED"),
            "{name}: {message}"
        );
        assert!(!dir.0.join("map.json").exists(), "{name}");
    }
}
