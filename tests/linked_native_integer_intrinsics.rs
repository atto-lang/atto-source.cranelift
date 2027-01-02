//! Linked native lowering for the named signed Integer.rem/mod intrinsics.
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    directory: PathBuf,
    source: PathBuf,
}

impl Fixture {
    fn new(source: &str) -> Self {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let directory = std::env::temp_dir().join(format!(
            "atto-cranelift-linked-integer-{}-{id}",
            std::process::id()
        ));
        // create_dir is atomic and refuses a pre-existing path; never follow
        // a pre-created symlink from a shared temporary directory.
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(&directory)
            .expect("create isolated temporary guest directory");
        let source_path = directory.join("guest.atto");
        if let Err(error) = fs::write(&source_path, source) {
            let _ = fs::remove_dir(&directory);
            panic!("write temporary guest: {error}");
        }
        Self {
            directory,
            source: source_path,
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // Also runs if spawning or collecting the child process panics.
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn execute(source: &str) -> Output {
    let fixture = Fixture::new(source);
    Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("run")
        .arg(&fixture.source)
        .current_dir(&fixture.directory)
        .output()
        .expect("run actual Cranelift CLI")
}

#[test]
fn linked_helpers_execute_signed_remainder_and_nonnegative_modulus() {
    let modulo = execute(
        "fnc byte_mod(int n): int { return Integer.mod(n, 256); }\npub fnc main(): int { return byte_mod(-257); }",
    );
    assert_eq!(
        modulo.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&modulo.stderr)
    );
    assert_eq!(modulo.stdout, b"255\n");
    assert!(modulo.stderr.is_empty());

    let remainder = execute(
        "fnc byte_rem(int n, int d): int { return Integer.rem(n, d); }\npub fnc main(): int { return byte_rem(-257, 256); }",
    );
    assert_eq!(
        remainder.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&remainder.stderr)
    );
    assert_eq!(remainder.stdout, b"-1\n");
    assert!(remainder.stderr.is_empty());

    // Mod is normalized to a non-negative result even with a negative divisor.
    let negative_divisor = execute(
        "fnc byte_mod(int n, int d): int { return Integer.mod(n, d); }\npub fnc main(): int { return byte_mod(-257, -256); }",
    );
    assert_eq!(
        negative_divisor.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&negative_divisor.stderr)
    );
    assert_eq!(negative_divisor.stdout, b"255\n");
    assert!(negative_divisor.stderr.is_empty());

    // The modulus is non-negative for either sign of the divisor.
    let positive_over_negative_divisor = execute(
        "fnc byte_mod(int n, int d): int { return Integer.mod(n, d); }\npub fnc main(): int { return byte_mod(257, -256); }",
    );
    assert_eq!(
        positive_over_negative_divisor.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&positive_over_negative_divisor.stderr)
    );
    assert_eq!(positive_over_negative_divisor.stdout, b"1\n");
    assert!(positive_over_negative_divisor.stderr.is_empty());
}

#[test]
fn linked_remainder_handles_minimum_over_minus_one_and_zero_divisor() {
    let overflow = execute(
        "fnc rem(int n, int d): int { return Integer.rem(n, d); }\npub fnc main(): int { return rem(-9223372036854775808, -1); }",
    );
    assert_eq!(
        overflow.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&overflow.stderr)
    );
    assert_eq!(overflow.stdout, b"0\n");

    let zero = execute(
        "fnc rem(int n, int d): int { return Integer.mod(n, d); }\npub fnc main(): int { return rem(7, 0); }",
    );
    assert_eq!(zero.status.code(), Some(1));
    assert!(zero.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&zero.stderr)
            .to_ascii_lowercase()
            .contains("division")
            || String::from_utf8_lossy(&zero.stderr)
                .to_ascii_lowercase()
                .contains("divisor"),
        "{}",
        String::from_utf8_lossy(&zero.stderr)
    );
}

#[test]
fn linked_integer_intrinsics_reject_boolean_operands_and_wrong_arity() {
    for expr in [
        "Integer.rem(true, 2)",
        "Integer.mod(1, false)",
        "Integer.rem(1)",
    ] {
        let source = format!(
            "fnc calc(int n): int {{ return {expr}; }}\npub fnc main(): int {{ return calc(1); }}"
        );
        let output = execute(&source);
        assert_eq!(output.status.code(), Some(1), "{expr}");
        assert!(output.stdout.is_empty(), "{expr}");
        assert!(!output.stderr.is_empty(), "{expr}");
    }
}

// Shared corpus: atto-platform-conformance #1615, commit
// 996119aa494055aadb8f1dbbe4b51648dbf0fce1, generator blob
// 2d659896f978418d03f439f8d17565483c306d94.
// Frozen decimal rows and exact source template; no network checkout.
const SHARED_CORPUS: &str = include_str!("fixtures/named-i64-arithmetic-v1.tsv");

