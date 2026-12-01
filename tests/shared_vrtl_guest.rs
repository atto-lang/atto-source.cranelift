//! Candidate source-identical guest test; no native support claim until executed.
use std::{fs, process::Command};
#[test]
fn shared_vrtl_guest_candidate() {
    let dir = std::env::temp_dir().join(format!("atto-vrtl-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(dir.clone());
    let source = dir.join("guest.atto");
    for (name, fixture, entry) in [
        (
            "admission",
            include_str!("fixtures/vrtl-parity/admission.atto"),
            "vrtl_fixture",
        ),
        (
            "lifecycle",
            include_str!("fixtures/vrtl-parity/lifecycle.atto"),
            "lifecycle_fixture",
        ),
    ] {
        fs::write(
            &source,
            format!("{fixture}\npub fnc main(): int {{ return {entry}(); }}\n"),
        )
        .unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("run")
            .arg(&source)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            "42",
            "{name}"
        );
        assert!(output.stderr.is_empty(), "{name}: {:?}", output.stderr);
    }
}

#[test]
fn nested_guards_preserve_fallthrough_and_lazy_branch() {
    let dir = std::env::temp_dir().join(format!("atto-vrtl-lazy-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(dir.clone());
    let source = dir.join("guest.atto");
    let prefix = "pub fnc choose(int n): int { if n eq 1 then if n eq 2 then return 7; fi if n eq 1 then return 42; fi fi return 19; }";
    for (arg, expected) in [(1, "42"), (0, "19")] {
        fs::write(
            &source,
            format!("{prefix}\npub fnc main(): int {{ return choose({arg}); }}"),
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("run")
            .arg(&source)
            .output()
            .unwrap();
        assert!(out.status.success(), "{:?}", out);
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), expected);
    }
    fs::write(&source,"pub fnc choose(int n): int { if n eq 0 then if n eq 0 then return 9223372036854775807 + n + 1; fi fi return 42; } pub fnc main(): int { return choose(1); }").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("run")
        .arg(&source)
        .output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out);
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "42");
}

#[test]
fn shared_lifecycle_independent_transition_matrix() {
    let dir = std::env::temp_dir().join(format!("atto-vrtl-matrix-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(dir.clone());
    let source = dir.join("matrix.atto");
    let fixture = include_str!("fixtures/vrtl-parity/lifecycle.atto");
    let mut checks = 0;
    for state in -1..=4 {
        for event in -1..=4 {
            let expected = match (state, event) {
                (1, 1) => 2,
                (1, 3) | (2, 2) | (2, 3) => 3,
                _ => 0,
            };
            // Preserve the entire canonical fixture, and append only an entry.
            // Separate entry programs preserve the scalar parser's guard budget.
            fs::write(&source, format!("{fixture}\npub fnc main(): int {{ return lifecycle_transition({state}, {event}); }}\n")).unwrap();
            let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
                .arg("run")
                .arg(&source)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "state={state} event={event}: {:?}",
                out
            );
            assert!(out.stderr.is_empty());
            assert_eq!(
                String::from_utf8_lossy(&out.stdout)
                    .trim()
                    .parse::<i64>()
                    .unwrap(),
                expected,
                "state={state} event={event}"
            );
            checks += 1;
        }
    }
    assert_eq!(checks, 36);
    println!("VRTL_CRANELIFT_MATRIX checks={checks}");
}
