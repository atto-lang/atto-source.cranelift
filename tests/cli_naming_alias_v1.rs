use std::process::{Command, Output};

fn run(binary: &str, args: &[&str]) -> Output {
    Command::new(binary)
        .args(args)
        .output()
        .expect("compiler entry point must execute")
}

#[test]
fn qualified_alias_preserves_scalar_cli_observations() {
    let canonical = env!("CARGO_BIN_EXE_attoc-cranelift");
    let legacy = env!("CARGO_BIN_EXE_orescranelift");
    let fixture = "tests/fixtures/clients-scalar-v1/01-precedence.ores";
    let cases: &[(&[&str], bool)] = &[
        (&[], false),
        (&["--help"], false),
        (&["--version"], false),
        (&["check", fixture], true),
        (&["run", fixture], true),
        (&["ir", fixture], true),
        (&["check"], false),
        (&["check", "missing-compat-fixture.atto"], false),
        (&["--venv-compiler-facts-v1"], true),
        (&["--venv-compiler-facts-v1", "extra"], false),
    ];
    for (args, success) in cases {
        let a = run(canonical, args);
        let b = run(legacy, args);
        assert_eq!(a.status.code(), b.status.code(), "{args:?}");
        assert_eq!(a.status.success(), *success, "{args:?}");
        assert_eq!(a.stdout, b.stdout, "{args:?}");
        assert_eq!(a.stderr, b.stderr, "{args:?}");
        if *args == ["run", fixture] {
            assert_eq!(a.stdout, b"14\n");
        }
    }
}
