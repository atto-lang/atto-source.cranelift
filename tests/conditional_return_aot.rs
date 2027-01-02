//! Real AOT guest objects, independent first-terminal-index oracle.
#[cfg(all(unix, target_pointer_width = "64"))]
#[test]
fn conditional_aot_terminal_value_fault_and_atomic_output() {
    use std::{fs, process::Command};
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let dir = std::env::temp_dir().join(format!("atto-cond-aot-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let _cleanup = Cleanup(dir.clone());
    let src = dir.join("guest.atto");
    let obj = dir.join("guest.o");
    let c = dir.join("harness.c");
    let exe = dir.join("guest");
    // Each tuple contains source, expected status, expected output.
    // Faults leave the sentinel untouched, not an arbitrary return value.
    let mut cases = vec![
        ("^? 0; ^? -42; return 7;".to_owned(), 0, -42i64),
        (
            "return?=[1,42] false ? 7 : 42; ^? Integer.div_trunc(1, 0); return 7;".to_owned(),
            0,
            42,
        ),
        (
            "^?=0 0; ^? Integer.div_trunc(1, 0); return 7;".to_owned(),
            0,
            0,
        ),
        (
            "^? false ? Integer.div_trunc(1, 0) : 42; return 7;".to_owned(),
            0,
            42,
        ),
        ("^? Integer.div_trunc(1, 0); return 42;".to_owned(), 2, 0),
        ("^? 9223372036854775807+1; return 42;".to_owned(), 1, 0),
        ("^? 0; return Integer.div_trunc(1, 0);".to_owned(), 2, 0),
        (
            "^?=[-9223372036854775808,42] -9223372036854775808; return 1;".to_owned(),
            0,
            i64::MIN,
        ),
    ];
    // Exercise every first-terminal position and the all-rejected path at
    // the actual 16-gate parser limit. Later fault operands must not run.
    for terminal in 0..=16 {
        let mut body = String::new();
        for i in 0..16 {
            body.push_str(if i < terminal {
                "^? 0; "
            } else if i == terminal {
                "^? 42; "
            } else {
                "^? Integer.div_trunc(1, 0); "
            });
        }
        body.push_str("return 7;");
        cases.push((body, 0, if terminal == 16 { 7 } else { 42 }));
    }
    cases.extend([
        (
            "val a=42; ^? a; ^? Integer.div_trunc(1, 0); return 7;".to_owned(),
            0,
            42,
        ),
        ("val a=7; const b=35; ^? a-7; return a+b;".to_owned(), 0, 42),
        (
            "val a=7; val b=a+35; return?=[0,42] a-7; return b;".to_owned(),
            0,
            0,
        ),
        (
            "val a=7; val b=a+35; return?=[1,42] a; ^? b; return a;".to_owned(),
            0,
            42,
        ),
        (
            "val a=7; ^? a-7; return Integer.div_trunc(1, 0);".to_owned(),
            2,
            0,
        ),
    ]);
    for (index, (body, status, value)) in cases.iter().enumerate() {
        fs::write(&src, format!("pub fnc main(): int {{ {body} }}")).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("emit-object")
            .arg(&src)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{body}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stderr.is_empty() && !out.stdout.is_empty());
        fs::write(&obj, &out.stdout).unwrap();
        fs::write(
            &c,
            format!(
                r#"#include <stdint.h>
#include <assert.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
int main(void) {{
  int64_t value=1234567;
  int32_t status=oreslang_scalar_entry(0,0,0,0,&value);
  assert(status=={status});
  assert((uint64_t)value==UINT64_C({bits}));
  return 0;
}}
"#,
                bits = if *status == 0 { *value as u64 } else { 1234567 }
            ),
        )
        .unwrap();
        for opt in ["-O0", "-O2"] {
            let link = Command::new("cc")
                .args([
                    "-std=c11",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    "-fsanitize=undefined",
                    "-fno-sanitize-recover=all",
                    opt,
                ])
                .arg(&c)
                .arg(&obj)
                .arg("-o")
                .arg(&exe)
                .output()
                .unwrap();
            assert!(
                link.status.success(),
                "{index} {opt}: {}",
                String::from_utf8_lossy(&link.stderr)
            );
            let guest = Command::new(&exe).output().unwrap();
            assert!(
                guest.status.success(),
                "{index} {opt} {body}: {}",
                String::from_utf8_lossy(&guest.stderr)
            );
            assert!(guest.stdout.is_empty() && guest.stderr.is_empty());
        }
    }
    assert_eq!(cases.len(), 30);
    println!("CONDITIONAL_AOT cases=30 native_executions=60");
}
