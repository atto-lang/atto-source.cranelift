//! Real native guest execution for integer `^^` (atto-spec ch. 22) and the
//! linked-unit budgets needed by the shared stdlib hot-deploy routing module
//! (atto-common-source stdlib/core/deploy_route.atto): 16 SSA locals per
//! function and 32 functions per standalone linked unit.
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_SOURCE: AtomicU64 = AtomicU64::new(0);

fn execute(mode: &str, src: &str) -> std::process::Output {
    let seq = NEXT_SOURCE.fetch_add(1, Ordering::Relaxed);
    // The compiler denies symlinked path components (macOS /var -> /private/var),
    // so use Cargo's per-target scratch directory, canonicalized.
    let dir = std::fs::canonicalize(env!("CARGO_TARGET_TMPDIR")).expect("target tmpdir");
    let path = dir.join(format!(
        "attocranelift-xor-{}-{seq}.atto",
        std::process::id()
    ));
    std::fs::write(&path, src).expect("write source");
    let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg(mode)
        .arg(&path)
        .output();
    std::fs::remove_file(&path).expect("remove fixture");
    out.expect("launch compiled guest")
}

fn run_ok(src: &str) -> String {
    let out = execute("run", src);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn run_err(src: &str) -> String {
    let out = execute("run", src);
    assert!(
        !out.status.success(),
        "unexpected success: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn xor_program(a: &str, b: &str) -> String {
    format!(
        "fnc x(int a, int b) -> int {{\n  return a ^^ b;\n}}\n\npub fnc main() -> int {{\n  return x({a}, {b});\n}}\n"
    )
}

#[test]
fn integer_xor_executes_natively() {
    for (a, b, expected) in [
        ("12", "10", "6\n"),
        ("0", "0", "0\n"),
        ("-1", "0", "-1\n"),
        ("-1", "-1", "0\n"),
        ("-9223372036854775807 - 1", "1", "-9223372036854775807\n"),
        ("4294967295", "2654435769", "1640531526\n"),
    ] {
        assert_eq!(run_ok(&xor_program(a, b)), expected, "{a} ^^ {b}");
    }
    let ir = execute("ir", &xor_program("12", "10"));
    assert!(ir.status.success());
    assert!(String::from_utf8_lossy(&ir.stdout).contains("bxor"));
}

#[test]
fn integer_xor_binds_below_arithmetic_and_above_logical_and() {
    // 5 ^^ (0 - 1) = -6, and the comparison applies to the XOR result.
    assert_eq!(
        run_ok(
            "fnc x(int a) -> int {\n  return a ^^ 0 - 1;\n}\n\npub fnc main() -> int {\n  return x(5);\n}\n"
        ),
        "-6\n"
    );
    assert_eq!(
        run_ok(
            "fnc x(int a) -> bool {\n  return (a ^^ 3) == 6 && a > 0;\n}\n\npub fnc main() -> int {\n  return x(5) ? 1 : 0;\n}\n"
        ),
        "1\n"
    );
    // Spec precedence: equality binds tighter than ^^, so this is a ^^ (3 == 6),
    // a Boolean operand to integer XOR, and must be rejected.
    let err = run_err(
        "fnc x(int a) -> bool {\n  return a ^^ 3 == 6;\n}\n\npub fnc main() -> int {\n  return x(5) ? 1 : 0;\n}\n",
    );
    assert!(err.contains("E_LINK_INTEGER_OPERANDS"), "{err}");
}

#[test]
fn boolean_xor_operator_is_rejected() {
    let err = run_err(
        "fnc x(bool a, bool b) -> bool {\n  return a ^^ b;\n}\n\npub fnc main() -> int {\n  return x(true, false) ? 1 : 0;\n}\n",
    );
    assert!(err.contains("E_LINK_INTEGER_OPERANDS"), "{err}");
}

fn locals_program(n: usize) -> String {
    let mut body = String::new();
    for i in 0..n {
        let prev = if i == 0 {
            "a".to_string()
        } else {
            format!("v{}", i - 1)
        };
        body.push_str(&format!("  val v{i} = {prev} + 1;\n"));
    }
    let last = if n == 0 {
        "a".to_string()
    } else {
        format!("v{}", n - 1)
    };
    format!(
        "fnc f(int a) -> int {{\n{body}  return {last};\n}}\n\npub fnc main() -> int {{\n  return f(100);\n}}\n"
    )
}

#[test]
fn sixteen_ssa_locals_execute_in_the_linked_lane() {
    // Above the budget the CLI may still admit a program through another
    // lane, so only the admitted linked-lane shape is asserted here.
    assert_eq!(run_ok(&locals_program(16)), "116\n");
    let ir = execute("ir", &locals_program(16));
    assert!(ir.status.success());
}

fn functions_program(helpers: usize) -> String {
    let mut src = String::new();
    // Flat fan-out from main keeps the call depth at 1 while every helper is
    // a separate native function in the linked unit.
    for i in 0..helpers {
        src.push_str(&format!(
            "fnc h{i}(int a) -> int {{\n  return a + {i};\n}}\n\n"
        ));
    }
    let sum: Vec<String> = (0..helpers).map(|i| format!("h{i}(0)")).collect();
    src.push_str(&format!(
        "pub fnc main() -> int {{\n  return {};\n}}\n",
        sum.join(" + ")
    ));
    src
}

#[test]
fn thirty_two_function_units_execute_and_thirty_three_reject() {
    // 31 helpers + main = 32 functions; sum of 0..31 = 465.
    assert_eq!(run_ok(&functions_program(31)), "465\n");
    let err = run_err(&functions_program(32));
    assert!(
        err.contains("FUNCTION_LIMIT") || err.contains("E_LINK"),
        "{err}"
    );
}
