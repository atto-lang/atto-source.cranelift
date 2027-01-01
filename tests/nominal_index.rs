//! `--index-nominal-facts-v1`: atto-index facts-v1 of a nominal source. The
//! `.index` files hold what atto-source.rs exports for the same source, without
//! the fields that this backend words differently or does not export.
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
    let path = std::env::temp_dir().join(format!("atto-nomix-{name}-{}", std::process::id()));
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
fn facts(name: &str, source: &str) -> Vec<String> {
    let dir = dir(name, source);
    let out = compiler(&dir, &["--index-nominal-facts-v1", "p.atto", "p.atto"]);
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{name}: {error}");
    let text = String::from_utf8(out.stdout).unwrap();
    text.lines().map(String::from).collect()
}
fn of_kind<'a>(facts: &'a [String], kind: &str) -> Vec<&'a String> {
    let start = format!("{{\"kind\":\"{kind}\"");
    facts.iter().filter(|row| row.starts_with(&start)).collect()
}
/// A record without the text and reads of a guard or call, and without the gaps.
fn shared(row: &str) -> String {
    for last in [",\"coverage\":", ",\"args\":"] {
        if let Some((row, _)) = row.split_once(last) {
            return format!("{row}}}");
        }
    }
    match (row.find(",\"text\":"), row.rfind(",\"negates\":")) {
        (Some(from), Some(to)) => format!("{}{}", &row[..from], &row[to..]),
        _ => row.into(),
    }
}

#[test]
fn functions_guards_and_sites_are_those_of_the_reference_compiler() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut compared = 0;
    let folders = ["coverage-nominal", "index-actors"];
    for entry in folders.map(|name| fs::read_dir(base.join(name)).unwrap()) {
        compared += compare(entry);
    }
    assert_eq!(compared, 15);
}
fn compare(entries: fs::ReadDir) -> usize {
    let mut compared = 0;
    for entry in entries {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|extension| extension != "atto") {
            continue;
        }
        let name = path.file_stem().unwrap().to_str().unwrap();
        let facts = facts(name, &fs::read_to_string(&path).unwrap());
        assert!(
            facts[0].contains(r#""outcome":"accepted","diagnostic":null,"precision":"start-pos""#)
        );
        // atto-source.rs does not resolve constructor calls.
        let known = |row: &&String| !(row.contains("\"callee\":") && row.contains(".constructor/"));
        let rows = facts[1..].iter().filter(known);
        let mut rows: Vec<_> = rows.map(|row| shared(row)).collect();
        rows.sort_unstable();
        let expected = fs::read_to_string(path.with_extension("index")).unwrap();
        assert_eq!(rows.join("\n") + "\n", expected, "{name}");
        compared += 1;
    }
    compared
}

/// `caller kind callee certainty` for every call.
fn call_kinds(facts: &[String]) -> Vec<String> {
    let field = |row: &str, name: &str| {
        let (_, rest) = row.split_once(&format!("\"{name}\":\"")).unwrap();
        rest.split_once('"').unwrap().0.to_owned()
    };
    let rows = of_kind(facts, "call").into_iter();
    rows.map(|row| {
        let [from, kind, to] = ["fn", "call_kind", "callee"].map(|name| field(row, name));
        format!("{from} {kind} {to} {}", field(row, "certainty"))
    })
    .collect()
}

/// A member is compiled into each of its callers, so the checked program has
/// its body several times. The facts have it once.
#[test]
fn a_member_called_twice_keeps_its_calls() {
    let source = "define actor Worker as
  fnc one(int x): int { return x + 1; }
  fnc two(int x): int { val y = self.one(x); return self.one(y) + helper(y); }
  receive(ActorMail<int> mail): void {
    stdio.println(self.two(mail.value));
    stdio.println(self.two(3) + self.two(4));
  }
end
fnc helper(int x): int { return x * 2; }
pub fnc main(): int { val w = spawn Worker(); w.send(1); return 0; }
";
    let facts = facts("inlined", source);
    assert_eq!(
        call_kinds(&facts),
        [
            "Worker.two/1 call Worker.one/1 EXACT",
            "Worker.two/1 call Worker.one/1 EXACT",
            "Worker.two/1 call helper/1 EXACT",
            "Worker.receive/1 call Worker.two/1 EXACT",
            "Worker.receive/1 call Worker.two/1 EXACT",
            "Worker.receive/1 call Worker.two/1 EXACT",
            "main/0 spawn actor:Worker EXACT",
            "main/0 send Worker.receive/1 EXACT",
        ]
    );
}

