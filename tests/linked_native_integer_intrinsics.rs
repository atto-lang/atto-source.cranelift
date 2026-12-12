//! Linked native lowering for the named signed Integer.rem/mod intrinsics.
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
        "atto-cranelift-linked-integer-{}-{id}.atto",
        std::process::id()
    ));
    fs::write(&path, source).expect("write temporary guest");
    let output = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("run")
        .arg(&path)
        .output()
        .expect("run actual Cranelift CLI");
    fs::remove_file(&path).expect("remove temporary guest");
    output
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
