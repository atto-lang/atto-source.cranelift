//! Closed public scalar helpers: real compiler object output, native linker,
//! checked ABI results and fail-closed type/graph validation.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
#[test]
fn closed_public_helpers_native_objects() {
    use std::{fs, process::Command};
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let dir = std::env::temp_dir().join(format!("atto-public-helper-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let _cleanup = Cleanup(dir.clone());
    let src = dir.join("guest.atto");
    let obj = dir.join("guest.o");
    let host = dir.join("driver.c");
    let exe = dir.join("guest");
    let compiler = env!("CARGO_BIN_EXE_orescranelift");
    let compile = |text: &str| {
        fs::write(&src, text).unwrap();
        Command::new(compiler)
            .arg("emit-object")
            .arg(&src)
            .output()
            .unwrap()
    };
    for (source, status, expected) in [
        (
            "pub fnc add(int n):int{return n+1;} pub fnc main():int{return add(41);}",
            0,
            42,
        ),
        (
            "pub fnc valid(int n):bool{return n>=0 && n<=255;} pub fnc main():int{if valid(255) then return 42; fi return 1;}",
            0,
            42,
        ),
        (
            "pub fnc pick(bool ok):int{if ok then return 42; fi return 7;} pub fnc main():int{return pick(false);}",
            0,
            7,
        ),
        (
            "pub fnc add(int n):int{const x=n+1;return x;} pub fnc main():int{return add(41);}",
            0,
            42,
        ),
        (
            "pub fnc bad(int n):int{return Integer.div_trunc(42, n);} pub fnc main():int{return bad(0);}",
            2,
            -99,
        ),
        (
            "pub fnc bad(int n):int{return n+1;} pub fnc main():int{return bad(9223372036854775807);}",
            1,
            -99,
        ),
        (
            "pub fnc bad(int n):bool{return n+1 eq 0;} pub fnc main():int{if false && bad(9223372036854775807) then return 7; fi return 42;}",
            0,
            42,
        ),
    ] {
        let out = compile(source);
        assert!(
            out.status.success(),
            "{source}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stderr.is_empty() && !out.stdout.is_empty());
        fs::write(&obj, out.stdout).unwrap();
        fs::write(&host, format!("#include <stdint.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void){{int64_t out=-99;int32_t s=oreslang_scalar_entry(0,0,0,0,&out);return s!={status} || out!={expected};}}\n")).unwrap();
        for opt in ["-O0", "-O2"] {
            let out = Command::new("cc")
                .args(["-std=c11", "-Wall", "-Wextra", "-Werror", opt])
                .arg(&host)
                .arg(&obj)
                .arg("-o")
                .arg(&exe)
                .output()
                .unwrap();
            assert!(out.status.success(), "{source}: {out:?}");
            assert!(
                Command::new(&exe).status().unwrap().success(),
                "{source} {opt}"
            );
        }
        println!("PUBLIC_HELPER_NATIVE_PASS {source}");
    }
    // The linked object ABI now supports up to four integer entry arguments.
    // Exercise that extension without relaxing the separate linked JIT boundary.
    let parameterized = "pub fnc f(int x):int{return x+1;} pub fnc main(int x):int{return f(x);}";
    let out = compile(parameterized);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stderr.is_empty() && !out.stdout.is_empty());
    fs::write(&obj, out.stdout).unwrap();
    fs::write(&host, "#include <stdint.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void){int64_t out=-99; if(oreslang_scalar_entry(41,0,0,0,&out)!=0 || out!=42)return 1; out=-99; if(oreslang_scalar_entry(-5,0,0,0,&out)!=0 || out!=-4)return 2; out=-99; return oreslang_scalar_entry(INT64_MAX,0,0,0,&out)!=1 || out!=-99;}\n").unwrap();
    for opt in ["-O0", "-O2"] {
        let out = Command::new("cc")
            .args(["-std=c11", "-Wall", "-Wextra", "-Werror", opt])
            .arg(&host)
            .arg(&obj)
            .arg("-o")
            .arg(&exe)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(Command::new(&exe).status().unwrap().success());
    }
    let jit = Command::new(compiler)
        .arg("run")
        .arg(&src)
        .arg("41")
        .output()
        .unwrap();
    assert_eq!(jit.status.code(), Some(1));
    assert!(jit.stdout.is_empty());
    assert!(String::from_utf8_lossy(&jit.stderr).contains("E_LINK_MAIN_ARITY"));
    for source in [
        "pub fnc f(bool x):bool{return x;} pub fnc main():int{if f(1) then return 42; fi return 0;}",
        "pub fnc f(int x):bool{return x;} pub fnc main():int{return 42;}",
        "pub fnc f(int x):int{return f(x);} pub fnc main():int{return 42;}",
        "pub fnc f(int x):int{return x;} fnc f(int x):int{return x;} pub fnc main():int{return 42;}",
        "pub fnc f(int x):int{return x;} pub fnc main(bool x):int{return f(1);}",
        "pub fnc f(int x):int{return x;} pub fnc main(int a,int b,int c,int d,int e):int{return f(e);}",
        "pub fnc f(int x):int{return x;} pub fnc main():bool{return true;}",
    ] {
        let out = compile(source);
        assert_eq!(out.status.code(), Some(1), "{source}: {out:?}");
        assert!(out.stdout.is_empty() && !out.stderr.is_empty(), "{source}");
        assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked at"));
        println!("PUBLIC_HELPER_NATIVE_REJECT {source}");
    }
    println!(
        "PUBLIC_HELPER_AOT_COMPLETE native=16 rejected=7 parameterized_abi_calls=6 jit_parameterized_rejected=1"
    );
}
