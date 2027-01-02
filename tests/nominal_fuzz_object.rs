//! `emit-fuzz-nominal-object-v1` and `emit-race-nominal-object-v1`: the hooks of
//! clang's trace-pc-guard, trace-cmp, trace-loads and trace-stores are called,
//! and the program still does the same.
#![cfg(all(unix, target_pointer_width = "64"))]
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use std::{fs, path::Path, process::Command};

/// Aborts on a guard outside the table, and tells what it saw on stderr.
const HOOKS: &str = r#"
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
extern uint32_t atto_fuzz_guards_v1[];
extern const uint64_t atto_fuzz_guard_count_v1;
static int compared_7_and_41;
void __sanitizer_cov_trace_pc_guard(uint32_t *guard) {
    if (guard < atto_fuzz_guards_v1 || guard >= atto_fuzz_guards_v1 + atto_fuzz_guard_count_v1) abort();
    ++*guard;
}
void __sanitizer_cov_trace_cmp1(uint8_t a, uint8_t b) { (void)a; (void)b; }
void __sanitizer_cov_trace_cmp2(uint16_t a, uint16_t b) { (void)a; (void)b; }
void __sanitizer_cov_trace_cmp4(uint32_t a, uint32_t b) { (void)a; (void)b; }
void __sanitizer_cov_trace_cmp8(uint64_t a, uint64_t b) { compared_7_and_41 |= (a == 7 && b == 41) || (a == 41 && b == 7); }
__attribute__((destructor)) static void tell(void) {
    unsigned reached = 0;
    for (uint64_t i = 0; i < atto_fuzz_guard_count_v1; ++i) reached += atto_fuzz_guards_v1[i] != 0;
    fprintf(stderr, "%llu %u %d\n", (unsigned long long)atto_fuzz_guard_count_v1, reached, compared_7_and_41);
}
"#;

struct Seen {
    /// `None` is a checked guest failure.
    result: Option<i64>,
    blocks: u32,
    reached: u32,
    compared_7_and_41: bool,
}

fn emit(mode: &str, source: &Path) -> Vec<u8> {
    let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg(mode)
        .arg(source)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn linked(name: &str, source: &str, hooks: &str, mode: &str) -> std::process::Output {
    let dir = std::env::temp_dir().join(format!("atto-fuzz-object-{name}-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let file = |name: &str| dir.join(name);
    fs::write(file("p.atto"), source).unwrap();
    fs::write(file("host.c"), nominal_guest::HOST).unwrap();
    fs::write(file("hooks.c"), hooks).unwrap();
    let object = emit(mode, &file("p.atto"));
    fs::write(file("guest.o"), object).unwrap();
    let link = Command::new("cc")
        .args([file("host.c"), file("hooks.c"), file("guest.o")])
        .arg("-o")
        .arg(file("guest"))
        .output()
        .unwrap();
    assert!(
        link.status.success(),
        "{}",
        String::from_utf8_lossy(&link.stderr)
    );
    let out = Command::new(file("guest")).output().unwrap();
    fs::remove_dir_all(&dir).unwrap();
    out
}

fn fuzzed(name: &str, source: &str) -> Seen {
    let out = linked(name, source, HOOKS, "emit-fuzz-nominal-object-v1");
    let text = String::from_utf8(out.stderr).unwrap();
    let words: Vec<u32> = text
        .lines()
        .last()
        .expect("the hooks tell what they saw")
        .split(' ')
        .map(|word| word.parse().unwrap())
        .collect();
    let result = match out.status.code() {
        Some(0) => Some(
            String::from_utf8(out.stdout)
                .unwrap()
                .trim()
                .parse()
                .unwrap(),
        ),
        Some(9) => None,
        _ => panic!("{name}: {}", out.status),
    };
    Seen {
        result,
        blocks: words[0],
        reached: words[1],
        compared_7_and_41: words[2] == 1,
    }
}

#[test]
fn hooks_do_not_change_what_a_program_does() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/coverage-nominal");
    let mut programs = 0;
    for entry in fs::read_dir(fixtures).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|extension| extension != "atto") {
            continue;
        }
        let source = fs::read_to_string(&path).unwrap();
        // Some fixtures need more than this small host has.
        let expected = path.with_extension("expected");
        if !expected.is_file() || source.contains("actor ") {
            continue;
        }
        let name = path.file_stem().unwrap().to_str().unwrap();
        let seen = fuzzed(name, &source);
        // The first line is what the program gives in nominal_coverage.rs.
        let expected = fs::read_to_string(expected).unwrap();
        let expected = expected.lines().next().unwrap().parse().ok();
        assert_eq!(seen.result, expected, "{name}");
        assert!(0 < seen.reached && seen.reached <= seen.blocks, "{name}");
        programs += 1;
    }
    assert!(programs >= 10, "only {programs} programs");
}

