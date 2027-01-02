//! `--pthreads=N` changes how the compiler works, never what it makes.
use std::path::Path;
use std::process::{Command, Output};

fn compiler(arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .args(arguments)
        .output()
        .unwrap()
}

/// Many functions, so that several threads have work.
fn program() -> String {
    let mut source = String::from("fnc f0(int a): int { return a + 1; }\n");
    for index in 1..40 {
        let before = index - 1;
        source += &format!(
            "fnc f{index}(int a): int {{ if a > {index} {{ return f{before}(a - 1); }} return f{before}(a) + {index}; }}\n"
        );
    }
    source + "pub fnc main(): int { return f39(3); }\n"
}

#[test]
fn every_count_gives_the_same_object() {
    let dir = std::env::temp_dir().join(format!("atto-pthreads-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("program.atto");
    std::fs::write(&path, program()).unwrap();
    let path = path.to_str().unwrap();
    let mut made = 0;
    for mode in [
        "emit-hosted-nominal-object-v1",
        "emit-fuzz-nominal-object-v1",
    ] {
        let plain = compiler(&[mode, path]);
        assert!(plain.status.success(), "{plain:?}");
        assert!(plain.stdout.len() > 1000);
        for threads in [1, 2, 4, 5, 256] {
            let option = format!("--pthreads={threads}");
            for arguments in [[&option, mode, path], [mode, path, &option]] {
                let same = compiler(&arguments);
                assert!(same.status.success(), "{same:?}");
                assert!(same.stdout == plain.stdout, "{mode} {threads}");
                made += 1;
            }
        }
    }
    assert_eq!(made, 20);
    std::fs::remove_dir_all(Path::new(path).parent().unwrap()).unwrap();
}

#[test]
fn a_bad_count_stops_the_compiler() {
    for option in [
        "--pthreads",
        "--pthreads=",
        "--pthreads=0",
        "--pthreads=257",
        "--pthreads=four",
    ] {
        let refused = compiler(&[option, "check", "missing.atto"]);
        assert_eq!(refused.status.code(), Some(2), "{option}");
        assert!(refused.stdout.is_empty());
        let message = String::from_utf8(refused.stderr).unwrap();
        assert!(
            message.contains("E_PTHREADS: expected --pthreads=N"),
            "{message}"
        );
    }
}
