//! `Integer.rem` and `Integer.mod` by zero throw, as `Integer.div_trunc` does
//! (atto-spec language/checked-i64-arithmetic-v1.md).
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{output, run};

const HELPERS: &str = "
fnc rest(int a, int b): int { return Integer.rem(a, b); }
fnc modulus(int a, int b): int { return Integer.mod(a, b); }
";

#[test]
fn a_remainder_by_zero_is_caught() {
    let source = format!(
        "{HELPERS}
         fnc here(int b): int {{
           try {{ return Integer.rem(7, b) + Integer.mod(-7, b); }}
           catch (e) {{ return 100; }}
         }}
         fnc called(int b): int {{
           let int sum = 0;
           try {{ set sum <- rest(7, b); }} catch (e) {{ set sum <- sum + 10; }}
           try {{ set sum <- sum + modulus(-7, b); }} catch (e) {{ set sum <- sum + 20; }}
           return sum;
         }}
         pub fnc main(): int {{
           if here(0) != 100 || here(4) != 4 {{ return 1; }}
           if called(0) != 30 || called(4) != 4 {{ return 2; }}
           return 42;
         }}"
    );
    assert_eq!(run(&source), Some(42));
}

#[test]
fn the_error_says_what_happened_and_cleanup_runs() {
    let source = format!(
        "{HELPERS}
         fnc cleaned(int b): int {{
           try {{ return rest(1, b); }} finally {{ stdio.println(\"cleaned\"); }}
         }}
         pub fnc main(): int {{
           try {{ val int x = cleaned(0); }} catch (e) {{ stdio.println(e.message); }}
           try {{ val int x = modulus(1, 0); }} catch (e) {{ stdio.println(e.message); }}
           return 42;
         }}"
    );
    assert_eq!(
        output(&source).trim(),
        "cleaned\ndivision by zero\ndivision by zero\n42"
    );
}

#[test]
fn without_a_handler_the_program_fails() {
    for call in ["rest(1, 0)", "modulus(1, 0)"] {
        let source = format!("{HELPERS}pub fnc main(): int {{ return {call}; }}");
        assert_eq!(run(&source), None, "{call}");
    }
}
