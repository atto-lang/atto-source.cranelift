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
/// A record without the text of a guard and without the gaps.
fn shared(row: &str) -> String {
    if let Some((row, _)) = row.split_once(",\"coverage\":") {
        return format!("{row}}}");
    }
    match (row.find(",\"text\":"), row.rfind(",\"reads\":")) {
        (Some(from), Some(to)) => format!("{}{}", &row[..from], &row[to..]),
        _ => row.into(),
    }
}

/// What a loop variable, the names of a match arm and a local with the value of a
/// `match` come from, and the names of a `catch` and a `defer`. atto-source.rs has no record for that.
const ONLY_HERE: &[&str] = &[
    r#""kind":"flow","fn":"main/0","dst":"main/0#v@0","src":"main/0#a@0","rel":"DERIVED_FROM","line":9,"col":16,"guard":"main/0/g0""#,
    r#""kind":"flow","fn":"look/1","dst":"look/1#v@0","src":"look/1#o@0","rel":"DERIVED_FROM","line":3,"col":5,"guard":"look/1/g0""#,
    r#""kind":"flow","fn":"main/0","dst":"main/0#v@0","src":"main/0#d@0","rel":"DERIVED_FROM","line":14,"col":5,"guard":"main/0/g0""#,
    r#""kind":"flow","fn":"h/1","dst":"h/1#v@0","src":"h/1#o@0","rel":"DERIVED_FROM","line":3,"col":5,"guard":"h/1/g0""#,
    r#""kind":"flow","fn":"h/1","dst":"h/1#v@1","src":"h/1#o@0","rel":"DERIVED_FROM","line":4,"col":5,"guard":"h/1/g0""#,
    r#""kind":"flow","fn":"h/1","dst":"h/1#v@0","src":"h/1#o@0","rel":"DERIVED_FROM","line":13,"col":5,"guard":"h/1/g0""#,
    r#""kind":"flow","fn":"h/1","dst":"h/1#v@1","src":"h/1#o@0","rel":"DERIVED_FROM","line":14,"col":5,"guard":"h/1/g0""#,
    r#""kind":"flow","fn":"size/2","dst":"size/2#v@0","src":"size/2#o@0","rel":"DERIVED_FROM","line":3,"col":5,"guard":"size/2/g0""#,
    r#""kind":"flow","fn":"size/2","dst":"size/2#x@0","src":"size/2#k@0","rel":"DERIVED_FROM","line":2,"col":3,"guard":null"#,
    r#""kind":"flow","fn":"size/2","dst":"size/2#x@0","src":"size/2#o@0","rel":"DERIVED_FROM","line":2,"col":3,"guard":null"#,
    r#""kind":"flow","fn":"size/2","dst":"size/2#x@0","src":"size/2#v@0","rel":"DERIVED_FROM","line":2,"col":3,"guard":null"#,
    r#""kind":"binding","id":"one/1#e@0","fn":"one/1","name":"e","type":"Error","mutable":false,"role":"local","param_index":null,"line":6,"col":43"#,
    r#""kind":"binding","id":"both/1#e@0","fn":"both/1","name":"e","type":"Error","mutable":false,"role":"local","param_index":null,"line":12,"col":18"#,
    r#""kind":"binding","id":"nested/1#e@0","fn":"nested/1","name":"e","type":"Error","mutable":false,"role":"local","param_index":null,"line":30,"col":18"#,
    r#""kind":"binding","id":"guarded/1#e@0","fn":"guarded/1","name":"e","type":"Error","mutable":false,"role":"local","param_index":null,"line":18,"col":40"#,
];
/// The value of a call in a `try`. atto-source.rs lists only the names in it.
fn called_in_try(expected: &str, rows: &[String]) -> Option<usize> {
    let (to, rest) = expected.split_once("\",\"src\":\"")?;
    let (_, place) = rest.split_once("\",\"rel\":\"DERIVED_FROM\"")?;
    let wanted = format!("\"RETURNED_FROM\"{place}");
    rows.iter()
        .position(|row| row.starts_with(&format!("{to}\",")) && row.ends_with(&wanted))
}
/// A result or a field that is a part of a value, or that is passed on directly.
/// atto-source.rs lists only the names in a value.
fn only_part(row: &str) -> bool {
    let Some((_, flow)) = row.split_once("\"dst\":\"") else {
        return false;
    };
    let (to, rest) = flow.split_once("\",\"src\":\"").unwrap();
    let (from, rest) = rest.split_once("\",\"rel\":\"").unwrap();
    let result = from.ends_with("#return");
    let passed = to.contains("#param") && (result || from.starts_with("field:"));
    passed || (result && rest.starts_with("DERIVED_FROM"))
}
/// The subject of a match is read before the match. atto-source.rs puts it under
/// the guard of the match.
fn before_match(row: &str, facts: &[String]) -> Option<String> {
    let (start, guard) = row.rsplit_once("\"guard\":")?;
    let id = format!("\"id\":{},", guard.trim_end_matches('}'));
    let guard = facts.iter().find(|row| row.contains(&id))?;
    if !row.starts_with("{\"kind\":\"ref\"") || !guard.contains("\"form\":\"match\"") {
        return None;
    }
    let (_, parent) = guard.split_once("\"parent\":")?;
    let (parent, _) = parent.split_once(",\"form\"")?;
    Some(format!("{start}\"guard\":{parent}}}"))
}

