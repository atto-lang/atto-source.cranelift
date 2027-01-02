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
    ["loops", "class", "outside-method"]
        .into_iter()
        .for_each(check);
}

#[test]
fn failures_and_cleanups_count_as_in_the_reference_compiler() {
    ["try", "defer"].into_iter().for_each(check);
}

/// The keys and hits are those of atto-source.rs.
#[test]
fn a_deferred_block_with_values_of_its_own_counts_once_per_exit() {
    let source = "fnc note(int a): int { return a; }
fnc given(int a): int {
  let mut n = 1;
  defer (|int x| -> || -> { note(x); })(a + 1);
  set n <- a;
  return n;
}
pub fnc main(): int { return given(4) + given(5); }
";
    let counts = counted("given", source);
    let given: Vec<_> = counts
        .lines()
        .filter(|row| row.starts_with("given/1"))
        .collect();
    assert_eq!(
        given,
        [
            "given/1 function 2:5 2",
            "given/1/coverage/4 cleanup 4:3 2",
            "given/1/site/0 region 3:3 2",
            "given/1/site/1 region 4:3 2",
            "given/1/site/2 region 4:29 2",
            "given/1/site/3 region 5:3 2",
            "given/1/site/4 region 6:3 2",
        ]
    );
}

/// Each clause counts on its own. atto-source.rs has no second clause.
#[test]
fn a_try_value_counts_like_the_statement() {
    let counts = counted(
        "try-value",
        "fnc checked(int x): int { if x < 0 { throw! Error(\"negative\"); } return x; }
fnc value(int a): int {
  val int r = try
    checked(a);
  catch (e)
    7;
  finally
    checked(1);
  end;
  return r;
}
fnc statement(int a): int {
  let mut r = 0;
  do try
    set r <- checked(a);
  catch (e)
    set r <- 7;
  finally
    checked(1);
  end
  return r;
}
pub fnc main(): int { return value(3) + value(-1) + statement(3) + statement(-1); }
",
    );
    assert!(counts.starts_with("20\n"), "{counts}");
    for wanted in [
        "value/1/coverage/4 error 3:15 1",
        "value/1/coverage/6 cleanup 3:15 2",
        "value/1/site/1 region 4:5 2",
        "value/1/site/2 region 6:5 1",
        "value/1/site/3 region 8:5 2",
        "statement/1/coverage/5 error 14:3 1",
        "statement/1/coverage/7 cleanup 14:3 2",
        "statement/1/site/2 region 15:5 2",
        "statement/1/site/3 region 17:5 1",
        "statement/1/site/4 region 19:5 2",
    ] {
        assert!(
            counts.lines().any(|line| line == wanted),
            "{wanted}\n{counts}"
        );
    }
}
#[test]
fn every_catch_clause_has_a_counter() {
    let source = "define class Missing extends Error as pub val int id; end
fnc find(int a): int {
  if a == 1 { throw new Missing(\"no\", 5); }
  if a == 2 { throw new Error(\"bad\"); }
  return a;
}
fnc f(int a): int {
  try { return find(a); }
  catch (Missing e) { return e.id; }
  catch (e) { return 7; }
}
pub fnc main(): int { return f(1) + f(2) + f(2) + f(3); }
";
    let counts = counted("clauses", source);
    let errors: Vec<_> = counts
        .lines()
        .filter(|row| row.contains(" error "))
        .collect();
    assert_eq!(
        errors,
        [
            "f/1/coverage/4 error 9:3 1",
            "f/1/coverage/6 error 10:3 2",
            "find/1/site/1 error 3:15 1",
            "find/1/site/3 error 4:15 2",
        ]
    );
    assert!(counts.starts_with("22\n"), "{counts}");
}

#[test]
fn matches_count_as_in_the_reference_compiler() {
    [
        "option-match",
        "int-match",
        "returned-match",
        "returned-blocks",
        "early-return",
        "bound-match",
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
    let source = "define module m as pub fnc one(): int { return 1; } end
pub fnc main(): int { return 0; }
";
    let dir = dir("module", source);
    ok(compiler(&dir, &["emit-hosted-nominal-object-v1", "p.atto"]));
    let refused = cover(&dir);
    let message = String::from_utf8_lossy(&refused.stderr).into_owned();
    assert!(!refused.status.success() && refused.stdout.is_empty());
    assert!(message.contains("E_COVERAGE_UNSUPPORTED"), "{message}");
    assert!(!dir.0.join("map.json").exists());
}

/// A generic function or class is one declaration, so the hits of its copies are
/// added up. One that is never used has no copy and no hits.
#[test]
fn the_copies_of_a_generic_declaration_count_together() {
    let source = "define class Pair<T> as
  pub val T left;
  pub val T right;
  pub pick(bool first): T {
    if first { return self.left; }
    return self.right;
  }
end
fnc choose<T>(bool first, T a, T b): T {
  return new Pair<T>(a, b).pick(first);
}
fnc never<T>(T a): T { return a; }
pub fnc main(): int {
  val s = choose<String>(false, \"a\", \"bcd\");
  return choose<int>(true, 1, 2) + choose(false, 4, 5) + s.length;
}
";
    let counts = counted("copies", source);
    assert_eq!(
        counts.lines().collect::<Vec<_>>(),
        [
            "9",
            "Pair.pick/1 function 4:7 3",
            "Pair.pick/1/coverage/4 branch 5:5 2",
            "Pair.pick/1/g0 branch 5:8 1",
            "Pair.pick/1/site/0 region 5:5 3",
            "Pair.pick/1/site/1 region 5:16 1",
            "Pair.pick/1/site/2 region 6:5 2",
            "choose/3 function 9:5 3",
            "choose/3/site/0 region 10:3 3",
            "main/0 function 13:9 1",
            "main/0/site/0 region 14:3 1",
            "main/0/site/1 region 15:3 1",
            "never/1 function 12:5 0",
            "never/1/site/0 region 12:24 0",
        ]
    );
}

/// The statements of a lambda count for the function that it is written in, and a
/// value after the arrow is a statement.
#[test]
fn the_statements_of_a_lambda_count_when_it_is_called() {
    let source = "fnc twice(fnc(int) => int f, int n): int {
  return f(f(n));
}
pub fnc main(): int {
  val base = 10;
  val add = |int x| -> x + base;
  val pick = |int a, int b|: int -> {
    if a > b {
      return a;
    }
    return b;
  };
  val never = || -> 7;
  val t = twice(|x| -> x * 2, 3);
  return add(1) + add(2) + pick(1, 5) + pick(6, 5) + t;
}
";
    let counts = counted("lambdas", source);
    assert_eq!(
        counts.lines().collect::<Vec<_>>(),
        [
            "46",
            "main/0 function 4:9 1",
            "main/0/coverage/8 branch 8:5 1",
            "main/0/g0 branch 8:10 1",
            "main/0/site/0 region 5:3 1",
            "main/0/site/1 region 6:3 1",
            "main/0/site/10 region 14:24 2",
            "main/0/site/11 region 15:3 1",
            "main/0/site/2 region 6:24 2",
            "main/0/site/3 region 7:3 1",
            "main/0/site/4 region 8:5 2",
            "main/0/site/5 region 9:7 1",
            "main/0/site/6 region 11:5 1",
            "main/0/site/7 region 13:3 1",
            "main/0/site/8 region 13:21 0",
            "main/0/site/9 region 14:3 1",
            "twice/2 function 1:5 1",
            "twice/2/site/0 region 2:3 1",
        ]
    );
}

/// The arms of a `match` count wherever its value goes. atto-source.rs has only
/// those that are returned or bound to a local.
#[test]
fn the_arms_of_a_match_in_an_expression_are_statements() {
    let source = "fnc twice(int n): int { return n * 2; }
fnc f(Option<int> o, int k): int {
  let int sum = k + twice(match o over on Some(v) -> v, on None -> 1, end);
  set sum <- match o over
    on Some(v) -> sum + v,
    on None -> match k over on 1 -> sum, on _ -> 0, end,
  end;
  return sum;
}
pub fnc main(): int { return f(Some(4), 1) + f(None, 1) + f(None, 2); }
";
    assert_eq!(
        counted("inner-match", source).lines().collect::<Vec<_>>(),
        [
            "16",
            "f/2 function 2:5 3",
            "f/2/site/0 region 3:3 3",
            "f/2/site/1 region 3:40 1",
            "f/2/site/2 region 3:57 2",
            "f/2/site/3 region 4:3 3",
            "f/2/site/4 region 5:5 1",
            "f/2/site/5 region 6:5 2",
            "f/2/site/6 region 6:29 1",
            "f/2/site/7 region 6:42 1",
            "f/2/site/8 region 8:3 3",
            "main/0 function 10:9 1",
            "main/0/site/0 region 10:23 1",
            "twice/1 function 1:5 3",
            "twice/1/site/0 region 1:25 3",
        ]
    );
}
