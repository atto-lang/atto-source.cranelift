use std::{
    fs,
    io::Write,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
fn invoke(mode: &str, body: &str) -> Output {
    let path = std::env::temp_dir().join(format!(
        "atto-cond-native-{}-{}.atto",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
        .unwrap();
    write!(file, "pub fnc main(): int {{ {body} }}").unwrap();
    drop(file);
    let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg(mode)
        .arg(&path)
        .output()
        .unwrap();
    fs::remove_file(path).unwrap();
    out
}
#[test]
fn real_native_conditional_return() {
    for (body, expected) in [
        ("return true ? 42 : 7;", 42),
        ("return? true ? 42 : 0; return 7;", 42),
        ("^? false ? 99 : 0; return 42;", 42),
        ("return?=[42,99] true ? 42 : 0; return 7;", 42),
        ("^?=0 false ? 42 : 0; return 7;", 0),
        ("^? true?42:0; return 7;", 42),
        ("^?/* comment */ true ? 42 : 0; return 7;", 42),
        ("return? false ? 9 : true ? 42 : 0; return 7;", 42),
        ("return?=[1,42] false ? 42 : 7; return 42;", 42),
        ("return true ? 0 : 42;", 0),
        ("^? 0; ^? -42; return 7;", -42),
        (
            "^?=[-9223372036854775808,42] -9223372036854775808; return 1;",
            i64::MIN,
        ),
        ("^? false ? 1/0 : 42; return 1;", 42),
        ("^? 42; ^? 1/0; return 1;", 42),
        ("^? 0; return? true ? 0 : 1/0; return 42;", 42),
    ] {
        let out = invoke("run", body);
        assert!(
            out.status.success(),
            "{body}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.stdout, format!("{expected}\n").into_bytes(), "{body}");
        assert!(out.stderr.is_empty());
    }
}
#[test]
fn malformed_and_wrong_types_never_emit_native_ir() {
    for body in [
        "return /* gap */ ? true ? 42 : 0; return 1;",
        "^/* gap */? true ? 42 : 0; return 1;",
        "return\n? true ? 42 : 0; return 1;",
        "^\t? true ? 42 : 0; return 1;",
        "return? /* gap */ =42 42; return 1;",
        "^?/* gap */=42 42; return 1;",
        "^? true ? 42; return 1;",
        "return? true ? 42 : false; return 1;",
        "val x = return? 42; return x;",
        "^?= [1,true] true ? 42 : 0; return 1;",
        "^? true; return 1;",
        "^?=[] 42; return 1;",
        "^?=[42,42] 42; return 1;",
        "^?=[42,] 42; return 1;",
        "^? 0;",
        "val x=42; ^? x; return 1;",
    ] {
        for mode in ["check", "ir", "emit-object"] {
            let out = invoke(mode, body);
            assert!(!out.status.success(), "{mode}: {body}");
            assert!(out.stdout.is_empty(), "{mode}: {body}");
            assert!(!out.stderr.is_empty());
        }
    }
}
#[test]
fn chosen_operand_fault_is_not_suppressed() {
    let out = invoke("run", "^? 1/0; return 42;");
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("zero"));
}
