//! Named Integer.rem/mod calls inside Cranelift's private-helper grammar.
//! Exercises helper parsing, typed Expr remapping, real native JIT execution,
//! signed boundary behavior and fail-closed divisor-zero traps.
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn execute(source: &str) -> Output {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let path: PathBuf = std::env::temp_dir().join(format!(
        "atto-cranelift-named-int-helper-{}-{id}.atto",
        std::process::id()
    ));
    fs::write(&path, source).expect("write temporary guest");
    let output = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("run")
        .arg(&path)
        .output()
        .expect("run real Cranelift CLI");
    fs::remove_file(&path).expect("remove temporary guest");
    output
}

#[test]
fn private_helpers_execute_named_rem_and_mod() {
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
}

#[test]
fn helper_intrinsics_preserve_i64_corner_cases_and_zero_divisor_trap() {
    let minimum = execute(
        "fnc remainder(int n, int d): int { return Integer.rem(n, d); }\npub fnc main(): int { return remainder(-9223372036854775808, -1); }",
    );
    assert_eq!(
        minimum.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&minimum.stderr)
    );
    assert_eq!(minimum.stdout, b"0\n");

    let zero = execute(
        "fnc modulo(int n, int d): int { return Integer.mod(n, d); }\npub fnc main(): int { return modulo(7, 0); }",
    );
    assert_eq!(zero.status.code(), Some(1));
    assert!(zero.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&zero.stderr)
            .to_ascii_lowercase()
            .contains("divisor")
            || String::from_utf8_lossy(&zero.stderr)
                .to_ascii_lowercase()
                .contains("division"),
        "{}",
        String::from_utf8_lossy(&zero.stderr)
    );
}

#[test]
fn helper_intrinsics_match_widened_signed_oracle() {
    for n in [i64::MIN, -257, -1, 0, 1, 257, i64::MAX] {
        for d in [1i64, 2, 3, 256, i64::MAX] {
            for operation in ["rem", "mod"] {
                let source = format!(
                    "fnc calc(int n, int d): int {{ return Integer.{operation}(n, d); }}\npub fnc main(): int {{ return calc({n}, {d}); }}"
                );
                let widened = i128::from(n) % i128::from(d);
                let expected = if operation == "mod" && widened < 0 {
                    widened + i128::from(d)
                } else {
                    widened
                };
                let output = execute(&source);
                assert_eq!(
                    output.status.code(),
                    Some(0),
                    "{operation}({n}, {d}): {}",
                    String::from_utf8_lossy(&output.stderr)
                );
                assert_eq!(output.stdout, format!("{expected}\n").into_bytes());
                assert!(output.stderr.is_empty());
            }
        }
    }
}
