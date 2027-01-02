#![cfg(all(unix, target_pointer_width = "64"))]
use std::{fs, process::Command};
fn source(body: &str) -> String {
    format!(
        "define class Scale as pub static fnc apply::(int factor, int offset)(int value) -> int {{ return factor * value + offset; }} end fnc main() -> int {{ {body} }}"
    )
}
#[test]
fn contextual_aot_object_executes_without_runtime_factory() {
    let dir = std::env::temp_dir().join(format!("atto-context-clif-{}", std::process::id()));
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
    let build = |source: &str| {
        fs::write(&src, source).unwrap();
        Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("emit-contextual-object")
            .arg(&src)
            .output()
            .unwrap()
    };
    #[cfg(target_os = "linux")]
    {
        fs::write(&host, include_str!("fixtures/contextual_aot_observer.c")).unwrap();
        let control = dir.join("control.c");
        fs::write(&control, include_str!("fixtures/contextual_aot_control.c")).unwrap();
        for opt in ["-O0", "-O2"] {
            for hook in 0..=5 {
                let link = Command::new("cc")
                    .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-fno-builtin", opt])
                    .args(["-DSTATUS=0", "-DEXPECTED=42", "-DCALLS=1"])
                    .arg(format!("-DCONTROL_HOOK={hook}"))
                    .arg("-Wl,--wrap=malloc,--wrap=calloc,--wrap=realloc,--wrap=aligned_alloc,--wrap=free")
                    .arg(&host)
                    .arg(&control)
                    .arg("-o")
                    .arg(&exe)
                    .output()
                    .unwrap();
                assert!(link.status.success(), "{link:?}");
                let result = Command::new(&exe).output().unwrap();
                assert_eq!(
                    result.status.code(),
                    Some(if hook == 0 { 0 } else { 77 }),
                    "{opt} hook={hook}: {result:?}"
                );
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    fs::write(&host,r#"
#include <stdint.h>
#include <assert.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
int main(void){for(int i=0;i<100;i++){int64_t out=17;int32_t status=oreslang_scalar_entry(0,0,0,0,&out);assert(status==STATUS);assert(out==EXPECTED);}return 0;}
"#).unwrap();
    for (s, status, expected) in [
        (source("return Scale::(5,7).apply(7);"), 0, 42),
        (
            source(
                "let n = 5; const x = Scale::(offset=n+2,factor=n); const y = x; set n <- 9; return y.apply(7);",
            ),
            0,
            42,
        ),
        (
            source("let n = 2; set n <- n+3; return Scale::(n,n+2).apply(7);"),
            0,
            42,
        ),
        (
            source("let flag = true; let n = 6; return Scale::(n,flag == true).apply(7);")
                .replace("int offset", "bool offset")
                .replace("factor * value + offset", "factor * value"),
            0,
            42,
        ),
        (
            source(
                "let n = 9223372036854775807; const x = Scale::(n+1,7); set n <- 5; return Scale::(n,7).apply(7);",
            ),
            1,
            17,
        ),
        (source("return Scale::(offset=7,factor=5).apply(7);"), 0, 42),
        (
            source("const x = Scale::(offset=7,factor=5); const y = x; return y.apply(7);"),
            0,
            42,
        ),
        (
            source("const x = Scale::(2,3); const y = Scale::(5,7); return y.apply(7);"),
            0,
            42,
        ),
        (
            source("const x = Scale::(9223372036854775807 + 1,3); return Scale::(5,7).apply(7);"),
            1,
            17,
        ),
        (
            source("return Scale::(9223372036854775807,7).apply(2);"),
            1,
            17,
        ),
        (
            source("return Scale::(flag=true,factor=6).apply(7);")
                .replace("int offset", "bool flag")
                .replace("factor * value + offset", "factor * value"),
            0,
            42,
        ),
    ] {
        let a = build(&s);
        assert!(a.status.success(), "{s}: {:?}", a);
        assert!(!a.stdout.is_empty());
        assert_eq!(a.stdout, build(&s).stdout);
        fs::write(&obj, a.stdout).unwrap();
        let nm = Command::new("nm").arg("-u").arg(&obj).output().unwrap();
        assert!(nm.status.success());
        let symbols = String::from_utf8(nm.stdout).unwrap();
        assert!(
            !symbols.lines().any(|l| l.contains("malloc")
                || l.contains("calloc")
                || l.contains("realloc")
                || l.contains("aligned_alloc")
                || l.contains("free")
                || l.contains("GC_")
                || l.contains("atto_alloc")),
            "{symbols}"
        );
        for opt in ["-O0", "-O2"] {
            let mut command = Command::new("cc");
            #[cfg(target_os = "linux")]
            command.args([
                "-fno-builtin",
                "-Wl,--wrap=malloc,--wrap=calloc,--wrap=realloc,--wrap=aligned_alloc,--wrap=free",
            ]);
            let link = command
                .args(["-std=c11", "-Wall", "-Wextra", "-Werror", opt])
                .arg(format!("-DSTATUS={status}"))
                .arg(format!("-DEXPECTED={expected}"))
                .arg(&host)
                .arg(&obj)
                .arg("-o")
                .arg(&exe)
                .output()
                .unwrap();
            assert!(link.status.success(), "{:?}", link);
            let result = Command::new(&exe).output().unwrap();
            assert!(result.status.success(), "{s} {opt}: {result:?}");
            #[cfg(target_os = "linux")]
            assert_eq!(
                String::from_utf8(result.stdout).unwrap(),
                format!("CONTEXTUAL_AOT_OBSERVED calls=100000 status={status}\n")
            );
        }
    }
    for s in [
        source("return Scale::(offset=7,offset=5).apply(7);"),
        source("return Scale::(offset=7,5).apply(7);"),
        source("return Scale::(5,true).apply(7);"),
        source("return Scale::(5,7).apply(true);"),
        source("const x = Scale::(5,7); return x;"),
        source("return Scale::(5,7).apply(7); const x = Scale::(5,7);"),
        source("return Scale::(5,7).apply(7);").replace("int factor", "Arena factor"),
        source("return Scale::(5,7).apply(7);")
            .replace("fnc apply", "fnc new")
            .replace(".apply(", ".new("),
        source("return Scale::(5,7).apply(7);").replace("int value", "int factor"),
        source("return Scale::(5,7).apply(7);").replace("factor * value + offset", "self.x"),
        source("return 1 + Scale::(5,7).apply(7);"),
        source("let n = 5; set n <- true; return Scale::(n,7).apply(7);"),
        source("let n = 5; const n = Scale::(5,7); return n.apply(7);"),
        source("const x = Scale::(5,7); let x = 5; return x.apply(7);"),
        source("const x = Scale::(5,7); set x <- 5; return x.apply(7);"),
        source("let n = n; return Scale::(5,7).apply(7);"),
    ] {
        let a = build(&s);
        assert!(!a.status.success() && a.stdout.is_empty(), "{s}: {:?}", a);
    }
}