/// Call counters do not reach into actors yet, and say so.
#[test]
fn suspending_and_failing_actors_have_facts() {
    let source = "define actor Worker as
  let int total = 0;
  on_start(): void using state.write { self.handle_state(critical-write |s| -> { s.total = 1; }); }
  susp receive(ActorMail<bool> mail): void {
    if mail.value { panic! new Error(\"stop\"); }
    stdio.println(1);
  }
end
pub fnc main(): int { val w = spawn Worker(); w.send(false); return 0; }
";
    let facts = facts("failing", source);
    let functions = of_kind(&facts, "function");
    assert_eq!(functions.len(), 3, "{functions:?}");
    for (id, line, column) in [("on_start/0", 3, 3), ("receive/1", 4, 8)] {
        let id = format!("\"Worker.{id}\"");
        let place = format!("\"line\":{line},\"col\":{column},");
        let found = functions.iter().find(|row| row.contains(&id)).unwrap();
        assert!(found.contains(&place), "{found}");
        assert!(found.contains("\"owner\":\"actor:Worker\""), "{found}");
    }
    let mail = of_kind(&facts, "binding");
    assert_eq!(mail.len(), 1);
    assert!(mail[0].contains(r#""type":"bool","mutable":false,"role":"mail""#));

    let dir = dir("failing-map", source);
    let args = ["emit-profile-nominal-object-v1", "p.atto", "p.atto", "m"];
    let out = compiler(&dir, &args);
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && out.stdout.is_empty());
    assert!(error.contains("E_PROFILE_UNSUPPORTED"), "{error}");
    assert!(!dir.0.join("m").exists());
}

/// A `for ... of` loop takes a guard number (atto.tool-hooks.v1), and coverage
/// counts the same keys that the index names.
#[test]
fn index_and_coverage_agree_on_a_loop_over_an_array() {
    let source = "fnc sum(Array<int> xs, int lim): int {
  let int s = 0;
  for (const x of xs) {
    if x > lim { s = s + x; }
  }
  if s > 3 { return s; }
  return 0;
}
pub fnc main(): int { val Array<int> a = [1, 2, 3]; return sum(a, 1); }
";
    let facts = facts("for-of", source);
    let guards = of_kind(&facts, "guard");
    let expected = [
        r#""sum/2/g0","fn":"sum/2","parent":null,"form":"for-in","arm":0,"line":3,"col":3,"text":"xs""#,
        r#""sum/2/g1","fn":"sum/2","parent":"sum/2/g0","form":"if","arm":0,"line":4,"col":10,"text":"x > lim""#,
        r#""sum/2/g2","fn":"sum/2","parent":null,"form":"if","arm":0,"line":6,"col":8,"text":"s > 3""#,
    ];
    assert_eq!(guards.len(), expected.len());
    for (guard, expected) in guards.iter().zip(expected) {
        assert!(guard.contains(expected), "{guard}");
    }
    let dir = dir("for-of-map", source);
    let args = ["emit-coverage-nominal-object-v1", "p.atto", "p.atto", "m"];
    let out = compiler(&dir, &args);
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
    let map = fs::read_to_string(dir.0.join("m")).unwrap();
    assert!(map.contains("::sum/2/g1\"") && map.contains("::sum/2/g2\""));
    assert!(!map.contains("::sum/2/g0\""), "a loop has no arms");
    for site in of_kind(&facts, "site") {
        let key = site.split('"').nth(7).unwrap();
        assert!(map.contains(&format!("\"p.atto::{key}\"")), "{key}");
    }
}

#[test]
fn guard_text_is_the_written_condition() {
    let source = "fnc f(string s, int n): int {
  if s == \"a\\\"\u{e9}\" { return 1; }
  unless n > 1 { return 2; }
  while n < 0 do return 3; done
  for (let int i = 0; i < n; i++) do return i; done
  if n == 2 do return 4; elif n == 3 do return 5; else return 6; fi
}
pub fnc main(): int { return f(\"b\", 2); }
";
    let facts = facts("text", source);
    let texts: Vec<_> = of_kind(&facts, "guard")
        .into_iter()
        .map(|row| {
            let from = row.find("\"text\":").unwrap() + 7;
            &row[from..row.find(",\"reads\":").unwrap()]
        })
        .collect();
    let expected = [
        "\"s == \\\"a\\\\\\\"\u{e9}\\\"\"",
        "\"unless n > 1\"",
        "\"n < 0\"",
        "\"(let int i = 0; i < n; i++)\"",
        "\"n == 2\"",
        "\"n == 3\"",
        "\"else\"",
    ];
    assert_eq!(texts, expected);
}

#[test]
fn every_function_says_what_is_missing() {
    let source = "fnc plain(): int { stdio.println(\"p\"); return 1; }
fnc pick(Option<int> o): int {
  match o over
    on Some(v) -> { return v; }
    on None -> { return 0; }
  end
}
pub fnc main(): int { return plain() + pick(None); }
";
    let facts = facts("gaps", source);
    let gaps: Vec<_> = of_kind(&facts, "function")
        .into_iter()
        .map(|row| row.split_once("\"coverage\":").unwrap().1)
        .collect();
    let expected = [
        r#""builtin-or-unresolved-calls-not-exported""#,
        r#""guard-reads-not-exported","match arms are guarded by the subject only""#,
        r#""call-argument-reads-not-exported""#,
    ]
    .map(|gaps| {
        format!(
            r#""partial","gaps":["locals-and-references-not-exported",{gaps}],"rejected":null}}"#
        )
    });
    assert_eq!(gaps, expected);
}

/// `caller callee certainty line:column guard` for every call.
fn calls(facts: &[String]) -> Vec<String> {
    let value = |row: &str, name: &str| {
        let (_, rest) = row.split_once(&format!("\"{name}\":")).unwrap();
        let end = rest.find(",\"").unwrap();
        rest[..end].trim_matches('"').to_owned()
    };
    let text = |row: &&String| {
        let [caller, callee, certainty, line, column, guard] =
            ["fn", "callee", "certainty", "line", "col", "guard"].map(|name| value(row, name));
        format!("{caller} {callee} {certainty} {line}:{column} {guard}")
    };
    of_kind(facts, "call").iter().map(text).collect()
}

#[test]
fn calls_are_those_the_checker_resolved() {
    let source = "define class Box2 as
  pub let int v = 0;
  pub constructor(int v) { self.v = inc(v); }
  pub fnc get(): int { return self.v; }
end
define class Cup as
  pub let int v = 1;
  pub fnc get(): int { return self.v; }
end
fnc inc(int n): int { return n + 1; }
fnc twice(int n): int -> inc(inc(n));
pub fnc main(): int {
  val b = new Box2(3);
  val c = new Cup();
  if inc(1) > 5 do
    return 0;
  elif twice(2) > 100 do
    return inc(7);
  fi
  for (let int i = inc(0); i < inc(2); i++) do stdio.println(to_string(inc(i))); done
  val int k = c.get();
  return b.get() + c.get() + k;
}
";
    let facts = facts("calls", source);
    let expected = [
        "Box2.constructor/1 inc/1 EXACT 3:37 null",
        "twice/1 inc/1 EXACT 11:30 null",
        "twice/1 inc/1 EXACT 11:26 null",
        "main/0 Box2.constructor/1 EXACT 13:11 null",
        "main/0 inc/1 EXACT 15:6 null",
        "main/0 twice/1 EXACT 17:8 null",
        "main/0 inc/1 EXACT 18:12 main/0/g1",
        "main/0 inc/1 EXACT 20:20 null",
        "main/0 inc/1 EXACT 20:32 null",
        "main/0 inc/1 EXACT 20:72 main/0/g2",
        "main/0 Cup.get/0 EXACT 21:16 null",
    ];
    assert_eq!(calls(&facts), expected);
    // `b.get() + c.get()` names two methods, and the output call is a builtin.
    let main = of_kind(&facts, "function").pop().unwrap();
    assert!(main.contains("builtin-or-unresolved-calls-not-exported"));
}

#[test]
fn an_interface_call_names_every_implementation() {
    let source = "define interface Shape as
  size(): int;
end
define class Dot implements Shape as
  pub fnc size(): int { return 1; }
end
define class Bar implements Shape as
  pub fnc size(): int { return 5; }
end
fnc measure(Shape s): int { return s.size(); }
pub fnc main(): int {
  val d = new Dot();
  val b = new Bar();
  return measure(d) + measure(b);
}
";
    let facts = facts("interface", source);
    let expected = [
        "measure/1 Bar.size/0 MAY 10:37 null",
        "measure/1 Dot.size/0 MAY 10:37 null",
        "main/0 measure/1 EXACT 14:10 null",
        "main/0 measure/1 EXACT 14:23 null",
    ];
    assert_eq!(calls(&facts), expected);
}

#[test]
fn unsupported_and_wrong_programs_give_no_facts() {
    for (name, source, expected) in [
        (
            "try",
            "fnc f(int a): int { try { return a; } catch (e) { return 7; } }
pub fnc main(): int { return 0; }",
            "E_INDEX_UNSUPPORTED",
        ),
        (
            "wrong",
            "pub fnc main(): int { return true; }",
            "E_NOMINAL_SOURCE",
        ),
    ] {
        let dir = dir(name, source);
        let out = compiler(&dir, &["--index-nominal-facts-v1", "p.atto", "p.atto"]);
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && out.stdout.is_empty(), "{name}");
        assert!(error.contains(expected), "{name}: {error}");
        assert!(!error.contains("E_COVERAGE"), "{name}: {error}");
    }
}

/// The interface that `atto-index update --attoc orescranelift` uses.
#[test]
fn the_index_tool_gets_facts_or_the_reason_why_not() {
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let ask = |dir: &Dir, more: &[&str]| {
        let args = ["--check", "p.atto", "--index", "out", "--index-unit"];
        let out = compiler(dir, &[&args[..], more].concat());
        let text = fs::read_to_string(dir.0.join("out")).ok();
        let _ = fs::remove_file(dir.0.join("out"));
        (out.status.code(), out.stderr.len(), text)
    };
    let source = "pub fnc main(): int {\n  return 0;\n}\n"; // the probe of atto-index
    let good = dir("check", source);
    let plain = facts("check-plain", source).join("\n") + "\n";
    assert_eq!(ask(&good, &["p.atto"]), (Some(0), 0, Some(plain.clone())));
    let revised = plain.replace(
        "\"compiler_git_sha\":null",
        &format!("\"compiler_git_sha\":\"{sha}\""),
    );
    assert!(revised != plain);
    let named = ["p.atto", "--compiler-git-sha", sha];
    assert_eq!(ask(&good, &named), (Some(0), 0, Some(revised)));

    // No facts, but the unit and the reason.
    for (name, source, code) in [
        ("type", "pub fnc main(): int { return true; }", None),
        (
            "import",
            "import { fnc f } from \"./f.atto\";\npub fnc main(): int { return f(); }",
            None,
        ),
        (
            "zero",
            "pub fnc main(): int { return 0; }\0",
            Some("E_INDEX_SOURCE"),
        ),
    ] {
        let (status, stderr, text) = ask(&dir(&format!("check-{name}"), source), &["p.atto"]);
        let text = text.unwrap();
        assert!(
            status == Some(1) && stderr > 0 && text.lines().count() == 1,
            "{name}: {text}"
        );
        assert!(
            text.contains("\"outcome\":\"rejected\",\"diagnostic\":{\"code\":\"E_"),
            "{text}"
        );
        assert!(
            code.is_none_or(|code| text.contains(&format!("\"code\":\"{code}\""))),
            "{text}"
        );
    }

    // Wrong use writes nothing, and a file that is there stays as it is.
    for more in [
        &[][..],
        &["../p.atto"],
        &["p.atto", "--compiler-git-sha"],
        &["p.atto", "--compiler-git-sha", "HEAD"],
        &["p.atto", "x"],
    ] {
        let (status, stderr, text) = ask(&good, more);
        assert!(
            status == Some(2) && stderr > 0 && text.is_none(),
            "{more:?}"
        );
    }
    fs::write(good.0.join("out"), "mine").unwrap();
    let (status, _, text) = ask(&good, &["p.atto"]);
    assert_eq!((status, text.as_deref()), (Some(2), Some("mine")));
}
