//! `emit-debug-nominal-object-v1`: spawns, sends and failures tell the runtime
//! which statement they are, and the map says where it is.
//! In each fixture every spawn and send has a line of its own, and so has every
//! statement of `failures` that fails.
#![cfg(all(unix, target_pointer_width = "64"))]
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const FIXTURES: [&str; 2] = ["places", "slots"];
/// A program whose actors fail and one whose `main` does, and how often.
const FAILING: [(&str, usize); 2] = [("failures", 11), ("main_fails", 1)];
const CALLS: [&[u8]; 2] = [b"atto_source_mail_site_v1", b"atto_source_mail_fault_v1"];

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn dir(name: &str, source: &str) -> Dir {
    let path = std::env::temp_dir().join(format!("atto-actsite-{name}-{}", std::process::id()));
    fs::create_dir(&path).expect("exclusive test directory");
    let path = path.canonicalize().unwrap();
    fs::write(path.join("p.atto"), source).unwrap();
    Dir(path)
}
fn fixture(name: &str) -> String {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/actor-sites");
    fs::read_to_string(base.join(format!("{name}.atto"))).unwrap()
}
fn compiler(dir: &Dir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .current_dir(&dir.0)
        .args(args)
        .output()
        .unwrap()
}
fn ok(out: Output) -> Vec<u8> {
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
    out.stdout
}
fn debug(dir: &Dir) -> Output {
    let args = ["emit-debug-nominal-object-v1", "p.atto", "p.atto", "m"];
    compiler(dir, &args)
}
/// The line of each row of the map.
fn rows(dir: &Dir) -> Vec<usize> {
    sites(dir, "m").into_iter().map(|(_, line)| line).collect()
}
/// The kind and the line of each site of a map.
fn sites(dir: &Dir, map: &str) -> Vec<(String, usize)> {
    let map = fs::read_to_string(dir.0.join(map)).unwrap();
    let field = |site: &str, name: &str| {
        let value = site.split(name).nth(1).unwrap();
        value[..value.find([',', '"', '}']).unwrap()].to_owned()
    };
    let sites = map.split("{\"semantic_id\":").skip(1);
    sites
        .map(|site| {
            let line = field(site, "\"line\":").parse().unwrap();
            (field(site, "\"kind\":\""), line)
        })
        .collect()
}
/// What the source does on a line, as the runtime names it.
fn kind(line: &str) -> Option<&'static str> {
    // An argument is evaluated before the call that takes it.
    if line.contains("spawn ") || line.contains(".spawn(") {
        Some("spawn")
    } else if line.contains(".send(") || line.contains(".broadcast(") {
        Some("send")
    } else {
        None
    }
}
fn has(object: &[u8], symbol: &[u8]) -> bool {
    object.windows(symbol.len()).any(|part| part == symbol)
}

/// The lines that spawn or send.
fn mail_lines(source: &str) -> BTreeSet<usize> {
    let code = source.lines().enumerate();
    code.filter(|(_, line)| !line.starts_with("//") && kind(line).is_some())
        .map(|(at, _)| at + 1)
        .collect()
}

/// The same statements that coverage counts.
#[test]
fn the_map_has_exactly_the_statements() {
    for name in FIXTURES.into_iter().chain(FAILING.map(|(name, _)| name)) {
        let source = fixture(name);
        let dir = dir(name, &source);
        let object = ok(debug(&dir));
        assert!(CALLS.iter().all(|call| has(&object, call)), "{name}");
        let args = ["emit-coverage-nominal-object-v1", "p.atto", "p.atto", "c"];
        ok(compiler(&dir, &args));
        let mut counted = sites(&dir, "c");
        counted.retain(|(kind, _)| kind == "region" || kind == "error");
        assert_eq!(sites(&dir, "m"), counted, "{name}");
        let rows: BTreeSet<_> = rows(&dir).into_iter().collect();
        assert!(rows.is_superset(&mail_lines(&source)), "{name}");
        let plain = ok(compiler(&dir, &["emit-hosted-nominal-object-v1", "p.atto"]));
        assert!(!CALLS.iter().any(|call| has(&plain, call)), "{name}");
    }
}

#[test]
fn programs_without_actors_are_refused_and_nothing_is_written() {
    let dir = dir("none", "pub fnc main(): int { return 0; }\n");
    let out = debug(&dir);
    assert!(!out.status.success() && out.stdout.is_empty());
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(error.contains("E_DEBUG_UNSUPPORTED"), "{error}");
    assert!(!dir.0.join("m").exists());
}

