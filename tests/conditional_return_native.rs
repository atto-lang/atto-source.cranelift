use std::{
    fs,
    io::Write,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
fn invoke(mode: &str, body: &str) -> Output {
    invoke_source(mode, &format!("pub fnc main(): int {{ {body} }}"), &[])
}
fn invoke_source(mode: &str, source: &str, arguments: &[&str]) -> Output {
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
    write!(file, "{source}").unwrap();
    drop(file);
    let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg(mode)
        .arg(&path)
        .args(arguments)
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
        "val x=42; ^? missing; return x;",
        "val a=1;val b=2;val c=3;val d=4;val e=5;val f=6;val g=7;val h=8; ^? a; return h;",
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

#[test]
fn captured_scalar_frames_use_latest_slots_and_lazy_suffix() {
    for (source, args, expected) in [
        (
            "pub fnc main(x:int): int { ^? x-41; return?=42 x+1; return 7; }",
            &["41"][..],
            42,
        ),
        (
            "pub fnc main(x:int): int { val a=x+1; val b=a+1; ^? a-42; return?=[43,99] b; return 7; }",
            &["41"],
            43,
        ),
        (
            "pub fnc main(x:int): int { val a=x+1; ^? a-42; return?=0 a; ^ a+1; }",
            &["41"],
            43,
        ),
        (
            "pub fnc main(): int { val a=42; ^? a; ^? 1/0; return 7; }",
            &[],
            42,
        ),
        (
            "pub fnc main(): int { val a=7; const b=35; ^? a-7; return a+b; }",
            &[],
            42,
        ),
        (
            "pub fnc main(): int { val a=1;val b=2;val c=3;val d=4;val e=5;val f=6;val g=7; ^? a-1; return a+b+c+d+e+f+g; }",
            &[],
            28,
        ),
    ] {
        let result = invoke_source("run", source, args);
        assert!(
            result.status.success(),
            "{source}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            result.stdout,
            format!("{expected}\n").into_bytes(),
            "{source}"
        );
        assert!(result.stderr.is_empty());
    }
}

#[test]
fn scoped_settlement_truth_table_executes_real_jit_guest() {
    let source = include_str!("fixtures/scoped-settlement-truth-table.atto");
    let result = invoke_source("run", source, &[]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(result.stdout, b"42\n");
    assert!(result.stderr.is_empty());
}
