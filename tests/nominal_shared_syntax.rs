//! Syntax and integer operators that the shared library uses, compiled by the
//! nominal front end to a native object, linked with a small C host and run.
use std::{
    fs,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

/// Integer programs only open and close the record region; anything else aborts.
const HOST: &str = r#"
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
int64_t ores_record_region_begin(void) { return 0; }
int64_t ores_record_region_end(void) { return 0; }
int64_t atto_native_stack_limit_v1(void) { return 0; }
int64_t ores_record_new(void) { abort(); }
int64_t ores_record_new_mutable(void) { abort(); }
int64_t ores_record_check(void) { abort(); }
int64_t ores_record_check_shape(void) { abort(); }
int64_t ores_record_get(void) { abort(); }
int64_t ores_record_read(void) { abort(); }
int64_t ores_record_set(void) { abort(); }
int32_t oreslang_nominal_entry_v1(int64_t *);
int main(void) {
    int64_t value = -77;
    if (oreslang_nominal_entry_v1(&value) != 0) return value == -77 ? 9 : 8;
    printf("%lld\n", (long long)value);
    return 0;
}
"#;

fn compile(source: &str) -> Result<Vec<u8>, String> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "atto-nominal-syntax-{}-{}.atto",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(&path, source).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("emit-hosted-nominal-object-v1")
        .arg(&path)
        .output()
        .unwrap();
    fs::remove_file(&path).unwrap();
    if out.status.success() {
        return Ok(out.stdout);
    }
    assert!(out.stdout.is_empty(), "rejected source wrote an object");
    Err(String::from_utf8_lossy(&out.stderr).into_owned())
}

