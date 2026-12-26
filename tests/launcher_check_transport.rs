use std::{
    fs,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn exact_forwarded_check_uses_portable_admission() {
    let root = std::env::temp_dir().join(format!(
        "atto-clif-check-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap()
    };
    let cases = [
        ("valid.atto", "pub fnc main(): int { return 42; }", 0),
        (
            "unknown.atto",
            "pub fnc main(): int { return missing_symbol; }",
            1,
        ),
        ("invalid.atto", "pub fnc main(): int { return true; }", 2),
        ("module.atto", "define module Billing as end", 2),
    ];
    for (name, source, expected) in cases {
        fs::write(root.join(name), source).unwrap();
        let portable = run(&["--diagnostic-format=jsonl", "--check", name]);
        let forwarded = run(&["--permission-check=runtime", "--check", name]);
        assert_eq!(portable.status.code(), Some(expected), "{portable:?}");
        assert_eq!(forwarded.status.code(), Some(expected), "{forwarded:?}");
        assert_eq!(portable.stdout, forwarded.stdout);
        assert_eq!(portable.stderr, forwarded.stderr);
    }
    for args in [
        vec!["--permission-check=runtime", "--check", "missing.atto"],
        vec![
            "--permission-check=runtime",
            "--check",
            "valid.atto",
            "--out=out",
        ],
        vec![
            "--permission-check=runtime",
            "--allow-all",
            "--check",
            "valid.atto",
        ],
        vec!["--permission-check=runtime", "run", "valid.atto"],
    ] {
        assert_eq!(run(&args).status.code(), Some(2), "{args:?}");
    }
    assert_eq!(fs::read_dir(&root).unwrap().count(), cases.len());
}
