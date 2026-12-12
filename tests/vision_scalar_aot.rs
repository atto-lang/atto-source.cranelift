// Independent bounded vision arithmetic guests: actual AOT objects, not host-only tests.
#[cfg(all(unix, target_pointer_width = "64"))]
#[test]
fn bounded_vision_scalar_aot() {
    use std::{fs, process::Command};
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let dir = std::env::temp_dir().join(format!("atto-vision-aot-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let _cleanup = Cleanup(dir.clone());
    // Use the braced, typed predicate/return profile rather than the
    // literal-bool-only conditional ternary profile.
    for (mode, guest, expected) in [
        (
            "budget",
            "pub fnc main(int u, int n, int b): int { \
             if b < 1 { return 0; } if b > 2147483647 { return 0; } \
             if u < 0 { return 0; } if u > b { return 0; } \
             if n < 1 { return 0; } if n > b-u { return 0; } return 1; }",
            "VISION_BUDGET_PASS 2197",
        ),
        (
            "nms",
            "pub fnc main(int a, int b, int i, int t): int { \
             if a < 1 { return 0; } if a > 4194304 { return 0; } \
             if b < 1 { return 0; } if b > 4194304 { return 0; } \
             if i < 0 { return 0; } if i > a { return 0; } if i > b { return 0; } \
             if t < 0 { return 0; } if t > 100 { return 0; } \
             if i*100 > (a+b-i)*t { return 1; } return 0; }",
            "VISION_NMS_PASS 28561",
        ),
    ] {
        let source = dir.join(format!("{mode}.atto"));
        let object = dir.join(format!("{mode}.o"));
        let harness = dir.join(format!("{mode}.c"));
        let binary = dir.join(mode);
        fs::write(&source, guest).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("emit-object")
            .arg(&source)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{mode}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stderr.is_empty() && !output.stdout.is_empty());
        #[cfg(target_os = "linux")]
        assert!(output.stdout.starts_with(b"\x7fELF"), "expected ELF object");
        fs::write(&object, output.stdout).unwrap();
        fs::write(&harness, include_str!("fixtures/vision_scalar_aot.c")).unwrap();
        for opt in ["-O0", "-O2"] {
            let linked = Command::new("cc")
                .args([
                    "-std=c11",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    "-fsanitize=undefined",
                    "-fno-sanitize-recover=all",
                    opt,
                ])
                .arg(if mode == "budget" { "-DBUDGET" } else { "-DNMS" })
                .arg(&harness)
                .arg(&object)
                .arg("-o")
                .arg(&binary)
                .output()
                .unwrap();
            assert!(
                linked.status.success(),
                "{mode} {opt}: {}",
                String::from_utf8_lossy(&linked.stderr)
            );
            let run = Command::new(&binary).output().unwrap();
            assert!(
                run.status.success(),
                "{mode} {opt}: {}",
                String::from_utf8_lossy(&run.stderr)
            );
            assert!(run.stderr.is_empty());
            assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), expected);
        }
    }
}
