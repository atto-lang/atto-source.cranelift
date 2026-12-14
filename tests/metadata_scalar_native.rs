//! Actual native metadata object execution and arity-profile isolation.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn metadata_objects_preserve_order_status_and_profile_caps() {
    use std::{fs, process::Command};
    let dir = std::env::temp_dir().join(format!("atto-metadata-native-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(dir.clone());
    let src = dir.join("guest.atto");
    let obj = dir.join("guest.o");
    let host = dir.join("host.c");
    let exe = dir.join("guest");
    let compiler = env!("CARGO_BIN_EXE_orescranelift");
    let emit = |mode: &str, text: &str| {
        fs::write(&src, text).unwrap();
        Command::new(compiler).arg(mode).arg(&src).output().unwrap()
    };
    let formals = |n: usize| {
        (0..n)
            .map(|i| format!("int p{i}"))
            .collect::<Vec<_>>()
            .join(",")
    };
    let actuals = |n: usize| (1..=n).map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    let wide = format!(
        "@bind(int bias ?= 2) fnc f({}) -> int {{ return p0*100+p15+bias; }} fnc main() -> int {{ return f({}); }}",
        formals(16),
        actuals(16)
    );
    let source_cases = [
        ("@bind(int scale ?= 2,int bias ?= 1) fnc f(int x) -> int { return scale*x+bias; } fnc main() -> int { const a=f::(bias=2,scale=4); return a(10)+a(20); }".to_owned(), 0, 124),
        (wide, 0, 118),
        ("@bind(int bias ?= 1) fnc f(int x) -> int { return x+bias; } fnc main() -> int { return f(9223372036854775807); }".to_owned(), 1, -99),
        ("@bind(int bias ?= 1) fnc f(int x) -> int { return x+bias; } fnc main() -> int { return f(9223372036854775807+1); }".to_owned(), 1, -99),
    ];
    for (source, status, expected) in source_cases {
        let out = emit("emit-metadata-scalar-object-v1", &source);
        assert!(
            out.status.success(),
            "{source}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stderr.is_empty() && out.stdout.starts_with(b"\x7fELF"));
        fs::write(&obj, out.stdout).unwrap();
        fs::write(&host, format!("#include <stdint.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void){{int64_t out=-99; int32_t s=oreslang_scalar_entry(0,0,0,0,&out); return s!={status} || out!={expected};}}\n")).unwrap();
        for opt in ["-O0", "-O2"] {
            let link = Command::new("cc")
                .args(["-std=c11", "-Wall", "-Wextra", "-Werror", opt])
                .arg(&host)
                .arg(&obj)
                .arg("-o")
                .arg(&exe)
                .output()
                .unwrap();
            assert!(link.status.success(), "{link:?}");
            assert!(
                Command::new(&exe).status().unwrap().success(),
                "{source} {opt}"
            );
        }
    }
    let too_wide = format!(
        "@bind(int bias ?= 2) fnc f({}) -> int {{ return p0+bias; }} fnc main() -> int {{ return f({}); }}",
        formals(17),
        actuals(17)
    );
    let ordinary_wide = format!(
        "fnc f({}):int{{return p0;}} pub fnc main():int{{return f({});}}",
        formals(13),
        actuals(13)
    );
    for (mode, source) in [
        ("emit-metadata-scalar-object-v1", too_wide),
        ("emit-object", ordinary_wide.clone()),
        ("run", ordinary_wide),
        ("emit-metadata-scalar-object-v1", "@bind(int bias) fnc f(int x) -> int { return x+bias; } fnc main() -> int { return f::(bias=1,bias=2)(1); }".to_owned()),
    ] {
        let out = emit(mode, &source);
        assert_eq!(out.status.code(), Some(1), "{mode}: {source}");
        assert!(out.stdout.is_empty() && !out.stderr.is_empty(), "{source}");
    }
    println!("METADATA_NATIVE_PROFILE_PASS native_calls=8 denials=4");
}