#[test]
fn another_way_through_reaches_other_blocks_and_comparisons() {
    let program = |value| {
        format!(
            "fnc pick(int n): int {{
    if n == 41 do return 1; fi
    return 2;
}}
pub fnc main(): int {{
    let mut int n = 0;
    while n < {value} do n++; done
    return pick(n);
}}
"
        )
    };
    let (near, there) = (fuzzed("near", &program(7)), fuzzed("there", &program(41)));
    assert_eq!((near.result, there.result), (Some(2), Some(1)));
    assert_eq!(near.blocks, there.blocks);
    assert!(near.compared_7_and_41, "the operands of n == 41");
}

/// Counts the accesses, and looks at the value before each of them.
const ARRAY_HOOKS: &str = r#"
#include <stdint.h>
#include <stdio.h>
static int loads, stores;
static int64_t sum;
void __sanitizer_cov_load8(const int64_t *at) { ++loads; sum += *at; }
void __sanitizer_cov_store8(const int64_t *at) { ++stores; sum += *at; }
__attribute__((destructor)) static void tell(void) { fprintf(stderr, "%d %d %lld\n", loads, stores, (long long)sum); }
"#;

#[test]
fn every_access_to_an_array_is_told_first() {
    // The loops use the array without calls. The length and the place of the
    // elements are loaded for each access.
    let program = |n: i64| {
        format!(
            "pub fnc main(): int {{
    let mut Array<int> a = [100, 200, 300, 400];
    let mut int i = 0;
    while i < {n} do a.set(i, 1000); i++; done
    let mut int t = 0;
    set i <- 0;
    while i < {n} do set t <- t + a[i]; i++; done
    return t;
}}
"
        )
    };
    let told = |n: i64| -> Vec<i64> {
        let out = linked(
            &format!("arrays{n}"),
            &program(n),
            ARRAY_HOOKS,
            "emit-race-nominal-object-v1",
        );
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().trim(),
            (n * 1000).to_string()
        );
        let text = String::from_utf8(out.stderr).unwrap();
        text.trim()
            .split(' ')
            .map(|word| word.parse().unwrap())
            .collect()
    };
    let (two, four) = (told(2), told(4));
    assert_eq!((two[1], four[1]), (2, 4), "stores");
    assert_eq!(
        (two[0], four[0]),
        (10, 20),
        "two loads, and one more to read"
    );
}

#[test]
fn an_ordinary_object_has_no_hooks() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/coverage-nominal/loops.atto");
    let has =
        |object: &[u8], name: &str| object.windows(name.len()).any(|at| at == name.as_bytes());
    let plain = emit("emit-hosted-nominal-object-v1", &path);
    let fuzzed = emit("emit-fuzz-nominal-object-v1", &path);
    for name in ["__sanitizer_cov_trace_pc_guard", "atto_fuzz_guards_v1"] {
        assert!(!has(&plain, name) && has(&fuzzed, name), "{name}");
    }
    let (race, both) = (
        emit("emit-race-nominal-object-v1", &path),
        emit("emit-fuzz-race-nominal-object-v1", &path),
    );
    let (guard, load) = ("__sanitizer_cov_trace_pc_guard", "__sanitizer_cov_load8");
    assert!(!has(&plain, load) && !has(&fuzzed, load));
    assert!(has(&race, load) && !has(&race, guard));
    assert!(has(&both, load) && has(&both, guard));
}
