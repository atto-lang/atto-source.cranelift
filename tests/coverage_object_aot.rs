//! `emit-coverage-object-v1`: counters compiled into the AOT object count each
//! hook exactly when it happens and do not change the guest (atto.tool-hooks.v1).
//! Expected keys and counts are the ones atto-source.rs gives the same source.
#![cfg(all(unix, target_pointer_width = "64"))]
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn dir(name: &str, source: &str) -> Dir {
    let path = std::env::temp_dir().join(format!("atto-cov-{name}-{}", std::process::id()));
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
fn ok(o: Output) -> Vec<u8> {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    o.stdout
}
fn cover(dir: &Dir) -> Output {
    compiler(
        dir,
        &["emit-coverage-object-v1", "p.atto", "u/p.atto", "map.json"],
    )
}
/// Semantic ids in map order, without the unit prefix.
fn sites(map: &str) -> Vec<String> {
    map.split(r#""semantic_id":"u/p.atto::"#)
        .skip(1)
        .map(|s| s[..s.find('"').unwrap()].to_owned())
        .collect()
}
/// Link and run `status value`, then the counters after `runs` calls that all
/// start from `preset`.
fn run(dir: &Dir, object: &[u8], sites: usize, preset: u64, runs: usize) -> (String, Vec<u64>) {
    fs::write(dir.0.join("g.o"), object).unwrap();
    let (declare, set, print) = if sites == 0 {
        Default::default()
    } else {
        (
            format!("extern int64_t atto_cov_counters_v1[{sites}];"),
            format!(
                "for(int i=0;i<{sites};i++){{ if(atto_cov_counters_v1[i]) return 9; atto_cov_counters_v1[i]={preset}; }}"
            ),
            format!(
                "for(int i=0;i<{sites};i++) printf(\"%lld\\n\",(long long)atto_cov_counters_v1[i]);"
            ),
        )
    };
    fs::write(
        dir.0.join("h.c"),
        format!(
            r#"#include <stdint.h>
#include <stdio.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
{declare}
int main(void) {{ int64_t out=1234567; int32_t status=0; {set}
  for(int r=0;r<{runs};r++) status=oreslang_scalar_entry(0,0,0,0,&out);
  printf("%d %lld\n",status,(long long)out); {print} return 0; }}
"#
        ),
    )
    .unwrap();
    ok(Command::new("cc")
        .current_dir(&dir.0)
        .args(["-std=c11", "-Wall", "-Werror", "h.c", "g.o", "-o", "g"])
        .output()
        .unwrap());
    let text = String::from_utf8(ok(Command::new(dir.0.join("g")).output().unwrap())).unwrap();
    let mut lines = text.lines();
    let result = lines.next().unwrap().to_owned();
    (result, lines.map(|n| n.parse().unwrap()).collect())
}
fn check(name: &str, source: &str, result: &str, expected: &str) {
    let dir = dir(name, source);
    let plain = ok(compiler(&dir, &["emit-object", "p.atto"]));
    assert_eq!(run(&dir, &plain, 0, 0, 1).0, result);
    let object = ok(cover(&dir));
    let ids = sites(&fs::read_to_string(dir.0.join("map.json")).unwrap());
    let (covered, counts) = run(&dir, &object, ids.len(), 0, 1);
    assert_eq!(covered, result, "coverage changed the guest");
    let actual: Vec<_> = ids
        .iter()
        .zip(&counts)
        .map(|(id, n)| format!("{id}={n}"))
        .collect();
    assert_eq!(actual.join(" "), expected);
}

#[test]
fn branches_nest_and_shared_suffixes_count_once_per_pass() {
    check(
        "nested",
        "fnc f(int a): int { if a > 3 { if a > 5 { return 1; } } else { if a > 1 { return 3; } } return 7; }\npub fnc main(): int { return f(9) + f(4) + f(2) + f(0); }\n",
        "0 18",
        "f/1=4 f/1/coverage/10=1 f/1/coverage/5=1 f/1/g0=2 f/1/g1=1 f/1/g2=2 f/1/g3=1 f/1/site/0=4 f/1/site/1=2 f/1/site/2=1 f/1/site/3=2 f/1/site/4=1 f/1/site/5=2 main/0=1 main/0/site/0=1",
    );
}

#[test]
fn assignments_and_locals_count_each_statement() {
    check(
        "set",
        "fnc f(int a): int { let int w = 0; if a > 2 then set w <- 4; fi set w <- w + 1; return w; }\npub fnc main(): int { return f(1) + f(9) + f(3); }\n",
        "0 11",
        "f/1=3 f/1/coverage/5=1 f/1/g0=2 f/1/site/0=3 f/1/site/1=3 f/1/site/2=2 f/1/site/3=3 f/1/site/4=3 main/0=1 main/0/site/0=1",
    );
    check(
        "untyped",
        "fnc f(int a): int { val x = a + 1; val y = x * 2; return x + y; }\npub fnc main(): int { return f(1) + f(5); }\n",
        "0 24",
        "f/1=2 f/1/site/0=2 f/1/site/1=2 f/1/site/2=2 main/0=1 main/0/site/0=1",
    );
}

#[test]
fn a_failing_guest_keeps_its_status_and_the_hits_before_it() {
    // f(9) overflows, so the second f(1) never runs. h is never called.
    check(
        "overflow",
        "fnc h(): int { return 1; }\nfnc f(int a): int { if a > 3 { return 9223372036854775807 + a; } return 2; }\npub fnc main(): int { return f(1) + f(9) + f(1); }\n",
        "1 1234567",
        "f/1=2 f/1/coverage/4=1 f/1/g0=1 f/1/site/0=2 f/1/site/1=1 f/1/site/2=1 h/0=0 h/0/site/0=0 main/0=1 main/0/site/0=1",
    );
}

#[test]
fn counters_saturate_and_never_wrap() {
    let dir = dir("saturate", "pub fnc main(): int { return 42; }\n");
    let object = ok(cover(&dir));
    let limit = u64::from(u32::MAX);
    assert_eq!(
        run(&dir, &object, 2, limit - 2, 1),
        ("0 42".into(), vec![limit - 1; 2])
    );
    assert_eq!(
        run(&dir, &object, 2, limit - 2, 5),
        ("0 42".into(), vec![limit; 2])
    );
}

#[test]
fn plain_objects_have_no_counters_and_builds_repeat() {
    let dir = dir(
        "plain",
        "fnc f(int a): int { if a > 3 { return 5; } return 2; }\npub fnc main(): int { return f(1); }\n",
    );
    let named = |object: &[u8]| object.windows(20).any(|w| w == b"atto_cov_counters_v1");
    let plain = ok(compiler(&dir, &["emit-object", "p.atto"]));
    let covered = ok(cover(&dir));
    assert!(!named(&plain) && named(&covered));
    assert_eq!(ok(compiler(&dir, &["emit-object", "p.atto"])), plain);
    // A map belongs to one object and is never overwritten.
    let again = cover(&dir);
    assert!(!again.status.success() && again.stdout.is_empty());
    let map = fs::read(dir.0.join("map.json")).unwrap();
    fs::remove_file(dir.0.join("map.json")).unwrap();
    assert_eq!(ok(cover(&dir)), covered);
    assert_eq!(fs::read(dir.0.join("map.json")).unwrap(), map);
}

#[test]
fn unsupported_programs_are_refused_without_object_or_map() {
    for (name, source) in [
        (
            "match",
            "fnc f(bool b): int { return match b over on true -> 1, on false -> 2 end; }\npub fnc main(): int { return f(true); }\n",
        ),
        (
            "conditional",
            "fnc g(int a): int { return a; }\nfnc f(int a): int { ^? g(a); ^ 17; }\npub fnc main(): int { return f(0); }\n",
        ),
        (
            "try",
            "fnc f(int a): int { try { return a + 1; } catch (e) { if e is type ArithmeticOverflowError { return 7; } else { throw e; } } finally { } }\npub fnc main(): int { return f(1); }\n",
        ),
    ] {
        let dir = dir(name, source);
        ok(compiler(&dir, &["emit-object", "p.atto"]));
        let refused = cover(&dir);
        assert!(
            !refused.status.success() && refused.stdout.is_empty(),
            "{name}"
        );
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains("E_COVERAGE_UNSUPPORTED"),
            "{name}"
        );
        assert!(!dir.0.join("map.json").exists(), "{name}");
    }
}

#[test]
fn capabilities_name_the_coverage_hooks() {
    let dir = dir("capabilities", "");
    let manifest = String::from_utf8(ok(compiler(&dir, &["--instrument-capabilities"]))).unwrap();
    assert!(manifest.contains(r#""coverage": {"modes": ["aot"], "level": "L1"}"#));
    assert!(
        manifest.contains(
            r#""stmt": {"index": "partial", "coverage": "supported", "debugger": "supported", "*": "unsupported"}"#
        )
    );
    assert!(manifest.contains(
        r#""error.catch": {"coverage": "supported", "debugger": "supported", "*": "unsupported"}"#
    ));
    assert!(manifest.contains(r#""error.recover": "unsupported""#));
    assert!(manifest.contains("emit-coverage-nominal-object-v1"));
    assert!(manifest.contains(r#""profiler": {"modes": ["aot"], "level": "L1"}"#));
    assert!(manifest.contains(r#""debugger": {"modes": ["aot_dormant"], "level": "L1"}"#));
}
