//! Compiler-backed full-width status and lazy checked call propagation.
#[cfg(all(unix, target_pointer_width = "64"))]
#[test]
fn conditional_linked_object_status_and_rejection() {
    use std::{fs, process::Command};
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let dir = std::env::temp_dir().join(format!("atto-linked-conditional-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let _cleanup = Cleanup(dir.clone());
    let src = dir.join("guest.atto");
    let obj = dir.join("guest.o");
    let c = dir.join("driver.c");
    let exe = dir.join("guest");
    let compiler = env!("CARGO_BIN_EXE_orescranelift");
    let prefix = "fnc attempt(int n): int { return Integer.div_trunc(42, n); } ";
    for (body, status, expected) in [
        ("return?=[42] attempt(1); return attempt(0);", 0, 42),
        ("^?=[7] attempt(1); return 9;", 0, 9),
        ("return?=42 attempt(0); return 9;", 2, -99),
        ("^? 0; return attempt(0);", 2, -99),
        ("^?=[0] 0; return attempt(0);", 0, 0),
        ("let int x = 40; let int x = x + 2; ^?=[7] x; ^ x;", 0, 42),
        (
            "let int x = 40; let int x = x + 2; return?=[42] x; ^ 0;",
            0,
            42,
        ),
    ] {
        let source = format!(
            "{prefix}fnc choose(): int {{ {body} }} pub fnc main(): int {{ return choose(); }}"
        );
        fs::write(&src, &source).unwrap();
        let out = Command::new(compiler)
            .arg("emit-object")
            .arg(&src)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{source}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stderr.is_empty() && !out.stdout.is_empty());
        fs::write(&obj, &out.stdout).unwrap();
        fs::write(&c, format!("#include <stdint.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void){{int64_t out=-99;int32_t status=oreslang_scalar_entry(0,0,0,0,&out);return status!={status} || out!={expected};}}\n")).unwrap();
        for opt in ["-O0", "-O2"] {
            let link = Command::new("cc")
                .args(["-std=c11", "-Wall", "-Wextra", "-Werror", opt])
                .arg(&c)
                .arg(&obj)
                .arg("-o")
                .arg(&exe)
                .output()
                .unwrap();
            assert!(
                link.status.success(),
                "{}",
                String::from_utf8_lossy(&link.stderr)
            );
            assert!(Command::new(&exe).status().unwrap().success(), "{source}");
        }
    }
    for invalid in [
        "return?=[1,1] 1; return 42;",
        "^?=[] 1; return 42;",
        "return?=[1,true] 1; return 42;",
        "return?=[1] true; return 42;",
        "^? 1;",
        "return /* split */ ? 1; return 42;",
        "return? /* split */ =1 1; return 42;",
        "^?=9223372036854775808 1; return 42;",
        "const int x = 1; const int x = 2; ^?=2 x; return 42;",
    ] {
        fs::write(
            &src,
            format!("fnc choose(): int {{ {invalid} }} pub fnc main(): int {{ return choose(); }}"),
        )
        .unwrap();
        let out = Command::new(compiler)
            .arg("emit-object")
            .arg(&src)
            .output()
            .unwrap();
        assert!(
            !out.status.success() && out.status.code().is_some(),
            "{invalid}"
        );
        assert!(out.stdout.is_empty() && !out.stderr.is_empty(), "{invalid}");
    }
    println!("CONDITIONAL_LINKED_OBJECT_PASS native=14 rejected=9");
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
#[test]
fn conditional_linked_object_observes_no_heap_calls() {
    use std::{fs, process::Command};
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let dir = std::env::temp_dir().join(format!("atto-selector-heap-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let _cleanup = Cleanup(dir.clone());
    let src = dir.join("guest.atto");
    let obj = dir.join("guest.o");
    let host = dir.join("observer.c");
    let control = dir.join("control.c");
    let exe = dir.join("guest");
    fs::write(&host, include_str!("fixtures/contextual_aot_observer.c")).unwrap();
    fs::write(&control, include_str!("fixtures/contextual_aot_control.c")).unwrap();
    let compiler = env!("CARGO_BIN_EXE_orescranelift");
    let wrap = "-Wl,--wrap=malloc,--wrap=calloc,--wrap=realloc,--wrap=aligned_alloc,--wrap=free";
    for opt in ["-O0", "-O2"] {
        for hook in 0..=5 {
            let link = Command::new("cc")
                .args([
                    "-std=c11",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    "-fno-builtin",
                    opt,
                ])
                .args(["-DSTATUS=0", "-DEXPECTED=42", "-DCALLS=1"])
                .arg(format!("-DCONTROL_HOOK={hook}"))
                .arg(wrap)
                .arg(&host)
                .arg(&control)
                .arg("-o")
                .arg(&exe)
                .output()
                .unwrap();
            assert!(link.status.success(), "{link:?}");
            assert_eq!(
                Command::new(&exe).status().unwrap().code(),
                Some(if hook == 0 { 0 } else { 77 })
            );
        }
    }
    let prefix = "fnc attempt(int n): int { return Integer.div_trunc(42, n); } ";
    for (body, status, expected) in [
        ("return?=[42] attempt(1); return attempt(0);", 0, 42),
        ("^?=[7] attempt(1); return 9;", 0, 9),
        ("return?=42 attempt(0); return 9;", 2, 17),
        ("^? 0; return attempt(0);", 2, 17),
        ("^?=[0] 0; return attempt(0);", 0, 0),
        ("let int x = 40; let int x = x + 2; ^?=[7] x; ^ x;", 0, 42),
    ] {
        let source = format!(
            "{prefix}fnc choose(): int {{ {body} }} pub fnc main(): int {{ return choose(); }}"
        );
        fs::write(&src, &source).unwrap();
        let out = Command::new(compiler)
            .arg("emit-object")
            .arg(&src)
            .output()
            .unwrap();
        assert!(out.status.success(), "{source}: {out:?}");
        assert!(out.stderr.is_empty() && !out.stdout.is_empty());
        fs::write(&obj, &out.stdout).unwrap();
        let symbols = Command::new("nm").arg("-u").arg(&obj).output().unwrap();
        assert!(symbols.status.success());
        let names = String::from_utf8(symbols.stdout).unwrap();
        assert!(
            !names.lines().any(|line| {
                [
                    "malloc",
                    "calloc",
                    "realloc",
                    "aligned_alloc",
                    "free",
                    "GC_",
                    "atto_alloc",
                ]
                .iter()
                .any(|name| line.contains(name))
            }),
            "{names}"
        );
        for opt in ["-O0", "-O2"] {
            let link = Command::new("cc")
                .args([
                    "-std=c11",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    "-fno-builtin",
                    opt,
                ])
                .arg(wrap)
                .arg(format!("-DSTATUS={status}"))
                .arg(format!("-DEXPECTED={expected}"))
                .arg(&host)
                .arg(&obj)
                .arg("-o")
                .arg(&exe)
                .output()
                .unwrap();
            assert!(link.status.success(), "{link:?}");
            let result = Command::new(&exe).output().unwrap();
            assert!(result.status.success(), "{source} {opt}: {result:?}");
            assert_eq!(
                String::from_utf8(result.stdout).unwrap(),
                format!("CONTEXTUAL_AOT_OBSERVED calls=100000 status={status}\n")
            );
        }
    }
    println!("CONDITIONAL_HEAP_OBSERVER_PASS guest_calls=1200000 observer_controls=12");
}
