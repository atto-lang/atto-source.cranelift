#[cfg(all(unix, target_pointer_width = "64"))]
#[test]
fn scalar_alias_aot() {
    use std::{fs, process::Command};
    let dir = std::env::temp_dir().join(format!("atto-denote-aot-{}", std::process::id()));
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
    let c = dir.join("harness.c");
    let exe = dir.join("guest");
    let mut count = 0;
    for (kind, literal, body, expected) in [
        ("int", "42", "return item;", 42i64),
        ("int", "-9223372036854775808", "return item;", i64::MIN),
        ("int", "9223372036854775807", "return item;", i64::MAX),
        ("int", "0", "return item;", 0),
        (
            "bool",
            "true",
            "if item then return -9223372036854775808; fi return 9223372036854775807;",
            i64::MIN,
        ),
        (
            "bool",
            "false",
            "if item then return -9223372036854775808; fi return 9223372036854775807;",
            i64::MAX,
        ),
    ] {
        for decl in [
            format!("denote type LocalScalar = {kind};"),
            format!("denote type BaseScalar = {kind}; denote type LocalScalar = BaseScalar;"),
            format!("denote type LocalScalar = BaseScalar; denote type BaseScalar = {kind};"),
        ] {
            let source = format!(
                "{decl} pub fnc main(): int {{ const LocalScalar item = {literal}; {body} }}"
            );
            fs::write(&src, &source).unwrap();
            let run = |mode| {
                Command::new(env!("CARGO_BIN_EXE_orescranelift"))
                    .arg(mode)
                    .arg(&src)
                    .output()
                    .unwrap()
            };
            let jit = run("run");
            assert!(
                jit.status.success() && jit.stderr.is_empty(),
                "{source}: {jit:?}"
            );
            assert_eq!(
                String::from_utf8(jit.stdout).unwrap(),
                format!("{expected}\n")
            );
            let out = run("emit-object");
            assert!(
                out.status.success() && out.stderr.is_empty() && !out.stdout.is_empty(),
                "{source}: {out:?}"
            );
            fs::write(&obj, out.stdout).unwrap();
            fs::write(&c, format!("#include <stdint.h>\n#include <assert.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void){{int64_t out=123;assert(oreslang_scalar_entry(0,0,0,0,&out)==0);assert((uint64_t)out==UINT64_C({}));return 0;}}", expected as u64)).unwrap();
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
                assert!(link.status.success(), "{source}: {link:?}");
                let guest = Command::new(&exe).output().unwrap();
                assert!(
                    guest.status.success() && guest.stdout.is_empty() && guest.stderr.is_empty(),
                    "{source}: {guest:?}"
                );
                count += 1;
            }
            assert_eq!(fs::read_to_string(&src).unwrap(), source);
        }
    }
    assert_eq!(count, 36);
    println!("ALIAS_AOT linked_executions={count}");
}
