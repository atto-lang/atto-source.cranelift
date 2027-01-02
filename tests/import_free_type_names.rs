//! Import-free primitive type names (atto-spec `automatic-prelude-v1`).
//! Every spelling of one type must produce the same compiler output, and no
//! spelling may change the width or let a type name be used as a value name.
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Guest(PathBuf);
impl Guest {
    fn new(source: &str) -> Self {
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "atto-type-names-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("guest.atto"), source).unwrap();
        Self(dir)
    }
    fn compile(&self, mode: &str, values: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_orescranelift"))
            .current_dir(&self.0)
            .args([mode, "guest.atto"])
            .args(values)
            .output()
            .unwrap()
    }
}
impl Drop for Guest {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn accepted(source: &str, mode: &str, values: &[&str]) -> Vec<u8> {
    let out = Guest::new(source).compile(mode, values);
    assert!(
        out.status.success(),
        "{mode}: {source}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!out.stdout.is_empty(), "{mode}: {source}");
    out.stdout
}

/// Like `accepted`, for modes that may print nothing.
fn compiled(source: &str, mode: &str) -> Vec<u8> {
    let out = Guest::new(source).compile(mode, &[]);
    assert!(
        out.status.success(),
        "{mode}: {source}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn refused(source: &str, mode: &str) -> String {
    let out = Guest::new(source).compile(mode, &[]);
    assert!(!out.status.success(), "{mode} accepted: {source}");
    assert!(out.stdout.is_empty(), "{mode} wrote output: {source}");
    String::from_utf8(out.stderr).unwrap()
}

/// `INT` and `BOOL` stand for the spelling under test.
fn spell(template: &str, int: &str, boolean: &str) -> String {
    template.replace("INT", int).replace("BOOL", boolean)
}

#[test]
fn every_spelling_gives_the_same_program() {
    let guests: &[(&str, &[&str], &str)] = &[
        // Scalar entry, both parameter orders, every local form.
        (
            "fnc main(INT a, b:INT):INT{val INT x=a;const y:INT=b;INT z=x+y;return z*2;}",
            &["10", "11"],
            "42",
        ),
        (
            "fnc INT <- main(x:INT){return (x as INT)+2;}",
            &["40"],
            "42",
        ),
        // Boolean locals.
        (
            "fnc main():INT{val BOOL up=true;if up then return 42; else return 0; fi}",
            &[],
            "42",
        ),
        // Linked functions.
        (
            "fnc twice(INT v):INT{return v*2;} fnc big(INT v):BOOL{return v>5;} \
             pub fnc main():INT{if big(21) then return twice(21); fi return 0;}",
            &[],
            "42",
        ),
        // Arrow bodies, which choose a compile path from `: int ->`.
        (
            "fnc twice(INT v): INT -> v * 2; pub fnc main(): INT -> twice(21);",
            &[],
            "42",
        ),
    ];
    for (template, values, expected) in guests {
        let plain = spell(template, "int", "bool");
        let ir = accepted(&plain, "ir", &[]);
        let object = accepted(&plain, "emit-object", &[]);
        let shown = accepted(&plain, "run", values);
        assert_eq!(String::from_utf8_lossy(&shown).trim(), *expected, "{plain}");
        for (int, boolean) in [("i64", "boolean"), ("int64", "bool"), ("int64", "boolean")] {
            let source = spell(template, int, boolean);
            assert_eq!(accepted(&source, "ir", &[]), ir, "{source}");
            assert_eq!(accepted(&source, "emit-object", &[]), object, "{source}");
            assert_eq!(accepted(&source, "run", values), shown, "{source}");
        }
    }
}

#[test]
fn classes_actors_and_unsigned_entries_accept_every_spelling() {
    let guests = [
        (
            "emit-hosted-nominal-object-v1",
            "define class Box as\n  INT held;\n  constructor(INT start) { self.held = start; }\n  \
             pub add(self)(INT more): INT { return self.held + more; }\nend\n\
             pub fnc main(): INT {\n  val Box b = new Box(40);\n  val BOOL big = b.add(1) > 2;\n  \
             if big do return b.add(2); fi\n  return 0;\n}\n",
        ),
        (
            "check-nominal-source-v1",
            "fnc pick(BOOL up, INT a): INT { if up do return a; fi return 0; }\n\
             pub fnc main(): INT { return pick(true, 42); }\n",
        ),
    ];
    for (mode, template) in guests {
        let plain = compiled(&spell(template, "int", "bool"), mode);
        for (int, boolean) in [("i64", "boolean"), ("int64", "bool"), ("int64", "boolean")] {
            let source = spell(template, int, boolean);
            assert_eq!(compiled(&source, mode), plain, "{source}");
        }
    }
    let unsigned = "pub fnc main(u64 x):u64{return x+1;}";
    let plain = accepted(unsigned, "emit-object-u64", &[]);
    for name in ["uint", "uint64"] {
        let source = unsigned.replace("u64", name);
        assert_eq!(accepted(&source, "emit-object-u64", &[]), plain, "{source}");
    }
}

#[test]
fn int32_stays_thirty_two_bits_wide() {
    let source = "pub fnc main(i32 x):i32{const i32 y=x+1;return y;}";
    let object = accepted(source, "emit-object-i32", &[]);
    for mixed in [
        source.replace("i32", "int32"),
        source.replace("(i32", "(int32"),
        source.replace("const i32", "const int32"),
    ] {
        assert_eq!(accepted(&mixed, "emit-object-i32", &[]), object, "{mixed}");
    }
    // The 64-bit spellings are a different type here, whichever one is used.
    for wide in ["int", "i64", "int64"] {
        refused(
            &source.replace("main(i32", &format!("main({wide}")),
            "emit-object-i32",
        );
        refused(
            &source.replace("):i32", &format!("):{wide}")),
            "emit-object-i32",
        );
    }
    // A 32-bit helper refuses a value that does not fit, in either spelling.
    for narrow in ["i32", "int32"] {
        let helper = format!(
            "fnc keep({narrow} x):{narrow}{{return x;}} fnc main():int{{return keep(VALUE);}}"
        );
        let fits = accepted(&helper.replace("VALUE", "2147483647"), "run", &[]);
        assert_eq!(fits, b"2147483647\n");
        refused(&helper.replace("VALUE", "2147483648"), "run");
    }
}

#[test]
fn type_names_are_not_value_names() {
    for name in [
        "int", "i8", "i16", "i32", "i64", "int8", "int16", "int32", "int64", "u8", "u16", "u32",
        "u64", "uint", "uint8", "uint16", "uint32", "uint64", "bool", "boolean",
    ] {
        refused(&format!("fnc main({name}:int):int{{return 1;}}"), "check");
        refused(
            &format!("fnc main():int{{val int {name}=1;return 1;}}"),
            "check",
        );
        refused(
            &format!("fnc {name}(int x):int{{return x;}} pub fnc main():int{{return 1;}}"),
            "check",
        );
    }
    // Ordinary names that only look similar stay available.
    for name in ["int_64", "i64x", "my_int64", "Int64"] {
        let source = format!("fnc main(int {name}):int{{return {name}+1;}}");
        assert_eq!(accepted(&source, "run", &["41"]), b"42\n");
    }
}

#[test]
fn a_type_alias_cannot_take_a_built_in_name() {
    let mode = "check-nominal-source-v1";
    let source = "type Count = INT; type Flag = BOOL;\n\
        fnc pick(Flag up, Count a): INT { if up do return a; fi return 0; }\n\
        pub fnc main(): Count { return pick(true, 42); }\n";
    let plain = compiled(&spell(source, "int", "bool"), mode);
    assert_eq!(compiled(&spell(source, "int64", "boolean"), mode), plain);
    for name in ["int", "i64", "int64", "int32", "uint8", "uint", "boolean"] {
        for alias in [
            format!("type {name} = u8;"),
            format!("define type {name} as u8;"),
        ] {
            refused(
                &format!("{alias} pub fnc main(): int {{ return 1; }}"),
                mode,
            );
        }
    }
}
