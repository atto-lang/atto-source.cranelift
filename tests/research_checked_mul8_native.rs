//! Candidate native guest test for the research strength-reduction obligation.
//! Runs actual compiler-emitted objects, never substitutes host arithmetic for guest execution.
//! The host oracle is Rust checked_mul; C verifies ABI status and untouched output on fault.
#[cfg(all(unix, target_pointer_width = "64"))]
#[test]
fn checked_multiply_by_eight_matches_explicit_doubling_at_boundaries() {
    use std::{fs, process::Command};
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let dir = std::env::temp_dir().join(format!("atto-research-mul8-{}", std::process::id()));
    fs::create_dir(&dir).expect("exclusive test directory");
    let _cleanup = Cleanup(dir.clone());
    let src = dir.join("guest.atto");
    let obj = dir.join("guest.o");
    let host = dir.join("host.c");
    let exe = dir.join("guest");
    fn c_i64(n: i64) -> String {
        if n == i64::MIN {
            "INT64_MIN".into()
        } else if n < 0 {
            format!("(-INT64_C({}))", -n)
        } else {
            format!("INT64_C({n})")
        }
    }
    let lower = i64::MIN / 8;
    let upper = i64::MAX / 8;
    let cases = [
        i64::MIN,
        lower - 1,
        lower,
        lower + 1,
        -1,
        0,
        1,
        upper - 1,
        upper,
        upper + 1,
        i64::MAX,
    ];
    let mut c = String::from(
        "#include <stdint.h>\n#include <assert.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nstruct row { int64_t x,out; int32_t status; };\nstatic const struct row rows[] = {\n",
    );
    for x in cases {
        let (status, out) = match x.checked_mul(8) {
            Some(n) => (0, n),
            None => (1, 1234567),
        };
        c.push_str(&format!("{{{}, {}, {}}},\n", c_i64(x), c_i64(out), status));
    }
    c.push_str("};\nint main(void) { for (unsigned i=0; i<sizeof(rows)/sizeof(rows[0]); ++i) { int64_t out=1234567; int32_t status=oreslang_scalar_entry(rows[i].x,0,0,0,&out); assert(status==rows[i].status); assert(out==rows[i].out); } return 0; }\n");
    fs::write(&host, c).unwrap();
    for expr in ["a * 8", "((a+a)+(a+a))+((a+a)+(a+a))"] {
        fs::write(
            &src,
            format!("pub fnc main(int a): int {{ return {expr}; }}\n"),
        )
        .unwrap();
        let compile = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg("emit-object")
            .arg(&src)
            .output()
            .unwrap();
        assert!(
            compile.status.success() && !compile.stdout.is_empty() && compile.stderr.is_empty(),
            "{expr}: {}",
            String::from_utf8_lossy(&compile.stderr)
        );
        fs::write(&obj, compile.stdout).unwrap();
        for opt in ["-O0", "-O2"] {
            // Optimization is for the host caller, not an unsupported guest optimizer switch.
            let link = Command::new("cc")
                .args([
                    "-std=c11",
                    "-Wall",
                    "-Werror",
                    "-fsanitize=undefined",
                    "-fno-sanitize-recover=all",
                    opt,
                ])
                .arg(&host)
                .arg(&obj)
                .arg("-o")
                .arg(&exe)
                .output()
                .unwrap();
            assert!(
                link.status.success(),
                "{expr}: {}",
                String::from_utf8_lossy(&link.stderr)
            );
            let run = Command::new(&exe).output().unwrap();
            assert!(
                run.status.success() && run.stderr.is_empty() && run.stdout.is_empty(),
                "{expr}: {}",
                String::from_utf8_lossy(&run.stderr)
            );
        }
    }
}
