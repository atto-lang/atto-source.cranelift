//! `emit-breakpoint-nominal-object-v1`: a debugger stops a running program at a line
//! (docs/LIVE_BREAKPOINTS.md). The debugger here is a small agent in C. The full one is
//! atto-debug-native in atto-debugger.rs.
//! `fixtures/breakpoints/*.expected` has a line for each statement that ran: where it
//! is, its variables, and the callers. Where several threads run, the lines are sorted by
//! the outermost caller.
#![cfg(all(unix, target_pointer_width = "64"))]
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// Arms the line `ARM_LINE`, or all. `ARM_LATE` does so from another thread while the
/// program runs, and then the first stop ends it. Each stop is written to `TRACE` with
/// its frames and values, behind the table.
const AGENT: &str = r#"
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
typedef struct Frame { const struct Frame *previous; uint32_t function_site, current_site; } Frame;
typedef struct { uint32_t abi_version, site_count; uint8_t *armed; const char *manifest; uint64_t manifest_len; } Image;
typedef struct { const char *data; uint64_t size; } Text;
static const Image *image;
/* For each value of each site, whether it is text. */
static uint8_t (*texts)[64];
static FILE *out;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static void arm(const char *line) {
    char key[32]; snprintf(key, sizeof key, "\"line\":%s,", line);
    const char *at = image->manifest;
    for (uint32_t site = 0; site < image->site_count; site++) {
        at = strstr(at, "{\"ordinal\":");
        const char *next = strstr(at + 1, "{\"ordinal\":"), *hit = strstr(at, key);
        if (!strcmp(line, "all") || (hit && (!next || hit < next))) __atomic_store_n(&image->armed[site], 1, __ATOMIC_RELAXED);
        at++;
    }
}
static void *late(void *line) { usleep(50000); arm(line); return NULL; }
void __atto_dbg_start_v1(const Image *given) {
    if (image || given->abi_version < 1 || given->abi_version > 2 || strlen(given->manifest) != given->manifest_len) abort();
    image = given;
    for (uint32_t site = 0; site < given->site_count; site++) if (given->armed[site]) abort();
    if (given->abi_version == 1 && strstr(given->manifest, "\"ty\":\"str\"")) abort();
    texts = calloc(given->site_count + 1, sizeof *texts);
    const char *at = given->manifest;
    for (uint32_t site = 0; site < given->site_count; site++) {
        at = strstr(at, "{\"ordinal\":") + 1;
        const char *next = strstr(at, "{\"ordinal\":"), *field = at;
        for (int i = 0; (field = strstr(field, "\"ty\":\"")) && (!next || field < next); i++) texts[site][i] = (field += 6)[0] == 's';
    }
    if (!getenv("TRACE")) return;
    out = fopen(getenv("TRACE"), "w");
    fprintf(out, "%s\n", given->manifest); fflush(out);
    if (getenv("ARM_LINE")) arm(getenv("ARM_LINE"));
    pthread_t thread;
    if (getenv("ARM_LATE") && pthread_create(&thread, NULL, late, getenv("ARM_LATE"))) abort();
}
void __atto_dbg_fire_v1(uint32_t site, const int64_t *values, uint32_t count, const Frame *frame) {
    pthread_mutex_lock(&lock);
    fprintf(out, "%u", site);
    for (const Frame *f = frame; f; f = f->previous) fprintf(out, " %u:%u", f->function_site, f->current_site);
    for (uint32_t i = 0; i < count; i++) {
        const Text *text = (const Text *)(intptr_t)values[i];
        if (!texts[site][i]) fprintf(out, " =%lld", (long long)values[i]);
        else if (!text) fprintf(out, " =none");
        else fprintf(out, " ='%.*s'", (int)text->size, text->size ? text->data : "");
    }
    fputc('\n', out); fflush(out);
    if (getenv("ARM_LATE")) _exit(77);
    pthread_mutex_unlock(&lock);
}
"#;

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Dir {
    fn new(name: &str, source: &str) -> Self {
        let path = std::env::temp_dir().join(format!("atto-breaks-{name}-{}", std::process::id()));
        fs::create_dir(&path).expect("exclusive test directory");
        let path = path.canonicalize().unwrap();
        fs::create_dir(path.join("shop")).unwrap();
        fs::write(path.join("shop/p.atto"), source).unwrap();
        Dir(path)
    }
    fn run(&self, program: &str, args: &[&str]) -> Output {
        let mut command = Command::new(program);
        command.current_dir(&self.0).args(args).output().unwrap()
    }
    fn compiler(&self, args: &[&str]) -> Output {
        self.run(env!("CARGO_BIN_EXE_orescranelift"), args)
    }
    fn object(&self) -> Vec<u8> {
        ok(self.compiler(&[
            "emit-breakpoint-nominal-object-v1",
            "shop/p.atto",
            "shop/p.atto",
        ]))
    }
    /// The program with the agent, as `guest`.
    fn build(&self) {
        fs::write(self.0.join("guest.o"), self.object()).unwrap();
        fs::write(self.0.join("host.c"), nominal_guest::HOST).unwrap();
        fs::write(self.0.join("agent.c"), AGENT).unwrap();
        let args = ["host.c", "agent.c", "guest.o", "-pthread", "-o", "guest"];
        ok(self.run("cc", &args));
    }
}
fn ok(out: Output) -> Vec<u8> {
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
    out.stdout
}
fn fixture(name: &str) -> String {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/breakpoints");
    fs::read_to_string(base.join(name)).unwrap()
}

