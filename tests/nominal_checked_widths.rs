//! Check literal ranges, typed calls and overflow through linked guest objects.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};

#[test]
fn short_and_long_types_share_checked_arithmetic() {
    for (a, b, min, max) in [
        ("i8", "int8", -128i64, 127i64),
        ("u8", "uint8", 0, 255),
        ("i16", "int16", -32768, 32767),
        ("u16", "uint16", 0, 65535),
        ("i32", "int32", -2147483648, 2147483647),
        ("u32", "uint32", 0, 4294967295),
    ] {
        let guest = format!(
            "fnc step({a} x): {b} {{ return x + 1; }}
          pub fnc main(): int {{
            val {b} lo={min}; val {a} hi={max}; let {b} n=40;
            set n <- step(n);
            if lo == {min} && hi == {max} && n + 1 == 42 {{ return 42; }}
            return 1;
          }}"
        );
        assert_eq!(run(&guest), Some(42), "{a}");
        for bad in [min - 1, max + 1] {
            let source = format!("pub fnc main():int {{ val {b} x={bad}; return 42; }}");
            let diagnostic = compile(&source).err().expect("range rejection");
            assert!(diagnostic.contains("E_INTEGER_RANGE"), "{diagnostic}");
        }
        for (n, expr) in [(max, "x+1-1"), (max, "x*2"), (min, "x-1")] {
            let source = format!(
                "pub fnc main():int {{ val {b} x={n}; if {expr} == x {{ return 1; }} return 2; }}"
            );
            assert_eq!(run(&source), None, "{a} {expr}");
        }
    }
}

#[test]
fn width_is_not_erased_in_a_binary_expression() {
    for expr in ["x+y", "x==y", "x+true"] {
        let source = format!(
            "pub fnc main():int {{ val int32 x=1; val uint32 y=1; val z={expr}; return 42; }}"
        );
        assert!(compile(&source).is_err(), "{expr}");
    }
}

#[test]
fn width_overflow_reaches_the_guest_catch_handler() {
    let source = r#"
        fnc increment(int32 x): i32 { return x + 1; }
        fnc decrement(u8 x): uint8 { return x - 1; }
        pub fnc main(): int {
            let int caught = 0;
            try { val n = increment(2147483647); }
            catch (err) {
                if err.message == "integer overflow" { set caught <- caught + 20; }
            }
            try { val n = decrement(0); }
            catch (err) {
                if err.message == "integer overflow" { set caught <- caught + 22; }
            }
            return caught;
        }
    "#;
    assert_eq!(run(source), Some(42));
}
