//! Linux object-AOT differential for closed scalar aggregate bindings.
//! The linker harness observes guest results; it is not a general noalloc proof.
#[cfg(target_os = "linux")]
#[test]
fn aggregate_objects_are_memory_independent_and_execute() {
    use std::{fs, process::Command};
    let dir = std::env::temp_dir().join(format!("atto-aggregate-aot-{}", std::process::id()));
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
    let c = dir.join("harness.c");
    let exe = dir.join("guest");
    // Compile the test-only shared-contract preflight before compiling guests.
    // This has no effect on release target eligibility.
    let guard = dir.join("elf-guard");
    let guard_source =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/hosted_elf_object.c");
    let build_guard = Command::new("cc")
        .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-pedantic"])
        .arg(&guard_source)
        .arg("-o")
        .arg(&guard)
        .output()
        .unwrap();
    assert!(
        build_guard.status.success(),
        "{}",
        String::from_utf8_lossy(&build_guard.stderr)
    );
    // Calibrate the linker interception, not just the wrapper bodies.
    // A separate translation unit has unresolved ordinary allocation calls.
    let calibration_src = dir.join("calibration.c");
    let calibration_obj = dir.join("calibration.o");
    fs::write(
        &calibration_src,
        r#"
#include <stdlib.h>
#include <assert.h>
void atto_calibrate_allocations(void) {
  void *p = malloc(16); assert(p);
  p = realloc(p,32); assert(p); free(p);
  p = calloc(2,8); assert(p); free(p);
  p = aligned_alloc(16,32); assert(p); free(p);
}
"#,
    )
    .unwrap();
    let calibration = Command::new("cc")
        .args([
            "-std=c11",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-fno-builtin",
            "-c",
        ])
        .arg(&calibration_src)
        .arg("-o")
        .arg(&calibration_obj)
        .output()
        .unwrap();
    assert!(
        calibration.status.success(),
        "{}",
        String::from_utf8_lossy(&calibration.stderr)
    );
    fs::write(&c, r#"
#include <stdint.h>
#include <stdlib.h>
#include <assert.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
extern void atto_calibrate_allocations(void);
static unsigned allocations, frees;
static int counting;
void *__real_malloc(size_t);
void *__real_calloc(size_t,size_t);
void *__real_realloc(void *,size_t);
void *__real_aligned_alloc(size_t,size_t);
void __real_free(void *);
void *__wrap_malloc(size_t n) { if (counting) ++allocations; return __real_malloc(n); }
void *__wrap_calloc(size_t n,size_t s) { if (counting) ++allocations; return __real_calloc(n,s); }
void *__wrap_realloc(void *p,size_t n) { if (counting) ++allocations; return __real_realloc(p,n); }
void *__wrap_aligned_alloc(size_t a,size_t n) { if (counting) ++allocations; return __real_aligned_alloc(a,n); }
void __wrap_free(void *p) { if (counting) ++frees; __real_free(p); }
int main(int argc, char **argv) {
  assert(argc == 3);
  int64_t expected = strtoll(argv[1], 0, 10);
  int input_dependent = atoi(argv[2]);
  assert(input_dependent == 0 || input_dependent == 1);
  counting = 1;
  atto_calibrate_allocations();
  counting = 0;
  assert(allocations==4 && frees==3);
  allocations = frees = 0;
  counting = 1;
  for (unsigned i=0; i<1024; ++i) {
    int64_t out = INT64_MIN;
    int64_t input = ((int64_t)((i*73u)%1024u)) - 512;
    assert(oreslang_scalar_entry(input,0,0,0,&out)==0);
    assert(out == expected + (input_dependent ? input : 0));
  }
  counting = 0;
  if (allocations != 0 || frees != 0) return 77;
  return 0;
}
"#).unwrap();
    let wrap_flags = [
        "-std=c11",
        "-Wall",
        "-Wextra",
        "-Werror",
        "-Wl,--wrap=malloc",
        "-Wl,--wrap=calloc",
        "-Wl,--wrap=realloc",
        "-Wl,--wrap=aligned_alloc",
        "-Wl,--wrap=free",
    ];
    // One independent synthetic control per wrapped API, plus a clean
    // positive control. Allocation controls deliberately do not free:
    // otherwise a working free wrapper could conceal a broken allocator
    // wrapper. These short-lived control processes are not guest evidence.
    let allocating = dir.join("allocating.c");
    let allocating_exe = dir.join("allocating");
    fs::write(
        &allocating,
        r#"
#include <stdint.h>
#include <stdlib.h>
int32_t oreslang_scalar_entry(int64_t a,int64_t b,int64_t c,int64_t d,int64_t *out) {
    (void)a; (void)b; (void)c; (void)d;
#if CONTROL == 1
    if (!malloc(8)) return 1;
#elif CONTROL == 2
    if (!calloc(2, 4)) return 1;
#elif CONTROL == 3
    if (!realloc(NULL, 8)) return 1;
#elif CONTROL == 4
    if (!aligned_alloc(16, 16)) return 1;
#elif CONTROL == 5
    free(NULL);
#endif
    *out = 42;
    return 0;
}
"#,
    )
    .unwrap();
    for opt in ["-O0", "-O2"] {
        for (mode, expected_status) in [(0, 0), (1, 77), (2, 77), (3, 77), (4, 77), (5, 77)] {
            let control = Command::new("cc")
                .args(wrap_flags)
                .args([opt, "-fno-builtin"])
                .arg(format!("-DCONTROL={mode}"))
                .arg(&c)
                .arg(&calibration_obj)
                .arg(&allocating)
                .arg("-o")
                .arg(&allocating_exe)
                .output()
                .unwrap();
            assert!(
                control.status.success(),
                "{opt} control {mode}: {}",
                String::from_utf8_lossy(&control.stderr)
            );
            assert_eq!(
                Command::new(&allocating_exe)
                    .args(["42", "0"])
                    .status()
                    .unwrap()
                    .code(),
                Some(expected_status),
                "{opt} allocation observer control {mode}"
            );
        }
    }
    // Constant-only projection plus parameter-dependent controls, all
    // compiled to native object code and executed without a JIT.
    let mut guests = 0;
    for (body, expected, input_dependent) in [
        ("const r={:};return 42;", "42", false),
        ("const Record r={:};return 42;", "42", false),
        (
            "const a=40;const b=2;const r={:,a,b};return r.a+r.b;",
            "42",
            false,
        ),
        (
            "const a=40;const b=2;const r={:,:a,:b};return r.a+r.b;",
            "42",
            false,
        ),
        (
            "const a=40;const b=2;const r={:,a,:b,};return r.a+r.b;",
            "42",
            false,
        ),
        ("const a=40;const r={:,a,b:2};return r.a+r.b;", "42", false),
        ("const a=-7;const r={:,a};return r.a+49;", "42", false),
        (
            "const Record<infer R> a={:};const Record<R> b={};return 42;",
            "42",
            false,
        ),
        (
            "const a=42;const Record<infer R> r={:,a};const Record<R> s=(a=42);return s.a;",
            "42",
            false,
        ),
        (
            "const a=40;const b=2;const r={:a,:b};return r.a+r.b;",
            "42",
            false,
        ),
        (
            "const a=40;const b=2;const r=(:,a,b);return r.a+r.b;",
            "42",
            false,
        ),
        ("const a=42;const r=(:a);return r.a;", "42", false),
        ("const a=42;const Record r={:a};return r.a;", "42", false),
        (
            "const a=42;const Record<infer R> r=(:,a);const Record<R> s=(a=42);return s.a;",
            "42",
            false,
        ),
        ("const r=(:);return 42;", "42", false),
        (
            "const Record r=(a=10);const Tuple t=(true,12);const struct s={a:20};return r.a+t[1]+s.a;",
            "42",
            false,
        ),
        (
            "const Record<infer R> r=(a=-1);const Record<R> s=(a=43);return r.a+s.a;",
            "42",
            false,
        ),
        (
            "const Record<infer R> r=(a=1,b=true);const Record<R> s=(b=false,a=11);const Tuple<infer T> t=(true,2);const Tuple<T> t2=(false,14);const struct<infer S> x={a:3};const struct<S> x2={a:23};return s.a+t2[1]+x2.a;",
            "48",
            false,
        ),
        ("const r=(a:40,b:2);return r.a+r.b+input;", "42", true),
        ("const r=(:,a=40,b=2);return r.a+r.b+input;", "42", true),
        (
            "const a=40;const b=2;const r=(:,a,b);return r.a+r.b+input;",
            "42",
            true,
        ),
        (
            "const a=40;const b=2;const r=(:, :b,:a);return r.a+r.b+input;",
            "42",
            true,
        ),
        (
            "const r=(:,c:3,a:1,b:2);return r.a+10*r.b+100*r.c+input;",
            "321",
            true,
        ),
        (
            "const r=(b=2,c:3,a=1);return r.a+10*r.b+100*r.c+input;",
            "321",
            true,
        ),
        (
            "const Record<infer R> r=(:);const Record<R> s=(:);return 17+input;",
            "17",
            true,
        ),
    ] {
        let params = if input_dependent { "int input" } else { "" };
        fs::write(&src, format!("pub fnc main({params}):int {{ {body} }}")).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("emit-object")
            .arg(&src)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{body}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stderr.is_empty());
        fs::write(&obj, &output.stdout).unwrap();
        let identity = Command::new(&guard)
            .arg(std::env::consts::ARCH)
            .arg(&obj)
            .output()
            .unwrap();
        assert!(
            identity.status.success(),
            "{}",
            String::from_utf8_lossy(&identity.stderr)
        );
        // A valid object must not be accepted as a different machine or
        // when the section-table offset has been replaced by UINT_MAX.
        let other = if std::env::consts::ARCH == "x86_64" {
            "aarch64"
        } else {
            "x86_64"
        };
        assert_eq!(
            Command::new(&guard)
                .arg(other)
                .arg(&obj)
                .status()
                .unwrap()
                .code(),
            Some(1)
        );
        let mut malformed = output.stdout;
        let (offset, size) = if malformed[4] == 2 { (40, 8) } else { (32, 4) };
        malformed[offset..offset + size].fill(255);
        let bad_obj = dir.join("malformed.o");
        fs::write(&bad_obj, malformed).unwrap();
        assert_eq!(
            Command::new(&guard)
                .arg(std::env::consts::ARCH)
                .arg(&bad_obj)
                .status()
                .unwrap()
                .code(),
            Some(1)
        );
        let symbols = Command::new("nm").arg("-u").arg(&obj).output().unwrap();
        assert!(symbols.status.success());
        assert!(
            symbols.stdout.is_empty(),
            "unexpected external symbol: {}",
            String::from_utf8_lossy(&symbols.stdout)
        );
        let link = Command::new("cc")
            .args(wrap_flags)
            .arg(&c)
            .arg(&calibration_obj)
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
        assert!(
            Command::new(&exe)
                .arg(expected)
                .arg(if input_dependent { "1" } else { "0" })
                .status()
                .unwrap()
                .success()
        );
        guests += 1;
    }
    assert_eq!(guests, 25);
    println!(
        "CRANELIFT_AGGREGATE_REENTRY_PASS guests={guests} invocations={} allocation_controls=12",
        guests * 1024
    );
    for (source, diagnostic) in [
        (
            "pub fnc main():int { const r={:,}; return 0; }",
            "E_LITERAL_KIND",
        ),
        (
            "pub fnc main():int { const r={:,42}; return 0; }",
            "expected identifier",
        ),
        (
            "pub fnc main():int { const r={:,missing}; return 0; }",
            "E_RECORD_CAPTURE",
        ),
        (
            "pub fnc main():int { const a=42;const r={:,a,:a}; return 0; }",
            "E_DUPLICATE_FIELD",
        ),
        (
            "pub fnc main():int { const Record<infer R> r={:};const Record<R> s={a:1}; return 0; }",
            "E_TYPE_MISMATCH",
        ),
        (
            "pub fnc main():int { val a=42;const r=(:,a); return 0; }",
            "E_RECORD_CAPTURE",
        ),
        (
            "pub fnc main():int { const a=42;const r={:a,a:1}; return 0; }",
            "E_DUPLICATE_FIELD",
        ),
        (
            "pub fnc main():int { const Record<infer R> r=(a=1); const Record<R> s=(a=true); return 0; }",
            "E_TYPE_MISMATCH",
        ),
        (
            "pub fnc main():int { const r=(:,a:1,a=2); return 0; }",
            "E_DUPLICATE_FIELD",
        ),
        (
            "pub fnc main(int input):int { const r=(:,input); return 0; }",
            "E_RECORD_CAPTURE",
        ),
        (
            "pub fnc main():int { const r=(:,missing); return 0; }",
            "E_RECORD_CAPTURE",
        ),
    ] {
        fs::write(&src, source).unwrap();
        let bad = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("emit-object")
            .arg(&src)
            .output()
            .unwrap();
        assert_eq!(bad.status.code(), Some(1));
        assert!(bad.stdout.is_empty(), "{source}");
        assert!(
            String::from_utf8_lossy(&bad.stderr).contains(diagnostic),
            "{source}: {:?}",
            bad
        );
    }
}
