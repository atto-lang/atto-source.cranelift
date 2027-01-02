//! Exact same public scalar sources as JS #404; report-only, no check elision.
#[cfg(all(unix, target_pointer_width = "64"))]
#[test]
fn checked_cfg_and_native_object_agree_on_admitted_arithmetic() {
    use std::{fs, process::Command};
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let dir = std::env::temp_dir().join(format!("atto-cfg-aot-{}", std::process::id()));
    fs::create_dir(&dir).expect("exclusive test directory");
    let _cleanup = Cleanup(dir.clone());
    let src = dir.join("guest.atto");
    let obj = dir.join("guest.o");
    let harness = dir.join("host.c");
    let exe = dir.join("guest");
    let cases = [
        ("40 + 2", Some("CheckedAdd"), 0, 42),
        ("44 - 2", Some("CheckedSubtract"), 0, 42),
        ("6 * 7", Some("CheckedMultiply"), 0, 42),
        (
            "(9223372036854775807 + 1) - 1",
            Some("CheckedAdd"),
            1,
            1234567,
        ),
        ("Integer.div_trunc(84, 2)", None, 0, 42),
        ("Integer.div_trunc(42, 0)", None, 2, 1234567),
    ];
    for (expr, opcode, status, expected) in cases {
        let source = format!("pub fnc main(): int {{ return {expr}; }}\n");
        fs::write(&src, &source).unwrap();
        let baseline = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("emit-object")
            .arg(&src)
            .output()
            .unwrap();
        assert!(
            baseline.status.success() && !baseline.stdout.is_empty() && baseline.stderr.is_empty()
        );
        let cfg = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("--index-cfg-v1")
            .arg(&src)
            .arg("scalar.atto")
            .output()
            .unwrap();
        if let Some(op) = opcode {
            assert!(
                cfg.status.success(),
                "{expr}: {}",
                String::from_utf8_lossy(&cfg.stderr)
            );
            assert!(cfg.stderr.is_empty());
            let report = String::from_utf8(cfg.stdout).unwrap();
            assert!(report.contains(r#""schema":"atto-index-scalar-cfg-v1""#));
            assert!(report.contains(&format!(
                r#""source_sha256":"{}""#,
                orescranelift::sha256::hex_digest(source.as_bytes())
            )));
            assert!(report.contains(&format!(r#""op":"{op}","left":0,"right":1"#)));
        } else {
            // Division runs in the existing ordinary AOT lane; the CFG
            // projection does not yet model it. Never turn omission into proof.
            assert!(!cfg.status.success(), "{expr}: unexpectedly admitted CFG");
            assert!(cfg.stdout.is_empty());
        }
        let artifact = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("emit-object")
            .arg(&src)
            .output()
            .unwrap();
        assert!(
            artifact.status.success(),
            "{expr}: {}",
            String::from_utf8_lossy(&artifact.stderr)
        );
        assert!(!artifact.stdout.is_empty() && artifact.stderr.is_empty());
        assert_eq!(
            baseline.stdout, artifact.stdout,
            "index query altered object bytes for {expr}"
        );
        assert_eq!(fs::read(&src).unwrap(), source.as_bytes());
        fs::write(&obj, artifact.stdout).unwrap();
        fs::write(
            &harness,
            format!(
                r#"#include <stdint.h>
#include <assert.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
int main(void) {{
  int64_t out=1234567;
  int32_t status=oreslang_scalar_entry(0,0,0,0,&out);
  assert(status=={status});
  assert(out=={expected});
  return 0;
}}
"#
            ),
        )
        .unwrap();
        for opt in ["-O0", "-O2"] {
            let link = Command::new("cc")
                .args([
                    "-std=c11",
                    "-Wall",
                    "-Werror",
                    "-fsanitize=undefined",
                    "-fno-sanitize-recover=all",
                    opt,
                ])
                .arg(&harness)
                .arg(&obj)
                .arg("-o")
                .arg(&exe)
                .output()
                .unwrap();
            assert!(
                link.status.success(),
                "{expr} {opt}: {}",
                String::from_utf8_lossy(&link.stderr)
            );
            let guest = Command::new(&exe).output().unwrap();
            assert!(
                guest.status.success(),
                "{expr} {opt}: {}",
                String::from_utf8_lossy(&guest.stderr)
            );
            assert!(guest.stdout.is_empty() && guest.stderr.is_empty());
        }
    }
    println!("CFG_AOT_SCALAR cases=6 native_executions=12 object_byte_equivalence=6");
}

// This is the existing scalar object ABI, not the linked-function CFG
// profile. Parameterized entry points are deliberately outside CFG v1.
#[cfg(all(unix, target_pointer_width = "64"))]
#[test]
fn native_object_boundary_matrix_matches_independent_checked_i64_oracle() {
    use std::{fmt::Write, fs, process::Command};

    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn c_i64(n: i64) -> String {
        if n == i64::MIN {
            "INT64_MIN".into()
        } else if n < 0 {
            format!("(-INT64_C({}))", -n)
        } else {
            format!("INT64_C({n})")
        }
    }

    let dir = std::env::temp_dir().join(format!("atto-native-boundary-{}", std::process::id()));
    fs::create_dir(&dir).expect("exclusive test directory");
    let _cleanup = Cleanup(dir.clone());
    let src = dir.join("guest.atto");
    let obj = dir.join("guest.o");
    let harness = dir.join("host.c");
    let exe = dir.join("guest");
    let points = [
        i64::MIN,
        i64::MIN + 1,
        -2,
        -1,
        0,
        1,
        2,
        i64::MAX - 1,
        i64::MAX,
    ];
    let mut counts = [0usize; 3];
    for op in ["+", "-", "*", "/"] {
        // Runtime arguments prevent constant-folding the boundary cases.
        let value = if op == "/" {
            "Integer.div_trunc(a, b)".to_owned()
        } else {
            format!("a {op} b")
        };
        let source = format!("pub fnc main(int a, int b): int {{ return {value}; }}\n");
        fs::write(&src, &source).unwrap();
        let artifact = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("emit-object")
            .arg(&src)
            .output()
            .unwrap();
        assert!(
            artifact.status.success(),
            "{op}: {}",
            String::from_utf8_lossy(&artifact.stderr)
        );
        assert!(!artifact.stdout.is_empty() && artifact.stderr.is_empty());
        fs::write(&obj, artifact.stdout).unwrap();

        let mut c = String::from(
            "#include <stdint.h>\n#include <assert.h>\n\
             extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\n\
             struct row { int64_t a,b,out; int32_t status; };\n\
             static const struct row rows[] = {\n",
        );
        for a in points {
            for b in points {
                let result = match op {
                    "+" => a.checked_add(b),
                    "-" => a.checked_sub(b),
                    "*" => a.checked_mul(b),
                    "/" => a.checked_div(b),
                    _ => unreachable!(),
                };
                let (status, expected) = match result {
                    Some(value) => (0, value),
                    None if op == "/" && b == 0 => (2, 1234567),
                    None => (1, 1234567),
                };
                counts[status] += 1;
                writeln!(
                    c,
                    "{{ {}, {}, {}, {} }},",
                    c_i64(a),
                    c_i64(b),
                    c_i64(expected),
                    status
                )
                .unwrap();
            }
        }
        c.push_str(
            "};\nint main(void) {\n\
             for (unsigned i=0; i<sizeof(rows)/sizeof(rows[0]); ++i) {\n\
               int64_t out=1234567;\n\
               int32_t status=oreslang_scalar_entry(rows[i].a,rows[i].b,0,0,&out);\n\
               assert(status==rows[i].status);\n\
               assert(out==rows[i].out);\n\
             }\nreturn 0;\n}\n",
        );
        fs::write(&harness, c).unwrap();
        // These optimization switches apply to the C caller/link step,
        // not to the already-emitted Cranelift object.
        for opt in ["-O0", "-O2"] {
            let link = Command::new("cc")
                .args([
                    "-std=c11",
                    "-Wall",
                    "-Werror",
                    "-fsanitize=undefined",
                    "-fno-sanitize-recover=all",
                    opt,
                ])
                .arg(&harness)
                .arg(&obj)
                .arg("-o")
                .arg(&exe)
                .output()
                .unwrap();
            assert!(
                link.status.success(),
                "{op} {opt}: {}",
                String::from_utf8_lossy(&link.stderr)
            );
            let guest = Command::new(&exe).output().unwrap();
            assert!(
                guest.status.success(),
                "{op} {opt}: {}",
                String::from_utf8_lossy(&guest.stderr)
            );
            assert!(guest.stdout.is_empty() && guest.stderr.is_empty());
        }
    }
    assert_eq!(counts, [240, 75, 9]);
    println!("CFG_AOT_BOUNDARY_MATRIX cases=324 guest_calls=648 success=240 overflow=75 zero=9");
}