#[test]
fn functions_guards_and_sites_are_those_of_the_reference_compiler() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut compared = 0;
    let folders = ["coverage-nominal", "index-actors"];
    for entry in folders.map(|name| fs::read_dir(base.join(name)).unwrap()) {
        compared += compare(entry);
    }
    assert_eq!(compared, 19);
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
        // atto-source.rs does not resolve constructor calls, and names a method of a
        // built-in type after the variable. The fixtures have no built-ins.
        let known = |row: &&String| {
            let built_in = row.contains("\"builtin:");
            let call = row.contains("\"callee\":") && row.contains(".constructor/");
            let passed = row.contains(".constructor/") && row.contains("#param");
            let built = row.contains(".constructor/") && row.contains("\"RETURNED_FROM\"");
            !(built_in || call || passed || built)
        };
        let rows = facts[1..].iter().filter(known);
        let mut rows: Vec<_> = rows.map(|row| shared(row)).collect();
        let expected = fs::read_to_string(path.with_extension("index")).unwrap();
        let mut missing = Vec::new();
        for expected in expected.lines() {
            let same = |wanted: &str| rows.iter().position(|row| row == wanted);
            let found = same(expected)
                .or_else(|| same(&before_match(expected, &facts)?))
                .or_else(|| called_in_try(expected, &rows));
            match found {
                Some(at) => drop(rows.swap_remove(at)),
                None => missing.push(expected.to_owned()),
            }
        }
        rows.retain(|row| !only_part(row));
        rows.retain(|row| !ONLY_HERE.iter().any(|known| *row == format!("{{{known}}}")));
        rows.sort_unstable();
        assert!(
            missing.is_empty() && rows.is_empty(),
            "{name}: {missing:#?} {rows:#?}"
        );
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
            "Worker.receive/1 builtin builtin:stdio.println EXACT",
            "Worker.receive/1 call Worker.two/1 EXACT",
            "Worker.receive/1 call Worker.two/1 EXACT",
            "Worker.receive/1 builtin builtin:stdio.println EXACT",
            "main/0 spawn actor:Worker EXACT",
            "main/0 send Worker.receive/1 EXACT",
        ]
    );
}

