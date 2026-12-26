#![cfg(target_os = "linux")]
use std::{fs, process::Command};

const SOURCE: &str = "define struct Payload { int left; int right; } with { constructor(int left, int right) { self.left = left; self.right = right; } } pub fnc main(): int { let Storage<Payload> s = alloc! Payload; let mut RawPointer<Payload> p = RawPointer.empty<Payload>(); new Payload(11,1) at s; ref! p to s; val a = (deref! p).left; unref! p; destroy! s; new Payload(20,11) at s; ref! p to s; val b = (deref! p).left; val c = (deref! p).right; unref! p; destroy! s; free! s; return a + b + c; }";

#[test]
fn native_reconstruction_preserves_storage_lifetime() {
    let dir = std::env::temp_dir().join(format!("atto-placement-reuse-{}", std::process::id()));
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
    let compile = |source: &str| {
        fs::write(&src, source).unwrap();
        Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("emit-object")
            .arg(&src)
            .output()
            .unwrap()
    };
    let output = compile(SOURCE);
    assert!(output.status.success(), "{:?}", output);
    assert!(!output.stdout.is_empty());
    assert_eq!(output.stdout, compile(SOURCE).stdout);
    fs::write(&obj, output.stdout).unwrap();
    let symbols = Command::new("nm").arg("-u").arg(&obj).output().unwrap();
    assert!(symbols.status.success());
    assert!(symbols.stdout.is_empty(), "{:?}", symbols);
    fs::write(
        &host,
        r#"
#include <stdint.h>
#include <assert.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
int main(void) {
    for (int i=0;i<10000;i++) {
        int64_t out=-1;
        assert(oreslang_scalar_entry(0,0,0,0,&out)==0);
        assert(out==42);
    }
    return 0;
}
"#,
    )
    .unwrap();
    for opt in ["-O0", "-O2"] {
        let link = Command::new("cc")
            .args(["-std=c11", "-Wall", "-Wextra", "-Werror", opt])
            .arg(&host)
            .arg(&obj)
            .arg("-o")
            .arg(&exe)
            .output()
            .unwrap();
        assert!(link.status.success(), "{:?}", link);
        assert!(Command::new(&exe).status().unwrap().success());
        println!("CRANELIFT_PLACEMENT_RECONSTRUCTION_NATIVE_PASS {opt} 10000");
    }
    for (from, to) in [
        ("self.left = left; self.right = right;", "self.left = left;"),
        (
            "self.left = left; self.right = right;",
            "self.left = left; self.left = right;",
        ),
        ("new Payload(20,11)", "new Payload(20)"),
        ("new Payload(20,11)", "new Payload(true,11)"),
        (
            "unref! p; destroy! s; new Payload(20,11)",
            "destroy! s; new Payload(20,11)",
        ),
        ("destroy! s; new Payload(20,11)", "new Payload(20,11)"),
        (
            "destroy! s; new Payload(20,11)",
            "destroy! s; free! s; new Payload(20,11)",
        ),
        (
            "new Payload(20,11) at s; ref! p to s;",
            "new Payload(20,11) at s;",
        ),
        ("unref! p; destroy! s; free! s;", "unref! p; free! s;"),
        (
            "unref! p; destroy! s; free! s;",
            "unref! p; destroy! s; destroy! s; free! s;",
        ),
        (
            "destroy! s; new Payload(20,11)",
            "destroy! s; ref! p to s; new Payload(20,11)",
        ),
    ] {
        let bad = SOURCE.replace(from, to);
        assert_ne!(bad, SOURCE);
        let output = compile(&bad);
        assert_eq!(output.status.code(), Some(1), "{bad}: {:?}", output);
        assert!(output.stdout.is_empty(), "{bad}");
    }
    println!("CRANELIFT_PLACEMENT_RECONSTRUCTION_NEGATIVE_PASS count=11");
}