/// One site of the table.
struct Site {
    kind: String,
    symbol: String,
    /// `SYMBOL:LINE`, and `SYMBOL@FILE:LINE` in an imported file.
    place: String,
    fields: Vec<String>,
}
fn sites(manifest: &str) -> Vec<Site> {
    let text = |part: &str, name: &str| {
        let value = part.split_once(&format!("\"{name}\":")).expect(name).1;
        let value = value.trim_start_matches('"');
        value[..value.find(['"', ',', '}']).unwrap()].to_owned()
    };
    let parts = manifest.split("{\"ordinal\":").skip(1).enumerate();
    parts
        .map(|(at, part)| {
            assert!(part.starts_with(&format!("{at},")), "{part}");
            let (symbol, line) = (text(part, "symbol"), text(part, "line"));
            let place = match text(part, "file").as_str() {
                "shop/p.atto" => format!("{symbol}:{line}"),
                file => format!("{symbol}@{file}:{line}"),
            };
            let fields = part.split("{\"name\":").skip(1);
            Site {
                kind: text(part, "kind"),
                symbol,
                place,
                fields: fields
                    .map(|one| one.split('"').nth(1).unwrap().into())
                    .collect(),
            }
        })
        .collect()
}
/// `SYMBOL:LINE NAME=VALUE… < CALLER:LINE…` for each stop of a trace.
fn stops(trace: &str) -> Vec<String> {
    let (manifest, rows) = trace.split_once('\n').unwrap();
    let sites = sites(manifest);
    let site = |number: &str| &sites[number.parse::<usize>().unwrap()];
    let rows = rows.lines().map(|row| {
        let mut words = row.split(' ');
        let here = words.next().unwrap();
        let (mut values, mut frames) = (Vec::new(), Vec::new());
        for word in words {
            match word.split_once(':') {
                None => values.push(word.trim_start_matches('=')),
                Some((function, current)) => {
                    assert_eq!(site(function).symbol, site(current).symbol, "{row}");
                    assert_ne!(site(function).kind, "statement", "{row}");
                    if frames.is_empty() {
                        assert_eq!(current, here, "{row}");
                    }
                    frames.push(site(current).place.clone());
                }
            }
        }
        let fields = &site(here).fields;
        assert_eq!(fields.len(), values.len(), "{row}");
        let mut text = frames.remove(0);
        for (name, value) in fields.iter().zip(values) {
            text += &format!(" {name}={value}");
        }
        frames
            .iter()
            .for_each(|caller| text += &format!(" < {caller}"));
        text
    });
    rows.collect()
}
/// What the program prints with this line armed, and its stops.
fn stopped(dir: &Dir, line: &str) -> (String, Vec<String>) {
    let mut guest = Command::new(dir.0.join("guest"));
    let out = guest.env("TRACE", dir.0.join("t")).env("ARM_LINE", line);
    let out = String::from_utf8(ok(out.output().unwrap())).unwrap();
    (out, stops(&fs::read_to_string(dir.0.join("t")).unwrap()))
}

const SHOP: &str = "fnc shipping(int subtotal, bool member): int {
  if (subtotal > 5000) {
    return 0;
  }
  let fee = 500;
  if (member) {
    set fee <- 250;
  }
  return fee;
}
pub fnc main(): int {
  let total = 0;
  for (let i = 0; i < 4; i++) {
    set total <- total + shipping(4990 + i * 5, i == 1);
  }
  return total;
}
";