/// `Some(value)` for a normal return, `None` for a checked guest failure.
fn run(source: &str) -> Option<i64> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let object = compile(source).unwrap_or_else(|error| panic!("{source}\n{error}"));
    let directory = std::env::temp_dir().join(format!(
        "atto-nominal-run-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&directory).unwrap();
    let file = |name: &str| directory.join(name);
    fs::write(file("host.c"), HOST).unwrap();
    fs::write(file("guest.o"), object).unwrap();
    let link = Command::new("cc")
        .args([file("host.c"), file("guest.o")])
        .arg("-o")
        .arg(file("guest"))
        .output()
        .unwrap();
    assert!(
        link.status.success(),
        "{}",
        String::from_utf8_lossy(&link.stderr)
    );
    let out = Command::new(file("guest")).output().unwrap();
    fs::remove_dir_all(&directory).unwrap();
    match out.status.code() {
        Some(0) => Some(
            String::from_utf8(out.stdout)
                .unwrap()
                .trim()
                .parse()
                .unwrap(),
        ),
        Some(9) => None,
        other => panic!("{source}\nunexpected exit {other:?}"),
    }
}

fn main_returning(expression: &str) -> String {
    format!("pub fnc main(): int {{ return {expression}; }}")
}

/// `int` values reach the operators through a call, so nothing is constant.
fn check_all(cases: &[(&str, &str)]) {
    let mut body = String::new();
    for (index, (expression, expected)) in cases.iter().enumerate() {
        body += &format!(
            "  if ({expression}) != ({expected}) do return {}; fi\n",
            index + 1
        );
    }
    let source = format!(
        "fnc id(int x): int {{ return x; }}\n\
         fnc low(): int {{ return 0 - 9223372036854775807 - 1; }}\n\
         pub fnc main(): int {{\n{body}  return 0;\n}}"
    );
    let failed = run(&source).expect("no case may fail");
    assert_eq!(failed, 0, "case {:?}", cases.get(failed as usize - 1));
}

#[test]
fn bitwise_operators_follow_the_specification_table() {
    check_all(&[
        ("id(12) & 10", "8"),
        ("id(12) | 10", "14"),
        ("id(-8) | 1", "-7"),
        ("low() | 1", "low() + 1"),
        ("id(12) ^^ 10", "6"),
        ("~id(12)", "-13"),
        ("id(8) <<< 2", "32"),
        ("-id(1) >>> 1", "9223372036854775807"),
        ("-id(8) ashr 1", "-4"),
        ("id(1) + 2 <<< 3", "24"),
        ("(id(1) <<< 63) >>> 63", "1"),
        ("(id(1) <<< 63) ashr 63", "-1"),
        ("id(5) <<< 0", "5"),
        ("~~id(5)", "5"),
        ("-~id(5)", "6"),
    ]);
}

#[test]
fn exclusive_or_takes_two_booleans() {
    check_all(&[
        ("id(1) == 1 ^^ id(2) == 2 ? 1 : 0", "0"),
        ("id(1) == 1 xor id(2) == 3 ? 1 : 0", "1"),
        ("id(1) == 2 xor id(2) == 2 ? 1 : 0", "1"),
        ("id(1) == 2 ^^ id(2) == 3 ? 1 : 0", "0"),
        // It is tighter than `&&`, which is tighter than `||`.
        ("false && true ^^ true ? 1 : 0", "0"),
        ("true || true xor true ? 1 : 0", "1"),
    ]);
}

#[test]
fn operators_bind_in_the_specified_order() {
    check_all(&[
        // `&` is looser than a shift: 12 & (10 >>> 1), not (12 & 10) >>> 1.
        ("id(7) & 12 >>> 1", "6"),
        ("id(12) >>> 1 & 3", "2"),
        // `^^` is looser than `&`.
        ("id(1) ^^ 3 & 2", "3"),
        ("id(3) & 2 ^^ 1", "3"),
        // `|` is looser than `^^` and `&`, and tighter than `&&`.
        ("id(1) | 3 ^^ 1", "3"),
        ("id(6) ^^ 2 | 2", "6"),
        ("id(4) | 3 & 2", "6"),
        ("id(1) | 1 <<< 2", "5"),
        ("true && (id(1) | 2) == 3 ? 5 : 6", "5"),
        ("id(2) * 3 + 4 <<< 1", "20"),
        ("id(20) - 4 - 3", "13"),
        ("id(64) >>> 2 >>> 1", "8"),
        ("id(1) + 1 < 3 && id(4) >>> 1 == 2 ? 5 : 6", "5"),
        ("id(1) == 2 || id(3) == 3 && id(1) == 1 ? 5 : 6", "5"),
    ]);
    // Comparison binds tighter than `&`, so this is `int & bool`.
    assert!(compile(&main_returning("(1 & 1 == 1) ? 1 : 0")).is_err());
}

#[test]
fn integer_division_and_remainder_are_exact_at_the_edges() {
    check_all(&[
        ("Integer.div_trunc(id(7), 2)", "3"),
        ("Integer.div_trunc(-id(7), 2)", "-3"),
        ("Integer.rem(id(7), 3)", "1"),
        ("Integer.rem(-id(7), 3)", "-1"),
        ("Integer.rem(id(7), -3)", "1"),
        ("Integer.mod(-id(7), 3)", "2"),
        ("Integer.mod(-id(7), -3)", "2"),
        ("Integer.mod(id(7), -3)", "1"),
        ("Integer.mod(-id(6), 3)", "0"),
        ("Integer.rem(low(), -id(1))", "0"),
        ("Integer.mod(low(), -id(1))", "0"),
        ("Integer.mod(-id(1), low())", "9223372036854775807"),
        ("Integer.rem(low(), low())", "0"),
    ]);
}

#[test]
fn invalid_arithmetic_fails_instead_of_wrapping() {
    let expressions = [
        "Integer.div_trunc(id(1), 0)",
        "Integer.rem(id(1), 0)",
        "Integer.mod(id(1), 0)",
        "Integer.div_trunc(id(0) - 9223372036854775807 - 1, -1)",
        "id(1) <<< 64",
        "id(1) >>> 64",
        "id(1) ashr 64",
        "id(1) <<< -1",
        "id(1) ashr -1",
    ];
    std::thread::scope(|scope| {
        for expression in expressions {
            scope.spawn(move || {
                let source = format!(
                    "fnc id(int x): int {{ return x; }}\n{}",
                    main_returning(expression)
                );
                assert_eq!(run(&source), None, "{expression}");
            });
        }
    });
}

#[test]
fn loops_and_conditions_accept_the_shared_layout() {
    let source = "pub fnc main(): int {
      let int sum = 0;
      for (let int i = 0; i < 4; set i <- i + 1) do
        for (let int j = 0; j < 4; set j <- j + 1) do
          if j < 3; do set sum <- sum + 1; fi
        done
      done
      let int n = 0;
      while n < 9; do
        if n == 5; do break; fi
        if n == 1; do set sum <- sum + 10; elif n == 2; do set sum <- sum + 100; else set sum <- sum + 1; fi
        set n <- n + 1;
      done
      for (let int k = 0; k < 2; set k <- k + 1) { set sum <- sum + 1000; }
      return sum;
    }";
    assert_eq!(run(source), Some(12 + 10 + 100 + 3 + 2000));
}

