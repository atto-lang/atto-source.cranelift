//! `emit-profile-nominal-object-v1`: calls, normal exits and failing exits of
//! every source function (atto-profiler CALL_COUNTS_V1). Entries must equal the
//! function hits that atto-source.rs counts for the same source.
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
    let path = std::env::temp_dir().join(format!("atto-nomprof-{name}-{}", std::process::id()));
    fs::create_dir(&path).expect("exclusive test directory");
    fs::write(path.join("p.atto"), source).unwrap();
    Dir(path)
}
fn emit(dir: &Dir, mode: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .current_dir(&dir.0)
        .args([mode, "p.atto", "u/p.atto", "map.json"])
        .output()
        .unwrap()
}
fn ok(o: Output) -> Vec<u8> {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    o.stdout
}
/// The result, then `(function, [entered, normal, exceptional])` in map order.
fn calls(name: &str, source: &str) -> (String, Vec<(String, [u64; 3])>) {
    let dir = dir(name, source);
    let object = ok(emit(&dir, "emit-profile-nominal-object-v1"));
    let map = fs::read_to_string(dir.0.join("map.json")).unwrap();
    let functions: Vec<_> = map
        .split("\"semantic_id\":\"u/p.atto::")
        .skip(1)
        .map(|site| site[..site.find('"').unwrap()].to_owned())
        .collect();
    fs::write(dir.0.join("host.c"), nominal_guest::HOST).unwrap();
    fs::write(dir.0.join("guest.o"), object).unwrap();
    ok(Command::new("cc")
        .current_dir(&dir.0)
        .arg(format!("-DCOVERAGE_SITES={}", functions.len() * 3))
        .arg("-Datto_cov_counters_v1=atto_prof_calls_v1")
        .args(["host.c", "guest.o", "-o", "guest"])
        .output()
        .unwrap());
    let out = ok(Command::new(dir.0.join("guest")).output().unwrap());
    let out = String::from_utf8(out).unwrap();
    let (result, counts) = out.split_once('\n').unwrap();
    let counts: Vec<u64> = counts.lines().map(|n| n.parse().unwrap()).collect();
    let rows = counts.as_chunks::<3>().0.iter().copied();
    (result.to_owned(), functions.into_iter().zip(rows).collect())
}
fn check(name: &str, source: &str, result: &str, expected: &[(&str, [u64; 3])]) {
    let (actual, rows) = calls(name, source);
    let rows: Vec<_> = rows.iter().map(|(key, row)| (key.as_str(), *row)).collect();
    assert_eq!((actual.as_str(), rows.as_slice()), (result, expected));
}

#[test]
fn entries_equal_the_reference_function_hits_and_every_call_ends() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/coverage-nominal");
    for name in [
        "class",
        "conditional-forms",
        "early-return",
        "loops",
        "returned-match",
    ] {
        let source = fs::read_to_string(base.join(format!("{name}.atto"))).unwrap();
        let expected = fs::read_to_string(base.join(format!("{name}.expected"))).unwrap();
        let (result, rows) = calls(name, &source);
        assert_eq!(Some(result.as_str()), expected.lines().next(), "{name}");
        let entered: Vec<_> = rows
            .iter()
            .map(|(key, [entered, normal, exceptional])| {
                assert_eq!((entered, 0), (normal, *exceptional), "{name}: {key}");
                format!("{key} {entered}")
            })
            .collect();
        let hits: Vec<_> = expected
            .lines()
            .filter_map(|line| line.split_once(" function "))
            .map(|(key, rest)| format!("{key} {}", rest.rsplit(' ').next().unwrap()))
            .collect();
        assert_eq!(entered, hits, "{name}");
    }
}

#[test]
fn a_failure_is_an_exceptional_exit_of_every_open_call() {
    check(
        "overflow",
        "fnc grow(int n): int { if n > 1 { return n * 9223372036854775807; } return n; }
pub fnc main(): int { val a = grow(1); return grow(a + 1); }
",
        "checked failure",
        &[("grow/1", [2, 1, 1]), ("main/0", [1, 0, 1])],
    );
    check(
        "throw",
        "fnc pick(int n): int { if n > 1 { throw! new Error(\"no\"); } return n; }
fnc outer(int n): int { return pick(n) + 1; }
pub fnc main(): int { return outer(1) + outer(2) + outer(1); }
",
        "checked failure",
        &[
            ("main/0", [1, 0, 1]),
            ("outer/1", [2, 1, 1]),
            ("pick/1", [2, 1, 1]),
        ],
    );
}

/// A generic function is one function, whatever types it is used with.
#[test]
fn the_calls_of_all_copies_of_a_generic_function_are_added_up() {
    check(
        "generic",
        "fnc first<T>(T a, T b): T { return a; }
fnc never<T>(T a): T { return a; }
define class Box<T> as
  val T item;
  constructor(T item) { self.item = item; }
  pub fnc size(self)(): int { return 1; }
  pub fnc unused(self)(): int { return 2; }
end
pub fnc main(): int {
  val a = new Box<int>(1);
  val b = new Box<string>(\"b\");
  val s = first<string>(\"a\", \"b\");
  return first<int>(1, 2) + first<int>(3, 4) + s.length + a.size() + b.size();
}
",
        "7",
        &[
            ("Box.constructor/1", [2, 2, 0]),
            ("Box.size/0", [2, 2, 0]),
            ("Box.unused/0", [0, 0, 0]),
            ("first/2", [3, 3, 0]),
            ("main/0", [1, 1, 0]),
            ("never/1", [0, 0, 0]),
        ],
    );
}

#[test]
fn a_call_past_the_depth_limit_does_not_enter() {
    let source = "fnc down(int n): int { return down(n + 1); }
pub fnc main(): int { return down(0); }
";
    let (result, rows) = calls("depth", source);
    assert_eq!(result, "checked failure");
    let [entered, normal, exceptional] = rows[0].1;
    assert!(entered > 1 && normal == 0 && exceptional == entered);
    assert_eq!(rows[1].1, [1, 0, 1]);
}

#[test]
fn refused_programs_write_nothing_and_maps_are_not_overwritten() {
    let refused = dir(
        "refused",
        "define module m as
  pub fnc one(): int { return 1; }
end
pub fnc main(): int { return m.one(); }
",
    );
    let out = emit(&refused, "emit-profile-nominal-object-v1");
    assert!(!out.status.success() && out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("E_COVERAGE_UNSUPPORTED"));
    assert!(!refused.0.join("map.json").exists());

    let dir = dir("plain", "pub fnc main(): int { return 4; }\n");
    let object = ok(emit(&dir, "emit-profile-nominal-object-v1"));
    let named = |name: &[u8]| object.windows(name.len()).any(|w| w == name);
    assert!(named(b"atto_prof_calls_v1") && !named(b"atto_cov_counters_v1"));
    assert!(
        !emit(&dir, "emit-profile-nominal-object-v1")
            .status
            .success()
    );
}
