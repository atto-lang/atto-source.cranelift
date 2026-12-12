//! Regression: parsed single-main named integer intrinsics must preserve the
//! runtime-argument scalar ABI; linked private helpers retain their own ABI.
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Guest(PathBuf);

impl Guest {
    fn new(source: &str) -> Self {
        use std::io::Write;
        for _ in 0..64 {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "atto-parameterized-int-{}-{id}.atto",
                std::process::id()
            ));
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut file) => {
                    file.write_all(source.as_bytes()).expect("write guest");
                    return Self(path);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create guest: {e}"),
            }
        }
        panic!("could not reserve a unique guest path");
    }

    fn execute(&self, mode: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .arg(mode)
            .arg(&self.0)
            .args(args)
            .output()
            .expect("execute compiler")
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[test]
fn parameterized_integer_intrinsics_keep_runtime_abi() {
    for (op, n, d, expected) in [
        ("rem", "-9223372036854775808", "-1", "0\n"),
        ("rem", "-257", "256", "-1\n"),
        ("mod", "-257", "256", "255\n"),
        ("mod", "-1", "-9223372036854775808", "9223372036854775807\n"),
    ] {
        let g = Guest::new(&format!(
            "pub fnc main(x:int,y:int):int{{return Integer.{op}(x,y);}}"
        ));
        let check = g.execute("check", &[]);
        assert!(check.status.success(), "{check:?}");
        assert!(check.stdout.is_empty() && check.stderr.is_empty());
        let ir = g.execute("ir", &[]);
        assert!(
            ir.status.success() && !ir.stdout.is_empty() && ir.stderr.is_empty(),
            "{ir:?}"
        );
        let result = g.execute("run", &[n, d]);
        assert_eq!(result.status.code(), Some(0), "{result:?}");
        assert_eq!(result.stdout, expected.as_bytes());
        assert!(result.stderr.is_empty());
        let zero = g.execute("run", &[n, "0"]);
        assert_eq!(zero.status.code(), Some(1), "{zero:?}");
        assert!(zero.stdout.is_empty());
        assert!(String::from_utf8_lossy(&zero.stderr).contains("divisor zero"));
        let missing = g.execute("run", &[n]);
        assert!(!missing.status.success());
        assert!(missing.stdout.is_empty());
    }
}

#[test]
fn linked_helpers_do_not_acquire_parameterized_main_abi() {
    let g = Guest::new(
        "fnc helper(int n,int d):int{return Integer.rem(n,d);} pub fnc main(x:int,y:int):int{return helper(x,y);}",
    );
    for mode in ["check", "ir", "run"] {
        let result = g.execute(mode, &[]);
        assert!(!result.status.success(), "{result:?}");
        assert!(result.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("E_LINK_MAIN_ARITY"),
            "{result:?}"
        );
    }
}