#[test]
fn a_file_may_declare_modules_before_its_functions() {
    let source = "define module bits as
      fnc half(int x): int { return Integer.div_trunc(x, 2); }
      pub fnc quarter(int x): int { return half(half(x)); }
    end
    define pub module more as
      pub fnc eighth(int x): int { return Integer.div_trunc(bits.quarter(x), 2); }
      pub fnc half(int x): int { return x; }
    end
    fnc half(int x): int { return x + 1; }
    pub fnc main(): int { return bits.quarter(80) * 100 + more.eighth(80) + half(1) + more.half(3); }";
    assert_eq!(run(source), Some(2015));
}

#[test]
fn malformed_or_unsafe_source_is_rejected() {
    let module = "define module m as fnc hidden(): int { return 1; } pub fnc shown(): int { return 1; } end\n";
    for (source, message) in [
        (format!("{module}{}", main_returning("m.hidden()")), "private imported function"),
        (format!("{module}{module}{}", main_returning("1")), "duplicate module binding"),
        (format!("{module}{}", main_returning("shown()")), "unknown function"),
        (
            "define module a as pub fnc f(): int { return b.g(); } end
             define module b as pub fnc g(): int { return 1; } end
             pub fnc main(): int { return a.f(); }"
                .into(),
            "unbound name b",
        ),
        (
            "define module a as define module b as end end pub fnc main(): int { return 1; }".into(),
            "expected class",
        ),
        (format!("{module}fnc other(): int {{ return 1; }}"), "expected public int or void main"),
        (main_returning("12 ^ 10"), "expected ;"),
        (main_returning("1 << 2"), "expected identifier"),
        (main_returning("(1 xor 2)"), "invalid operator xor"),
        (main_returning("(true | false) ? 1 : 0"), "invalid operator |"),
        (main_returning("1 ^^ true"), "binary operand type mismatch"),
        (main_returning("1 | true"), "binary operand type mismatch"),
        // Comparison binds tighter than `|`, so this is `int | bool`.
        (main_returning("(1 | 2 == 3) ? 1 : 0"), "binary operand type mismatch"),
        (main_returning("~true"), ""),
        (main_returning("true <<< 1"), "binary operand type mismatch"),
        (main_returning("Integer.rem(1)"), "takes two arguments"),
        (main_returning("Integer.rem(true, false) "), ""),
        (main_returning("Integer.pow(2, 3)"), "unsupported Integer.pow"),
        ("pub fnc main(): int { if true; return 1; fi return 2; }".into(), "expected do"),
        ("pub fnc main(): int { while true; return 1; done return 2; }".into(), "expected do"),
        (
            "pub fnc main(): int { for (let int i = 0; i < 1; set i <- i + 1) do return 1; } return 2; }".into(),
            "",
        ),
        (
            "pub fnc main(): int { for (let int i = 0; i < 1; set i <- i + 1) { return 1; done return 2; }".into(),
            "",
        ),
    ] {
        let error = compile(&source).expect_err(&source);
        assert!(error.contains("E_NOMINAL_SOURCE") && error.contains(message), "{source}\n{error}");
    }
}
