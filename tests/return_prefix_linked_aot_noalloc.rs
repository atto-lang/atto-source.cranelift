//! Linked object AOT qualification for the bounded scalar entry prefix profile.
//! No JIT execution or allocator/runtime symbols in the generated guest object.
//! Does not certify the compiler process, C runtime, or arbitrary Atto programs.
#![cfg(target_os = "linux")]
use std::{fs, process::Command};
#[test]
fn scalar_prefix_objects_link_and_execute_without_guest_runtime_dependencies() {
    let dir = std::env::temp_dir().join(format!("atto-prefix-aot-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(dir.clone());
    let src = dir.join("case.atto");
    let obj = dir.join("case.o");
    let c = dir.join("host.c");
    let exe = dir.join("guest");
    fs::write(
        &c,
        r#"
#include <stdint.h>
#include <assert.h>
#include <stddef.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
static unsigned allocations;
void *__real_malloc(size_t); void *__real_calloc(size_t,size_t);
void *__real_realloc(void*,size_t); void __real_free(void*);
void *__wrap_malloc(size_t n){++allocations;return __real_malloc(n);}
void *__wrap_calloc(size_t a,size_t b){++allocations;return __real_calloc(a,b);}
void *__wrap_realloc(void *p,size_t n){++allocations;return __real_realloc(p,n);}
void __wrap_free(void *p){++allocations;__real_free(p);}
int main(void){
  for(int64_t i=0;i<1000;i++){
    int64_t out=-1;
    assert(oreslang_scalar_entry(i,0,0,0,&out)==0 && out==i+2);
  }
  int64_t out=123;
  assert(oreslang_scalar_entry(INT64_MAX,0,0,0,&out)==1 && out==123);
  assert(allocations==0);
}
"#,
    )
    .unwrap();
    let bin = env!("CARGO_BIN_EXE_orescranelift");
    let mut n = 0;
    for intro in ["", "fnc ", "routine "] {
        for header in ["int <-", "int •", "<int>", "<int> <-", "<int> •"] {
            fs::write(
                &src,
                format!("{intro}{header} main(int x) {{ return x+2; }}"),
            )
            .unwrap();
            let emitted = Command::new(bin)
                .arg("emit-object")
                .arg(&src)
                .output()
                .unwrap();
            assert!(
                emitted.status.success(),
                "{intro}{header}: {}",
                String::from_utf8_lossy(&emitted.stderr)
            );
            fs::write(&obj, emitted.stdout).unwrap();
            let nm = Command::new("nm").arg("-u").arg(&obj).output().unwrap();
            assert!(nm.status.success());
            assert!(
                nm.stdout.is_empty(),
                "guest external dependency: {}",
                String::from_utf8_lossy(&nm.stdout)
            );
            let link = Command::new("cc")
                .args([
                    "-std=c11",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    "-Wl,--wrap=malloc",
                    "-Wl,--wrap=calloc",
                    "-Wl,--wrap=realloc",
                    "-Wl,--wrap=free",
                ])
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
            assert!(Command::new(&exe).status().unwrap().success());
            n += 1;
        }
    }
    let mut negative = 0;
    for h in [
        "<int> <- •",
        "<int> • <-",
        "int < -",
        "<int> *",
        "<int> <- <-",
        "<int> • •",
    ] {
        fs::write(&src, format!("fnc {h} main(int x) {{return x+2;}}")).unwrap();
        let bad = Command::new(bin)
            .arg("emit-object")
            .arg(&src)
            .output()
            .unwrap();
        assert_eq!(bad.status.code(), Some(1));
        assert!(bad.stdout.is_empty());
        negative += 1;
    }
    println!(
        "PREFIX_LINKED_AOT={n} GUEST_CALLS={} OVERFLOW_CONTROLS={n} REJECT_NO_OBJECT={negative}",
        n * 1000
    );
}