#[test]
fn a_line_stops_with_its_variables_and_callers() {
    let dir = Dir::new("shop", SHOP);
    dir.build();
    let (out, hits) = stopped(&dir, "7");
    let expected = ["shipping:7 subtotal=4995 member=1 fee=500 < main:14"];
    assert_eq!(
        (out.as_str(), &hits[..]),
        ("1250\n", &expected.map(String::from)[..])
    );
    let (_, hits) = stopped(&dir, "3");
    assert_eq!(hits, ["shipping:3 subtotal=5005 member=0 < main:14"]);
    // A line without a statement.
    assert_eq!(stopped(&dir, "4"), ("1250\n".into(), vec![]));
    // Nothing is armed without a debugger.
    assert_eq!(ok(dir.run("./guest", &[])), b"1250\n");
}

/// The byte is read again in each round of a loop, so arming it reaches a loop that
/// has been running for a while.
#[test]
fn a_line_can_be_armed_while_the_program_runs() {
    let source = "pub fnc main(): int {
  let n = 0;
  while (n < 4000000000000) {
    set n <- n + 1;
  }
  return n;
}
";
    let dir = Dir::new("late", source);
    dir.build();
    let mut guest = Command::new(dir.0.join("guest"));
    let guest = guest.env("TRACE", dir.0.join("t")).env("ARM_LATE", "4");
    assert_eq!(guest.status().unwrap().code(), Some(77));
    let hits = stops(&fs::read_to_string(dir.0.join("t")).unwrap());
    let n: i64 = hits[0].strip_prefix("main:4 n=").unwrap().parse().unwrap();
    assert!(hits.len() == 1 && n > 0, "{hits:?}");
}

/// Methods, both copies of a generic function, function values, and the frames after an
/// error left a function.
#[test]
fn every_statement_names_its_place() {
    let dir = Dir::new("calls", &fixture("calls.atto"));
    dir.build();
    let (out, hits) = stopped(&dir, "all");
    assert_eq!(out, "27\n");
    assert_eq!(hits.join("\n") + "\n", fixture("calls.expected"));
}

/// Text, and the fields of objects, as they are when the line stops. `values.atto` has
/// more, with the runtime of atto-source.llvm.
#[test]
fn text_and_objects_are_shown() {
    let source = "define class Order as
  pub let int total;
  val String note;
  pub constructor(int total, String note) { self.total = total; self.note = note; }
end
pub fnc main(): int {
  let note = \"new\";
  let mut order = new Order(5, note);
  set note <- \"\";
  set order.total <- 6;
  return order.total;
}
";
    let dir = Dir::new("values", source);
    dir.build();
    let (_, hits) = stopped(&dir, "9");
    assert_eq!(hits, ["main:9 note='new' order.total=5 order.note='new'"]);
    let (_, hits) = stopped(&dir, "11");
    assert_eq!(hits, ["main:11 note='' order.total=6 order.note='new'"]);
}

#[test]
fn ordinary_objects_have_no_breakpoints() {
    let dir = Dir::new("plain", SHOP);
    let plain = ok(dir.compiler(&["emit-hosted-nominal-object-v1", "shop/p.atto"]));
    let has = |object: &[u8]| object.windows(11).any(|part| part == b"__atto_dbg_");
    assert!(has(&dir.object()) && !has(&plain));
}

/// Two functions may have one name in two files.
#[test]
fn imported_files_have_their_own_lines() {
    let source = "import fnc total from \"./lib/price.atto\";
fnc rate(int n): int { return n * 2; }
pub fnc main(): int {
  return total(rate(2));
}
";
    let price = "fnc rate(int n): int {
  return n * 20;
}
pub fnc total(int count): int {
  return rate(count) - 5;
}
";
    let dir = Dir::new("files", source);
    fs::write(
        dir.0.join(".atto.pkg.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::create_dir(dir.0.join("shop/lib")).unwrap();
    fs::write(dir.0.join("shop/lib/price.atto"), price).unwrap();
    dir.build();
    let (out, hits) = stopped(&dir, "2");
    assert_eq!(out, "75\n");
    let expected = [
        "rate:2 n=2 < main:4",
        "rate:2 n=2 < main:4",
        "rate@shop/lib/price.atto:2 n=4 < total@shop/lib/price.atto:5 < main:4",
    ];
    assert_eq!(hits, expected);
}

#[test]
fn what_has_no_sites_is_refused() {
    let mode = "emit-breakpoint-nominal-object-v1";
    for (source, args, code) in [
        (
            "fnc f(): int { recover { return 1; } }",
            &[mode, "shop/p.atto", "shop/p.atto"][..],
            "E_",
        ),
        (
            include_str!("fixtures/exception-control-v1/http/failures.atto"),
            &[mode, "shop/p.atto", "shop/p.atto"],
            "E_DEBUG_UNSUPPORTED: HTTP programs",
        ),
        (
            SHOP,
            &[mode, "shop/p.atto", "../shop/p.atto"],
            "logical unit",
        ),
        (SHOP, &[mode, "shop/p.atto"], "<source.atto> <logical-unit>"),
    ] {
        let dir = Dir::new("refused", source);
        let out = dir.compiler(args);
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && out.stdout.is_empty());
        assert!(error.contains(code), "{error}");
    }
}

