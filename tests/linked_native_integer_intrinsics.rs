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
            || String::from_utf8_lossy(&zero.stderr).to_ascii_lowercase().contains("divisor"),
        "{}",
        String::from_utf8_lossy(&zero.stderr)
    );
}

#[test]
fn linked_integer_intrinsics_reject_boolean_operands_and_wrong_arity() {
    for expr in ["Integer.rem(true, 2)", "Integer.mod(1, false)", "Integer.rem(1)"] {
        let source = format!(
            "fnc calc(int n): int {{ return {expr}; }}\npub fnc main(): int {{ return calc(1); }}"
        );
        let output = execute(&source);
        assert_eq!(output.status.code(), Some(1), "{expr}");
        assert!(output.stdout.is_empty(), "{expr}");
        assert!(!output.stderr.is_empty(), "{expr}");
    }
}