fn shared_cases() -> impl Iterator<Item = (&'static str, String, &'static str)> {
    SHARED_CORPUS.lines().map(|line| {
        let fields: Vec<_> = line.split('\t').collect();
        assert_eq!(fields.len(), 5);
        let id = fields[0];
        let op = fields[1];
        let n = fields[2].parse::<i64>().unwrap();
        let d = fields[3].parse::<i64>().unwrap();
        assert!(matches!(op, "rem" | "mod"));
        let expected = fields[4];
        if d == 0 {
            assert_eq!(expected, "division_by_zero");
        } else {
            let r = i128::from(n) % i128::from(d);
            let reference = if op == "mod" && r < 0 {
                r + i128::from(d).abs()
            } else {
                r
            };
            assert_eq!(expected.parse::<i128>().unwrap(), reference);
        }
        let source = format!(
            "fnc calc(int n, int d): int {{ return Integer.{op}(n, d); }}\npub fnc main(): int {{ return calc({n}, {d}); }}\n"
        );
        (id, source, expected)
    })
}

#[test]
fn shared_named_i64_corpus_native_jit() {
    let mut values = 0;
    let mut errors = 0;
    let mut ids = std::collections::HashSet::new();
    for (id, source, expected) in shared_cases() {
        assert!(ids.insert(id), "duplicate case {id}");
        let output = execute(&source);
        if expected == "division_by_zero" {
            assert_eq!(output.status.code(), Some(1), "{id}: {output:?}");
            assert!(output.stdout.is_empty(), "{id}");
            let diagnostic = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
            assert!(
                diagnostic.contains("division") || diagnostic.contains("divisor"),
                "{id}: {diagnostic}"
            );
            errors += 1;
        } else {
            assert_eq!(output.status.code(), Some(0), "{id}: {output:?}");
            assert_eq!(output.stdout, format!("{expected}\n").into_bytes(), "{id}");
            assert!(output.stderr.is_empty(), "{id}");
            values += 1;
        }
    }
    assert_eq!((values, errors, ids.len()), (264, 24, 288));
    println!("SHARED_NAMED_I64_JIT values={values} errors={errors}");
}

#[cfg(all(unix, target_pointer_width = "64"))]
#[test]
fn shared_named_i64_corpus_linked_object_aot() {
    let mut values = 0;
    let mut errors = 0;
    for (id, source, expected) in shared_cases() {
        let fixture = Fixture::new(&source);
        let obj = fixture.directory.join("guest.o");
        let driver = fixture.directory.join("driver.c");
        let exe = fixture.directory.join("guest");
        let emitted = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("emit-object")
            .arg(&fixture.source)
            .output()
            .unwrap();
        assert!(emitted.status.success(), "{id}: {emitted:?}");
        assert!(
            !emitted.stdout.is_empty() && emitted.stderr.is_empty(),
            "{id}"
        );
        fs::write(&obj, emitted.stdout).unwrap();
        fs::write(
            &driver,
            r#"#include <stdint.h>
#include <inttypes.h>
#include <stdio.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
int main(void) {
    int64_t out = -99;
    int32_t status = oreslang_scalar_entry(0,0,0,0,&out);
    printf("%" PRId32 " %" PRId64 "\n", status, out);
    return 0;
}
"#,
        )
        .unwrap();
        let linked = Command::new("cc")
            .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-O2"])
            .arg(&driver)
            .arg(&obj)
            .arg("-o")
            .arg(&exe)
            .output()
            .unwrap();
        assert!(linked.status.success(), "{id}: {linked:?}");
        let output = Command::new(&exe).output().unwrap();
        assert!(output.status.success() && output.stderr.is_empty(), "{id}");
        if expected == "division_by_zero" {
            // ABI status 2 must not overwrite the output slot.
            assert_eq!(output.stdout, b"2 -99\n", "{id}");
            errors += 1;
        } else {
            assert_eq!(
                output.stdout,
                format!("0 {expected}\n").into_bytes(),
                "{id}"
            );
            values += 1;
        }
    }
    assert_eq!((values, errors), (264, 24));
    println!("SHARED_NAMED_I64_AOT values={values} errors={errors}");
}

#[test]
fn named_intrinsics_reject_invalid_operands_without_output() {
    for expression in [
        "Integer.mod(1)",
        "Integer.rem(1, 2, 3)",
        "Integer.mod(true, 2)",
        "Integer.rem(2, false)",
        "Integer.mod(1, 0)",
    ] {
        let output = execute(&format!("pub fnc main(): int {{ return {expression}; }}"));
        assert!(!output.status.success(), "{expression}");
        assert!(output.stdout.is_empty(), "{expression}");
        let error = String::from_utf8_lossy(&output.stderr);
        if expression.contains("true") || expression.contains("false") {
            assert!(
                error.contains("E_LINK_INTEGER_OPERANDS"),
                "{expression}: {error}"
            );
        } else {
            assert!(!error.is_empty(), "{expression}");
        }
    }
}
#[test]
fn minimum_divisor_and_nested_arguments_keep_exact_integer_semantics() {
    for (expression, expected) in [
        (
            "Integer.mod(-1, -9223372036854775808)",
            "9223372036854775807\n",
        ),
        ("Integer.rem(-1, -9223372036854775808)", "-1\n"),
        ("Integer.mod(Integer.rem(-257, 256), 256)", "255\n"),
        (
            "Integer.mod(9223372036854775807, -9223372036854775808)",
            "9223372036854775807\n",
        ),
    ] {
        let output = execute(&format!("pub fnc main(): int {{ return {expression}; }}"));
        assert!(
            output.status.success(),
            "{expression}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, expected.as_bytes(), "{expression}");
        assert!(output.stderr.is_empty());
    }
}