/// Call counters have the functions that the index has.
#[test]
fn suspending_and_failing_actors_have_facts() {
    let source = "define actor Worker as
  state { let int total = 0; }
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
    let bindings = of_kind(&facts, "binding");
    assert_eq!(bindings.len(), 2);
    let mail = bindings.iter().find(|row| row.contains("#mail@0"));
    assert!(
        mail.unwrap()
            .contains(r#""type":"bool","mutable":false,"role":"mail""#)
    );

    let dir = dir("failing-map", source);
    let args = ["emit-profile-nominal-object-v1", "p.atto", "p.atto", "m"];
    let out = compiler(&dir, &args);
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
    let map = fs::read_to_string(dir.0.join("m")).unwrap();
    assert_eq!(map.matches("\"kind\":\"function\"").count(), 3, "{map}");
    for key in ["Worker.on_start/0", "Worker.receive/1", "main/0"] {
        assert!(map.contains(&format!("\"p.atto::{key}\"")), "{map}");
    }
}

/// A `for ... of` loop takes a guard number (atto.tool-hooks.v1), and coverage
/// counts the same keys that the index names.
#[test]
fn index_and_coverage_agree_on_a_loop_over_an_array() {
    let source = "fnc sum(Array<int> xs, int lim): int {
  let int s = 0;
  for (const x of xs) {
    if x > lim { set s <- s + x; }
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
        r#""full","gaps":[],"rejected":null}"#,
        r#""partial","gaps":["match arms are guarded by the subject only"],"rejected":null}"#,
        r#""full","gaps":[],"rejected":null}"#,
    ];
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
        "main/0 builtin:to_string EXACT 20:62 main/0/g2",
        "main/0 builtin:stdio.println EXACT 20:53 main/0/g2",
        "main/0 Cup.get/0 EXACT 21:16 null",
    ];
    assert_eq!(calls(&facts), expected);
    // `b.get() + c.get()` names two methods.
    let main = of_kind(&facts, "function").pop().unwrap();
    assert!(main.contains("unresolved-calls-not-exported"));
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
            "module",
            "define module m as
  pub fnc one(): int { return 1; }
end
pub fnc main(): int { return m.one(); }",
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

/// `defer` with values of its own: each is a local that gets its argument.
#[test]
fn caught_errors_and_deferred_values_are_locals() {
    let source = "fnc note(int a): int { return a; }
fnc f(int a): int {
  defer (|int x, int y| -> || -> { note(x + y); })(a, 7);
  try { return note(a); } catch (e) { return e.code; }
}
pub fnc main(): int { return f(1); }
";
    let facts = facts("deferred", source);
    let about = |kind: &str, name: &str| {
        let rows = of_kind(&facts, kind).into_iter();
        let rows = rows.filter(|row| row.contains(name));
        rows.cloned().collect::<Vec<_>>()
    };
    let locals = about("binding", "f/1#");
    let named = |name: &str, ty: &str, place: &str| {
        let row = format!("\"name\":\"{name}\",\"type\":\"{ty}\"");
        locals
            .iter()
            .any(|one| one.contains(&row) && one.contains(place))
    };
    assert!(named("x", "int", "\"line\":3,\"col\":15"), "{locals:#?}");
    assert!(named("y", "int", "\"line\":3,\"col\":22"), "{locals:#?}");
    assert!(named("e", "Error", "\"line\":4,\"col\":34"), "{locals:#?}");
    let to_x = about("flow", "\"dst\":\"f/1#x@0\"");
    assert_eq!(to_x.len(), 1, "{to_x:#?}");
    assert!(to_x[0].contains("\"src\":\"f/1#a@0\",\"rel\":\"COPIED_FROM\""));
    let passed = about("flow", "\"dst\":\"note/1#param0\",\"src\":\"f/1#");
    assert_eq!(passed.len(), 3, "{passed:#?}");
    // Nothing says what `e` was thrown by, so the function is not complete.
    let function = about("function", "\"id\":\"f/1\"");
    assert!(function[0].contains("sources-of-caught-errors-not-exported"));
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

/// Locals, references, flows and arguments in a short form, by function.
fn named(facts: &[String], function: &str) -> Vec<String> {
    let value = |row: &str, name: &str| {
        let (_, rest) = row.split_once(&format!("\"{name}\":")).unwrap();
        let end = rest.find(",\"").or_else(|| rest.rfind('}')).unwrap();
        let value = rest[..end].trim_matches('"');
        let value = value.strip_prefix(&format!("{function}#")).unwrap_or(value);
        value
            .strip_prefix(&format!("{function}/"))
            .unwrap_or(value)
            .to_owned()
    };
    let short = |row: &&String| {
        let get = |name: &str| value(row, name);
        let end = || format!("{}:{} {}", get("line"), get("col"), get("guard"));
        Some(match get("kind").as_str() {
            "binding" => format!(
                "{} {} {} {}",
                get("id"),
                get("type"),
                get("role"),
                get("mutable")
            ),
            "ref" => format!("{} {} {}", get("access"), get("binding"), end()),
            "field_ref" => format!("{} {} {}", get("access"), get("field"), end()),
            "flow" => format!("{} <- {} {} {}", get("dst"), get("src"), get("rel"), end()),
            _ => return None,
        })
    };
    let of = format!("\"fn\":\"{function}\"");
    facts
        .iter()
        .filter(|row| row.contains(&of))
        .filter_map(|row| short(&row))
        .collect()
}
fn gaps_of(facts: &[String], function: &str) -> String {
    let id = format!("\"id\":\"{function}\"");
    let row = facts.iter().find(|row| row.contains(&id)).unwrap();
    let (_, gaps) = row.split_once("\"gaps\":").unwrap();
    gaps.split_once(",\"rejected\"").unwrap().0.to_owned()
}

/// A name in an inner block or a later loop is another local.
#[test]
fn a_shadowing_local_is_its_own_binding() {
    let facts = facts(
        "shadow",
        "fnc f(int x, Array<int> xs): int {
  let int n = x;
  for (val y of xs) { set n <- n + y; }
  for (let int y = 0; y < 2; y++) { set n <- n + y; }
  if n > 1 { let int n = 7; stdio.println(n); }
  n++;
  return n;
}
pub fnc main(): int { return f(1, [1, 2]); }
",
    );
    assert_eq!(
        named(&facts, "f/2"),
        [
            "x@0 int param false",
            "xs@0 Array<int> param false",
            "n@0 int local true",
            "y@0 int local false",
            "y@1 int local true",
            "n@1 int local true",
            "read x@0 2:15 null",
            "write n@0 2:3 null",
            "read xs@0 3:17 null",
            "write y@0 3:12 g0",
            "read n@0 3:32 g0",
            "read y@0 3:36 g0",
            "write n@0 3:23 g0",
            "write y@1 4:8 null",
            "read y@1 4:23 null",
            "read y@1 4:30 null",
            "write y@1 4:30 null",
            "read n@0 4:46 g1",
            "read y@1 4:50 g1",
            "write n@0 4:37 g1",
            "read n@0 5:6 null",
            "write n@1 5:14 g2",
            "read n@1 5:43 g2",
            "read n@0 6:3 null",
            "write n@0 6:3 null",
            "read n@0 7:10 null",
            "n@0 <- x@0 COPIED_FROM 2:3 null",
            "y@0 <- xs@0 DERIVED_FROM 3:12 g0",
            "n@0 <- n@0 DERIVED_FROM 3:23 g0",
            "n@0 <- y@0 DERIVED_FROM 3:23 g0",
            "y@1 <- y@1 DERIVED_FROM 4:30 null",
            "n@0 <- n@0 DERIVED_FROM 4:37 g1",
            "n@0 <- y@1 DERIVED_FROM 4:37 g1",
            "n@0 <- n@0 DERIVED_FROM 6:3 null",
            "return <- n@0 COPIED_FROM 7:3 null",
            "builtin:stdio.println#param0 <- n@1 PASSED_AS 5:34 g2",
        ]
    );
}

/// Names of objects lend or move. A field of another object is listed when its
/// class is in the file, and named arguments go to the parameter of that name.
/// An argument or a larger value comes from the results and fields in it too.
#[test]
fn results_and_fields_that_are_passed_on() {
    let facts = facts(
        "passed",
        "define class Cup as
  pub let int v = 1;
  fnc twice(): int { return add(self.v, one(self.v + 1)); }
end
fnc one(int x): int { return x; }
fnc add(int a, int b): int { return a + b; }
pub fnc main(): int {
  val n = one(2) + 1;
  return add(one(one(n)) * 2, b: one(n));
}
",
    );
    let flows = |function: &str| -> Vec<String> {
        let all = named(&facts, function).into_iter();
        all.filter(|row| row.contains(" <- ")).collect()
    };
    assert_eq!(
        flows("Cup.twice/0"),
        [
            "return <- add/2#return RETURNED_FROM 3:22 null",
            "one/1#param0 <- field:Cup.v PASSED_DERIVED 3:41 null",
            "add/2#param0 <- field:Cup.v PASSED_DERIVED 3:29 null",
            "add/2#param1 <- one/1#return RETURNED_FROM 3:29 null",
        ]
    );
    assert_eq!(
        flows("main/0"),
        [
            "n@0 <- one/1#return DERIVED_FROM 8:3 null",
            "return <- add/2#return RETURNED_FROM 9:3 null",
            "one/1#param0 <- n@0 PASSED_AS 9:18 null",
            "one/1#param0 <- n@0 PASSED_DERIVED 9:14 null",
            "one/1#param0 <- one/1#return RETURNED_FROM 9:14 null",
            "one/1#param0 <- n@0 PASSED_AS 9:34 null",
            "add/2#param0 <- n@0 PASSED_DERIVED 9:10 null",
            "add/2#param0 <- one/1#return PASSED_DERIVED 9:10 null",
            "add/2#param1 <- n@0 PASSED_DERIVED 9:10 null",
            "add/2#param1 <- one/1#return RETURNED_FROM 9:10 null",
        ]
    );
}

#[test]
fn objects_fields_and_named_arguments() {
    let facts = facts(
        "objects",
        "define class Cup as
  pub let int v = 1;
  pub constructor(int v) { self.v = v; }
  pub fnc get(): int { return self.v; }
end
define class Tray as
  pub val Cup cup;
  pub constructor(rebind Cup c) { self.cup = take! c; }
end
fnc keep(rebind Cup c): Cup { return c; }
fnc look(Cup c): int { return c.v; }
fnc area(int w, int h): int { return w * h; }
pub fnc main(): int {
  val a = new Cup(2);
  let b = take! a;
  let c <- b;
  val n = look(c) + b.v;
  val t = new Tray(new Cup(4));
  val deep = t.cup.v;
  val Array<int> xs = [n, deep];
  xs.set(0, n);
  val s = n > 2 ? n : deep;
  val k = keep(new Cup(s));
  return area(h: k.v, w: xs[1]);
}
",
    );
    assert_eq!(
        named(&facts, "Tray.constructor/1"),
        [
            "self@0 Tray self false",
            "c@0 Cup param false",
            "read c@0 8:52 null",
            "write field:Tray.cup 8:35 null",
            "field:Tray.cup <- c@0 MOVED_FROM 8:35 null",
        ]
    );
    assert_eq!(
        named(&facts, "keep/1"),
        [
            "c@0 Cup param false",
            "read c@0 10:38 null",
            "return <- c@0 MOVED_FROM 10:31 null",
        ]
    );
    assert_eq!(
        named(&facts, "main/0"),
        [
            "a@0 Cup local false",
            "b@0 Cup local true",
            "c@0 Cup local true",
            "n@0 int local false",
            "t@0 Tray local false",
            "deep@0 int local false",
            "xs@0 Array<int> local false",
            "s@0 int local false",
            "k@0 Cup local false",
            "write a@0 14:3 null",
            "read a@0 15:17 null",
            "write b@0 15:3 null",
            "read b@0 16:12 null",
            "write c@0 16:3 null",
            "read c@0 17:16 null",
            "read b@0 17:21 null",
            "read field:Cup.v 17:22 null",
            "write n@0 17:3 null",
            "write t@0 18:3 null",
            "read t@0 19:14 null",
            "read field:Tray.cup 19:15 null",
            "write deep@0 19:3 null",
            "read n@0 20:24 null",
            "read deep@0 20:27 null",
            "write xs@0 20:3 null",
            "read xs@0 21:3 null",
            "read n@0 21:13 null",
            "read n@0 22:11 null",
            "read n@0 22:19 null",
            "read deep@0 22:23 null",
            "write s@0 22:3 null",
            "read s@0 23:24 null",
            "write k@0 23:3 null",
            "read k@0 24:18 null",
            "read field:Cup.v 24:19 null",
            "read xs@0 24:26 null",
            "a@0 <- Cup.constructor/1#return RETURNED_FROM 14:3 null",
            "b@0 <- a@0 MOVED_FROM 15:3 null",
            "c@0 <- b@0 BORROWED_FROM 16:3 null",
            "n@0 <- c@0 DERIVED_FROM 17:3 null",
            "n@0 <- b@0 DERIVED_FROM 17:3 null",
            "n@0 <- look/1#return DERIVED_FROM 17:3 null",
            "t@0 <- Tray.constructor/1#return RETURNED_FROM 18:3 null",
            "deep@0 <- t@0 DERIVED_FROM 19:3 null",
            "xs@0 <- n@0 DERIVED_FROM 20:3 null",
            "xs@0 <- deep@0 DERIVED_FROM 20:3 null",
            "s@0 <- n@0 DERIVED_FROM 22:3 null",
            "s@0 <- deep@0 DERIVED_FROM 22:3 null",
            "k@0 <- keep/1#return RETURNED_FROM 23:3 null",
            "return <- area/2#return RETURNED_FROM 24:3 null",
            "look/1#param0 <- c@0 PASSED_AS 17:11 null",
            "Tray.constructor/1#param0 <- Cup.constructor/1#return RETURNED_FROM 18:11 null",
            "write xs@0 21:5 null",
            "xs@0 <- n@0 DERIVED_FROM 21:5 null",
            "builtin:Array.set#param1 <- n@0 PASSED_AS 21:5 null",
            "Cup.constructor/1#param0 <- s@0 PASSED_AS 23:16 null",
            "keep/1#param0 <- s@0 PASSED_DERIVED 23:11 null",
            "keep/1#param0 <- Cup.constructor/1#return RETURNED_FROM 23:11 null",
            "area/2#param1 <- k@0 PASSED_DERIVED 24:10 null",
            "area/2#param0 <- xs@0 PASSED_DERIVED 24:10 null",
        ]
    );
    assert_eq!(gaps_of(&facts, "keep/1"), "[]");
    assert_eq!(
        gaps_of(&facts, "main/0"),
        r#"["fields-of-other-objects-not-exported","ternary arms are not guard-indexed"]"#
    );
}

/// Only what a state access returns goes into the value around it.
#[test]
fn actor_state_is_listed_by_field() {
    let facts = facts("state", "define actor Worker as
  state { let int total = 0;
  let int seen = 0; }
  on_start(): void using state.write { self.handle_state(critical-write |s| -> { s.total = 1; }); }
  receive(ActorMail<int> mail): void using state.read, state.write {
    val n = mail.value;
    val before = self.handle_state(critical-write |s| -> { val old = s.total; s.total = old + n; s.seen += n; return old; });
    stdio.println(before);
    val now = self.handle_state(critical-read |s| -> s.total);
    stdio.println(now);
  }
end
pub fnc main(): int { val w = spawn Worker(); w.send(4); return 0; }
");
    assert_eq!(
        named(&facts, "Worker.receive/1"),
        [
            "mail@0 int mail false",
            "n@0 int local false",
            "old@0 int local false",
            "before@0 int local false",
            "now@0 int local false",
            "read mail@0 6:13 null",
            "write n@0 6:5 null",
            "read field:Worker.total 7:71 null",
            "write old@0 7:60 null",
            "read old@0 7:89 null",
            "read n@0 7:95 null",
            "write field:Worker.total 7:79 null",
            "read n@0 7:108 null",
            "write field:Worker.seen 7:98 null",
            "read field:Worker.seen 7:99 null",
            "read old@0 7:118 null",
            "write before@0 7:5 null",
            "read before@0 8:19 null",
            "read field:Worker.total 9:55 null",
            "write now@0 9:5 null",
            "read now@0 10:19 null",
            "n@0 <- mail@0 DERIVED_FROM 6:5 null",
            "old@0 <- field:Worker.total DERIVED_FROM 7:60 null",
            "field:Worker.total <- old@0 DERIVED_FROM 7:79 null",
            "field:Worker.total <- n@0 DERIVED_FROM 7:79 null",
            "field:Worker.seen <- n@0 DERIVED_FROM 7:98 null",
            "field:Worker.seen <- field:Worker.seen DERIVED_FROM 7:98 null",
            "before@0 <- old@0 DERIVED_FROM 7:5 null",
            "now@0 <- field:Worker.total DERIVED_FROM 9:5 null",
            "builtin:stdio.println#param0 <- before@0 PASSED_AS 8:10 null",
            "builtin:stdio.println#param0 <- now@0 PASSED_AS 10:10 null",
        ]
    );
}

/// A constant of the file is read as a field without an owner.
#[test]
fn nested_matches_and_constants() {
    let facts = facts("const", "define const int STEP = 2;
fnc g(Option<Option<int>> o): int {
  match o over
    on Some(v) -> { match v over on Some(w) when w > STEP -> { return w; } on Some(w) -> { return 0 - w; } on None -> { return STEP; } end }
    on None -> { return 0; }
  end
}
pub fnc main(): int { return g(Some(Some(4))); }
");
    assert_eq!(
        named(&facts, "g/1"),
        [
            "o@0 Option<Option<int>> param false",
            "v@0 Option<int> local false",
            "w@0 int local false",
            "w@1 int local false",
            "read o@0 3:9 null",
            "read v@0 4:27 g0",
            "read w@0 4:50 g1",
            "read w@0 4:71 g1",
            "read w@1 4:103 g1",
            "read field:STEP 4:54 g1",
            "read field:STEP 4:128 g1",
            "v@0 <- o@0 DERIVED_FROM 4:5 g0",
            "w@0 <- v@0 DERIVED_FROM 4:34 g1",
            "return <- w@0 COPIED_FROM 4:64 g1",
            "w@1 <- v@0 DERIVED_FROM 4:76 g1",
            "return <- w@1 DERIVED_FROM 4:92 g1",
            "return <- field:STEP DERIVED_FROM 4:121 g1",
        ]
    );
    assert_eq!(
        gaps_of(&facts, "g/1"),
        r#"["match arms are guarded by the subject only"]"#
    );
}

/// A built-in has a name of its own, and one that changes an object says what
/// goes into it.
#[test]
fn built_ins_and_what_they_change() {
    let facts = facts(
        "builtins",
        "define class Bag as
  pub let mut Array<int> items;
  pub let int length = 0;
  pub constructor(mut Array<int> items) { self.items = take! items; }
  pub fnc put(mut self)(int v): void { self.items.add(v); }
  pub fnc get(int i): int { return self.items.get(i); }
  pub fnc size(): int { return self.items.size + self.length; }
end
fnc both(Bag bag, Array<int> xs, int i): int { return bag.get(i) + xs.get(i); }
fnc text(String s, Bag bag): int { return s.length + bag.length; }
fnc fill(mut Bag bag, int v): void { bag.items.add(v); bag.items.set(0, v + 1); }
fnc half(int n): Result<int, Error> {
  if (n < 0) { return Err(new Error(\"negative\")); }
  return Ok(Integer.div_trunc(n, 2));
}
pub fnc main(): int {
  let mut xs = new Array<int>();
  xs.add(7);
  let mut bag = new Bag(take! xs);
  bag.put(1);
  fill(borrow! mut bag, 2);
  return bag.size();
}
",
    );
    let calls = call_kinds(&facts);
    let of = |function: &str| -> Vec<&str> {
        let calls = calls.iter();
        let calls = calls.filter_map(|call| call.strip_prefix(function)?.strip_prefix(' '));
        calls.collect()
    };
    assert_eq!(of("Bag.put/1"), ["builtin builtin:Array.add EXACT"]);
    assert_eq!(of("Bag.get/1"), ["builtin builtin:Array.get EXACT"]);
    assert_eq!(
        of("half/1"),
        [
            "builtin builtin:Error.constructor EXACT",
            "builtin builtin:Err EXACT",
            "builtin builtin:Integer.div_trunc EXACT",
            "builtin builtin:Ok EXACT",
        ]
    );
    // One statement calls `get` of a class and of an array: which is which is
    // not known, so neither is listed.
    assert!(of("both/3").is_empty());
    assert_eq!(
        gaps_of(&facts, "both/3"),
        r#"["unresolved-calls-not-exported"]"#
    );
    let named = |function| named(&facts, function);
    assert_eq!(
        named("Bag.put/1")[3..],
        [
            "read v@0 5:55 null",
            "write field:Bag.items 5:50 null",
            "field:Bag.items <- v@0 DERIVED_FROM 5:50 null",
            "builtin:Array.add#param0 <- v@0 PASSED_AS 5:50 null",
        ]
    );
    let fill = named("fill/2");
    for flow in [
        "write field:Bag.items 11:47 null",
        "field:Bag.items <- v@0 DERIVED_FROM 11:47 null",
        "write field:Bag.items 11:65 null",
        "field:Bag.items <- v@0 DERIVED_FROM 11:65 null",
        "builtin:Array.set#param1 <- v@0 PASSED_DERIVED 11:65 null",
    ] {
        assert!(fill.iter().any(|row| row == flow), "{flow}: {fill:#?}");
    }
    // The length of a String is no field. That of the class is one.
    let text = named("text/2");
    let fields: Vec<_> = text.iter().filter(|row| row.contains("field:")).collect();
    assert_eq!(fields, ["read field:Bag.length 10:57 null"]);
    for function in ["Bag.put/1", "Bag.get/1", "Bag.size/0", "fill/2", "half/1"] {
        assert_eq!(gaps_of(&facts, function), "[]", "{function}");
    }
}

/// A constant is a field without an owner, and a function that is not called
/// where it is named is a `value`.
#[test]
fn constants_and_functions_as_values() {
    let facts = facts(
        "values",
        "define const int STEP = 2;
define enum Color { Red, Blue }
fnc twice(int n): int { return n * STEP; }
fnc apply(fnc(int)=>int f, int n): int { return f(n); }
fnc shade(Color c): int { if (c == Color.Red) { return 1; } return STEP; }
fnc local(int n): int { const int STEPS = STEP; return STEPS + n; }
pub fnc main(): int { return apply(twice, 3) + shade(Color.Blue) + local(1); }
",
    );
    for (function, row) in [
        ("twice/1", "read field:STEP 3:36 null"),
        ("twice/1", "return <- field:STEP DERIVED_FROM 3:25 null"),
        ("shade/1", "return <- field:STEP DERIVED_FROM 5:61 null"),
        ("local/1", "STEPS@0 <- field:STEP DERIVED_FROM 6:25 null"),
    ] {
        let named = named(&facts, function);
        assert!(named.iter().any(|one| one == row), "{row}: {named:#?}");
    }
    let calls = call_kinds(&facts);
    assert!(calls.contains(&"main/0 value twice/1 MAY".to_owned()));
    for function in ["twice/1", "shade/1", "local/1", "main/0"] {
        assert_eq!(gaps_of(&facts, function), "[]", "{function}");
    }
    // What `f` is can only be known where it comes from.
    assert_eq!(
        gaps_of(&facts, "apply/2"),
        r#"["unresolved-calls-not-exported"]"#
    );
}

/// The statements of a task are in the function that starts it. What they return
/// is the result of the task, and the function gets that with `await`.
#[test]
fn tasks_and_awaited_calls() {
    let facts = facts(
        "tasks",
        "susp fnc twice(int n): int { return n * 2; }
susp fnc both(int a, bool quick): int {
  val task_result = task<int> {
    val b = a + 1;
    if quick { return b; }
    return await twice(b);
  };
  val later = twice(a);
  val got = await twice(later);
  return got + await task_result;
}
pub susp fnc main(): int { return await both(3, false); }
",
    );
    assert_eq!(
        named(&facts, "both/2"),
        [
            "a@0 int param false",
            "quick@0 bool param false",
            "b@0 int local false",
            "task_result@0 Future<int> local false",
            "later@0 int local false",
            "got@0 int local false",
            "read a@0 4:13 null",
            "write b@0 4:5 null",
            "read quick@0 5:8 null",
            "read b@0 5:23 g0",
            "read b@0 6:24 null",
            "write task_result@0 3:3 null",
            "read a@0 8:21 null",
            "write later@0 8:3 null",
            "read later@0 9:25 null",
            "write got@0 9:3 null",
            "read got@0 10:10 null",
            "read task_result@0 10:22 null",
            "b@0 <- a@0 DERIVED_FROM 4:5 null",
            "task_result@0 <- b@0 DERIVED_FROM 3:3 null",
            "task_result@0 <- twice/1#return DERIVED_FROM 3:3 null",
            "later@0 <- twice/1#return RETURNED_FROM 8:3 null",
            "got@0 <- twice/1#return RETURNED_FROM 9:3 null",
            "return <- got@0 DERIVED_FROM 10:3 null",
            "return <- task_result@0 DERIVED_FROM 10:3 null",
            "twice/1#param0 <- b@0 PASSED_AS 6:18 null",
            "twice/1#param0 <- a@0 PASSED_AS 8:15 null",
            "twice/1#param0 <- later@0 PASSED_AS 9:19 null",
        ]
    );
    assert_eq!(
        named(&facts, "main/0"),
        ["return <- both/2#return RETURNED_FROM 12:28 null"]
    );
    for function in ["both/2", "main/0"] {
        assert_eq!(gaps_of(&facts, function), "[]", "{function}");
    }
}

/// An `await` opens the `Future` that a call gives, suspending or not.
#[test]
fn an_awaited_call_that_gives_a_future() {
    let facts = facts(
        "opened",
        "susp fnc next(int n): Future<int> { return task { return n; }; }
pub susp fnc main(): int {
  val a = next(1);
  val b = await next(2);
  return b + await a;
}
",
    );
    let main = named(&facts, "main/0");
    for flow in [
        "a@0 <- next/1#return RETURNED_FROM 3:3 null",
        "b@0 <- next/1#return DERIVED_FROM 4:3 null",
    ] {
        assert!(main.iter().any(|one| one == flow), "{flow}: {main:?}");
    }
}

/// Without a constructor, `new` only puts its arguments into the fields.
#[test]
fn new_objects_get_their_fields() {
    let facts = facts(
        "fields",
        "define class Low extends Error as pub val int id; end
define class Bag<T> as
  pub val T item;
  pub let int count = 0;
  pub val Array<int> many;
end
fnc twice(int n): int { return n * 2; }
fnc pack(int n, String why): Bag<int> {
  if n == 1 { throw new Low(why, n); }
  val list = new Array<int>();
  return new Bag<int>(twice(n), take! list);
}
pub fnc main(): int {
  try { return pack(1, \"one\").item; }
  catch (Low e) { return e.id; }
}
",
    );
    assert_eq!(
        named(&facts, "pack/2"),
        [
            "n@0 int param false",
            "why@0 string param false",
            "list@0 Array<int> local false",
            "read n@0 9:6 null",
            "read why@0 9:29 g0",
            "read n@0 9:34 g0",
            "write list@0 10:3 null",
            "read n@0 11:29 null",
            "read list@0 11:39 null",
            "return <- n@0 DERIVED_FROM 11:3 null",
            "return <- list@0 DERIVED_FROM 11:3 null",
            "return <- twice/1#return DERIVED_FROM 11:3 null",
            "write field:Low.id 9:21 g0",
            "field:Low.id <- n@0 COPIED_FROM 9:21 g0",
            "twice/1#param0 <- n@0 PASSED_AS 11:23 null",
            "write field:Bag.item 11:10 null",
            "field:Bag.item <- twice/1#return RETURNED_FROM 11:10 null",
            "write field:Bag.many 11:10 null",
            "field:Bag.many <- list@0 MOVED_FROM 11:10 null",
        ]
    );
    assert_eq!(gaps_of(&facts, "pack/2"), "[]");
    let main = named(&facts, "main/0");
    assert!(main.contains(&"e@0 Low local false".into()), "{main:?}");
    assert!(
        main.contains(&"read field:Low.id 15:27 null".into()),
        "{main:?}"
    );
}

/// A generic function is one function, whatever it is used with.
#[test]
fn generic_functions_have_facts_as_they_are_written() {
    let facts = facts(
        "generic",
        "fnc pick<T>(bool first, T a, T b): T {
  if first { return a; }
  return b;
}
pub fnc main(): int {
  val s = pick<String>(true, \"a\", \"b\");
  return pick<int>(false, 1, s.length);
}
",
    );
    assert_eq!(
        named(&facts, "pick/3"),
        [
            "first@0 bool param false",
            "a@0 T param false",
            "b@0 T param false",
            "read first@0 2:6 null",
            "read a@0 2:21 g0",
            "read b@0 3:10 null",
            "return <- a@0 DERIVED_FROM 2:14 g0",
            "return <- b@0 DERIVED_FROM 3:3 null",
        ]
    );
    assert_eq!(
        calls(&facts),
        [
            "main/0 pick/3 EXACT 6:11 null",
            "main/0 pick/3 EXACT 7:10 null"
        ]
    );
    for function in ["pick/3", "main/0"] {
        assert_eq!(gaps_of(&facts, function), "[]", "{function}");
    }
}

/// To wait for an actor is a built-in, and no call of the actor.
#[test]
fn waiting_for_an_actor_is_a_built_in() {
    let facts = facts(
        "waiting",
        "define actor Greeter as
  receive(ActorMail<int> mail): void { stdio.println(mail.value); }
end
pub susp fnc main(): int {
  val g = spawn Greeter();
  g.send(4);
  await g.get_done();
  return 0;
}
",
    );
    let calls = calls(&facts);
    let waiting = "main/0 builtin:ActorRef.get_done EXACT 7:10 null";
    assert!(calls.iter().any(|call| call == waiting), "{calls:?}");
    assert_eq!(gaps_of(&facts, "main/0"), "[]");
}

/// A lambda keeps what it reads from outside. What it is called with and what it
/// returns is a gap, and never goes into the local that holds it.
#[test]
fn lambdas_keep_the_locals_that_they_read() {
    let facts = facts(
        "lambdas",
        "fnc one(int n): int { return n; }
fnc make(int base, int other): int {
  val add = |int x|: int -> {
    val y = one(x) + base;
    return y;
  };
  val sum = other;
  return sum;
}
pub fnc main(): int { return make(1, 2); }
",
    );
    assert_eq!(
        named(&facts, "make/2"),
        [
            "base@0 int param false",
            "other@0 int param false",
            "x@0 int local false",
            "y@0 int local false",
            "add@0 fnc(int)=>int local false",
            "sum@0 int local false",
            "read x@0 4:17 null",
            "read base@0 4:22 null",
            "write y@0 4:5 null",
            "read y@0 5:12 null",
            "write add@0 3:3 null",
            "read other@0 7:13 null",
            "write sum@0 7:3 null",
            "read sum@0 8:10 null",
            "y@0 <- x@0 DERIVED_FROM 4:5 null",
            "y@0 <- base@0 DERIVED_FROM 4:5 null",
            "y@0 <- one/1#return DERIVED_FROM 4:5 null",
            "add@0 <- base@0 DERIVED_FROM 3:3 null",
            "sum@0 <- other@0 COPIED_FROM 7:3 null",
            "return <- sum@0 COPIED_FROM 8:3 null",
            "one/1#param0 <- x@0 PASSED_AS 4:13 null",
        ]
    );
    assert_eq!(
        calls(&facts),
        [
            "make/2 one/1 EXACT 4:13 null",
            "main/0 make/2 EXACT 10:30 null"
        ]
    );
    assert_eq!(
        gaps_of(&facts, "make/2"),
        "[\"parameters-and-results-of-lambdas-not-exported\"]"
    );
}

/// A channel holds what was written to it.
#[test]
fn values_go_into_a_channel_and_out_of_it() {
    let facts = facts(
        "channels",
        "susp fnc pass(int a, int b): int {
  val line = Channel<int>.bounded(2);
  writech line, a + b;
  val n = readch line;
  writech line, n;
  return await select<int> over
    when readch line: int m -> m
  end;
}
pub susp fnc main(): int { return await pass(1, 2); }
",
    );
    let flows: Vec<_> = named(&facts, "pass/2")
        .into_iter()
        .filter(|row| row.contains(" <- ") || row.starts_with("write line"))
        .collect();
    assert_eq!(
        flows,
        [
            "write line@0 2:3 null",
            "write line@0 3:11 null",
            "write line@0 5:11 null",
            "line@0 <- a@0 DERIVED_FROM 3:11 null",
            "line@0 <- b@0 DERIVED_FROM 3:11 null",
            "n@0 <- line@0 DERIVED_FROM 4:3 null",
            "line@0 <- n@0 DERIVED_FROM 5:11 null",
            "m@0 <- line@0 DERIVED_FROM 7:27 null",
            "return <- line@0 DERIVED_FROM 6:3 null",
            "return <- m@0 DERIVED_FROM 6:3 null",
        ]
    );
    assert_eq!(
        gaps_of(&facts, "pass/2"),
        "[\"select arms are not guard-indexed\"]"
    );
}

/// The last statement of a closure was listed where the statement around the
/// closure begins, and a failure or a missing hit then named the wrong line.
#[test]
fn a_statement_of_a_closure_keeps_its_own_place() {
    let source = "fnc run(fnc(int) => int f): int { return f(1); }
pub fnc main(): int {
  let mut Array<int> all = [0];
  run(|n| -> {
    val twice = n * 2;
    return twice;
  });
  all.add(run(|n| -> {
    return n;
  }));
  return 42;
}
";
    let facts = facts("closures", source);
    let number = |row: &str, name: &str| {
        let rest = row.split(name).nth(1).unwrap();
        rest.split([',', '}']).next().unwrap().to_owned()
    };
    let places: Vec<_> = of_kind(&facts, "site")
        .into_iter()
        .filter(|row| row.contains(r#""fn":"main/0""#))
        .map(|row| {
            let (line, column) = (number(row, r#""line":"#), number(row, r#""col":"#));
            format!("{line}:{column}")
        })
        .collect();
    assert_eq!(places, ["3:3", "4:3", "5:5", "6:5", "8:6", "9:5", "11:3"]);
}
