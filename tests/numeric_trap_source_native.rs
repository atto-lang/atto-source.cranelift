//! Native execution of the bounded numeric trap source entry.
use std::io::Write;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn guest(mode: &str, source: &str, args: &[&str]) -> Output {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("atto-trap-{}-{id}.atto", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path).unwrap();
    file.write_all(source.as_bytes()).unwrap();
    drop(file);
    let output = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg(mode).arg(&path).args(args).output().unwrap();
    std::fs::remove_file(path).unwrap();
    output
}

#[test]
fn typed_numeric_trap_publishes_actual_native_result() {
    for spelling in ["trap", "trap!"] {
        let source = format!("pub fnc main(a:int,b:int):Result<int, Error>{{return {spelling} (a/b);}}");
        for (args, expected) in [
            (["7","-3"], "Ok(-2)\n"),
            (["-9223372036854775808","1"], "Ok(-9223372036854775808)\n"),
            (["9223372036854775807","1"], "Ok(9223372036854775807)\n"),
            (["-9223372036854775808","-1"], "Err(65537)\n"),
            (["1","0"], "Err(65538)\n"),
        ] {
            let result = guest("run", &source, &args);
            assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
            assert_eq!(result.stdout, expected.as_bytes());
            assert!(result.stderr.is_empty());
        }
        let check = guest("check", &source, &[]);
        assert!(check.status.success() && check.stdout.is_empty());
        let ir = guest("ir", &source, &[]);
        assert!(ir.status.success() && !ir.stdout.is_empty());
        for mode in ["emit-object", "emit-object-strict", "isolate", "run-traced"] {
            let denied = guest(mode, &source, &[]);
            assert_eq!(denied.status.code(), Some(1));
            assert!(denied.stdout.is_empty());
        }
        for args in [&[][..], &["1"][..], &["1","2","3"][..]] {
            let denied = guest("run", &source, args);
            assert_eq!(denied.status.code(), Some(1));
            assert!(denied.stdout.is_empty());
        }
    }
    let source = "fnc main():Result<int,Error>{^ trap! (9223372036854775807+1);}";
    assert_eq!(guest("run", source, &[]).stdout, b"Err(65537)\n");
}

#[test]
fn unsupported_trap_forms_never_publish_native_artifacts() {
    for source in [
        "fnc main():Result<int,Error>{return trap!(1/0);}",
        "fnc main():Result<int,int>{return trap! (7);}",
        "fnc main():Result<int,Error>{return 7;}",
        "fnc main():Result<int,Error>{return Ok(7);}",
        "fnc main():int{return trap! (7);}",
        "fnc main():Result<int,Error>{return trap! (Integer.pow(2,-1));}",
        "fnc main():Result<int,Error>{return trap! (trap! (7));}",
        "fnc main():Result<int,Error>{return trap! (true);}",
        "fnc main():Result<int,Error>{return trap! (7);} fnc other():int{return 1;}",
        "fnc main():Result<int,Error>{return trap! (seq! (1,2));}",
    ] {
        for mode in ["check","ir","run","emit-object"] {
            let out = guest(mode, source, &[]);
            assert_eq!(out.status.code(), Some(1), "{mode}: {source}");
            assert!(out.stdout.is_empty(), "{mode}: {source}");
            assert!(String::from_utf8_lossy(&out.stderr).starts_with("orescranelift: "));
        }
    }
}