/// The ordinary program and the one for debugging, linked with `runtime`.
fn link(dir: &Dir, runtime: &Path, builder: &str) {
    let plain = ok(compiler(dir, &["emit-hosted-nominal-object-v1", "p.atto"]));
    let debug = ok(debug(dir));
    std::thread::scope(|scope| {
        for (name, object, events) in [("plain", plain, "0"), ("debug", debug, "1")] {
            scope.spawn(move || {
                let input = dir.0.join(format!("{name}.o"));
                fs::write(&input, object).unwrap();
                ok(Command::new("bash")
                    .arg(builder)
                    .args([&input, &dir.0.join(name)])
                    .env("ATTO_RUNTIME_OBJECTS", runtime)
                    .env("ATTO_ACTOR_EVENTS", events)
                    .output()
                    .unwrap());
            });
        }
    });
}

/// Every recorded spawn and send names a line that does just that.
#[test]
#[ignore = "needs ATTO_NATIVE_BUILDER, the runtime linker of atto-source.llvm"]
fn recorded_events_name_their_line() {
    let builder = std::env::var("ATTO_NATIVE_BUILDER")
        .expect("ATTO_NATIVE_BUILDER: path of atto-source.llvm/scripts/build-native-source-cli.sh");
    let shared = dir("runtime", "");
    for name in FIXTURES {
        let source = fixture(name);
        let lines: Vec<_> = source.lines().collect();
        let dir = dir(&format!("run-{name}"), &source);
        link(&dir, &shared.0, &builder);
        let rows = rows(&dir);
        let run = |object: &str, args: &[&str]| {
            let program = dir.0.join(object).join("native-cli");
            let out = Command::new(program).args(args).output().unwrap();
            let text = String::from_utf8(out.stdout).unwrap();
            let mut lines: Vec<_> = text.lines().map(String::from).collect();
            lines.sort_unstable(); // actors may interleave
            (out.status.code(), lines)
        };
        for carriers in ["1", "4"] {
            let file = dir.0.join(format!("events-{carriers}"));
            let file = file.to_str().unwrap();
            let args = ["--carriers", carriers, "--actor-events", file, "--"];
            let expected = run("plain", &["--carriers", carriers, "--"]);
            assert_eq!(run("debug", &args), expected, "{name}");
            let events = fs::read_to_string(file).unwrap();
            let mut seen = BTreeSet::new();
            for event in events.lines().filter(|line| line.starts_with("event\t")) {
                let fields: Vec<_> = event.split('\t').collect();
                if let Ok(row) = fields[8].parse::<usize>() {
                    let line = lines[rows[row] - 1];
                    assert_eq!(kind(line), Some(fields[5]), "{name}: {event}");
                    seen.insert(rows[row]);
                } else {
                    assert!(!["spawn", "send"].contains(&fields[5]), "{name}: {event}");
                }
            }
            assert_eq!(seen, mail_lines(&source), "{name}: every statement ran");
        }
    }
}

/// Every failure names the line that began it and its reason, also when it
/// happened in a function or a member that the actor called.
#[test]
#[ignore = "needs ATTO_NATIVE_BUILDER, the runtime linker of atto-source.llvm"]
fn recorded_failures_name_their_line_and_reason() {
    let builder = std::env::var("ATTO_NATIVE_BUILDER")
        .expect("ATTO_NATIVE_BUILDER: path of atto-source.llvm/scripts/build-native-source-cli.sh");
    let shared = dir("fail-runtime", "");
    for (name, count) in FAILING {
        let source = fixture(name);
        let expected: BTreeSet<(usize, String)> = source
            .lines()
            .enumerate()
            .filter(|(_, line)| !line.starts_with("//"))
            .filter_map(|(at, line)| Some((at + 1, line.split_once("//! ")?.1.into())))
            .collect();
        assert_eq!(expected.len(), count);
        let dir = dir(&format!("fail-{name}"), &source);
        link(&dir, &shared.0, &builder);
        let rows = rows(&dir);
        for carriers in ["1", "4"] {
            let run = |object: &str, args: &[&str]| {
                let program = dir.0.join(object).join("native-cli");
                let out = Command::new(program).args(args).output().unwrap();
                let mut lines: Vec<_> = out.stdout.split(|&b| b == b'\n').collect();
                lines.sort_unstable();
                (out.status.code(), lines.concat())
            };
            let file = dir.0.join(format!("events-{carriers}"));
            let file = file.to_str().unwrap();
            let args = ["--carriers", carriers, "--actor-events", file, "--"];
            let ordinary = run("plain", &["--carriers", carriers, "--"]);
            assert_eq!(run("debug", &args), ordinary);
            let events = fs::read_to_string(file).unwrap();
            let events = events.lines().filter(|line| line.starts_with("event\t"));
            let mut seen = Vec::new();
            for event in events {
                let fields: Vec<_> = event.split('\t').collect();
                if fields[5] == "panic_notice" {
                    let row: usize = fields[8].parse().unwrap();
                    seen.push((rows[row], fields[9].to_owned()));
                } else {
                    assert_eq!(fields[9], "-", "{event}");
                }
            }
            assert_eq!(seen.len(), expected.len());
            assert_eq!(seen.into_iter().collect::<BTreeSet<_>>(), expected);
        }
    }
}