/// Builds the program with the scheduler of atto-source.llvm, and the agent if it has one.
fn native(dir: &Dir, name: &str, object: Vec<u8>, agent: bool) -> PathBuf {
    let builder = std::env::var("ATTO_NATIVE_BUILDER")
        .expect("ATTO_NATIVE_BUILDER: path of atto-source.llvm/scripts/build-native-source-cli.sh");
    let file = |end: &str| format!("{name}{end}");
    fs::write(dir.0.join(file(".o")), object).unwrap();
    if agent {
        fs::write(dir.0.join("agent.c"), AGENT).unwrap();
        ok(dir.run("cc", &["-c", "agent.c", "-o", "agent.o"]));
        fs::rename(dir.0.join(file(".o")), dir.0.join("alone.o")).unwrap();
        ok(dir.run("ld", &["-r", "alone.o", "agent.o", "-o", &file(".o")]));
    }
    ok(dir.run("bash", &[&builder, &file(".o"), &file("-out")]));
    dir.0.join(file("-out")).join("native-cli")
}

/// A waiting function goes on in a new call, often on another thread. Its frames, those
/// of the code it runs in place, and the variables are then the same as before.
#[test]
#[ignore = "needs ATTO_NATIVE_BUILDER, the runtime linker of atto-source.llvm"]
fn waiting_functions_keep_their_frames() {
    let cancelled = "../exception-control-v1/pass/cancel_when_the_parent_ends.atto";
    for (name, source, code) in [
        ("nested", fixture("nested.atto"), 1),
        ("function_values", fixture("function_values.atto"), 56),
        ("values", fixture("values.atto"), 24),
        ("cancelled", fixture(cancelled), 1),
    ] {
        let dir = Dir::new(name, &source);
        let plain = ok(dir.compiler(&["emit-hosted-nominal-object-v1", "shop/p.atto"]));
        let plain = native(&dir, "plain", plain, false);
        let probed = native(&dir, "probed", dir.object(), true);
        for carriers in ["1", "4"] {
            let run = |program: &Path| {
                let mut command = Command::new(program);
                command.args(["--carriers", carriers, "--"]);
                command.env("TRACE", dir.0.join("t")).env("ARM_LINE", "all");
                let out = command.output().unwrap();
                assert_eq!(out.status.code(), Some(code), "{name}");
                String::from_utf8(out.stdout).unwrap()
            };
            assert_eq!(run(&probed), run(&plain), "{name}");
            let mut hits = stops(&fs::read_to_string(dir.0.join("t")).unwrap());
            // Actors and tasks may interleave, but not what one place of them runs.
            hits.sort_by_key(|hit| {
                let outermost = hit.rsplit(" < ").next().unwrap();
                outermost.split(' ').next().unwrap().to_owned()
            });
            let expected = fixture(&format!("{name}.expected"));
            assert_eq!(hits.join("\n") + "\n", expected, "{name} {carriers}");
        }
    }
}

/// The program checks how much stack is left. The checks of a debugger must not make a
/// long function look too large for the stack of an actor.
#[test]
#[ignore = "needs ATTO_NATIVE_BUILDER, the runtime linker of atto-source.llvm"]
fn a_long_function_still_fits_the_stack() {
    let source = include_str!("fixtures/threads-v1/pass/deep-stack.atto");
    // On Linux the runtime itself takes some 170 KiB of a thread's stack. What is left of
    // 256 KiB has room for 400 ordinary calls of deep, but not for 400 that can be stopped.
    let small = "thread.create(deep, 400) with { stack_size = 256 * 1024; }";
    assert!(source.contains(small));
    let source = source.replace(small, &small.replace("256", "512"));
    let dir = Dir::new("stack", &source);
    let plain = ok(dir.compiler(&["emit-hosted-nominal-object-v1", "shop/p.atto"]));
    let plain = native(&dir, "plain", plain, false);
    let probed = native(&dir, "probed", dir.object(), true);
    let run = |program: &Path| {
        // glibc takes the size of an actor's stack from the limit, which is large.
        let limited = "ulimit -S -s 512 && exec \"$0\" --threads 4 --";
        let mut command = Command::new("bash");
        let out = command.args(["-c", limited]).arg(program).output().unwrap();
        assert_eq!(out.status.code(), Some(42), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let expected = run(&plain);
    assert!(expected.contains("handled 3"), "{expected}");
    assert_eq!(run(&probed), expected);
}
