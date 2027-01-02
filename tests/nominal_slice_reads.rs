//! Compile, link and run the same window reads on both native backends.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};

fn program(result: &str) -> String {
    format!(
        "pub fnc main(): int {{
        val Array<int> a = [10,42,30];
        val int lo = 1;
        return {result};
    }}"
    )
}

#[test]
fn half_open_windows_and_methods() {
    for (expr, expected) in [
        ("a[lo:2][0]", 42),
        ("a[lo:][:1][0]", 42),
        ("a[lo-1:2][1]", 42),
        ("a[:2].get(1).unwrap_or(0)", 42),
        ("a[lo:][0]", 42),
        ("a[:].len()", 3),
        ("a.slice(-2,3).get(0).unwrap_or(0)", 42),
        ("a[lo:2].get_copy(1).unwrap_or(7)", 7),
        ("a[lo:2].first().unwrap_or(7)", 42),
        ("a[:2].last().unwrap_or(7)", 42),
        ("a[1:1].last().unwrap_or(7)", 7),
        ("a[3:1].len()", 0),
        ("a[3:].len()", 0),
        ("a.len() + a[0]", 13),
    ] {
        assert_eq!(run(&program(expr)), Some(expected), "{expr}");
    }
    assert_eq!(
        run("pub fnc main(): int {
        val t = (10,42,30);
        return t[1:2][0] + t.len() - t[:].len();
    }"),
        Some(42)
    );
}

#[test]
fn bounds_are_relative_to_the_window() {
    for expr in [
        "a[:4].get(0).unwrap_or(7)",
        "a[0:1][1]",
        "a[1:2][:2].len()",
        "a[1:1][0]",
        "a[-4:].len()",
        "a[:4].len()",
        "a[1:][-1]",
        "a[1:][9223372036854775807]",
        "a[-9223372036854775808:].len()",
    ] {
        assert_eq!(run(&program(expr)), None, "{expr}");
    }
}

#[test]
fn deny_unproved_views_before_emitting_an_object() {
    for expr in [
        "a[:]",
        "a[::2][0]",
        "a[true:].len()",
        "a[:].set(0,1)",
        "a[:].get()",
    ] {
        assert!(compile(&program(expr)).is_err(), "{expr}");
    }
    for statement in [
        "val x = a[:]; a.add(3); val y = x[0];",
        "val x = a[:]; x[0] = 3;",
        "a[1:][0] = 7;",
        "a[:].add(1);",
    ] {
        let source = format!(
            "pub fnc main(): int {{ let mut Array<int> a = [1,2]; {statement} return 0; }}"
        );
        assert!(compile(&source).is_err(), "{statement}");
    }
}

#[test]
fn saved_views_capture_their_bounds() {
    assert_eq!(
        run("pub fnc main():int {
        val Array<int> a = [1,42,3];
        let int lo = 1;
        val v = a[lo:];
        set lo <- 0;
        val w = v[:1];
        return w[0] + v.len() - 2;
    }"),
        Some(42)
    );
    assert_eq!(
        run("pub fnc main():int {
        val Array<int> a = [1,42,3];
        val v = a[:4]; return 0;
    }"),
        None
    );
}

#[test]
fn vector_reads_use_the_current_storage_and_lend_it() {
    assert_eq!(
        run("pub fnc main(): int {
            let mut Vector<int> a = [1,2];
            a.push(42);
            val v = a[2:];
            return v.first().unwrap_or(0);
        }"),
        Some(42)
    );
    assert!(
        compile(
            "pub fnc main(): int {
        let mut Vector<int> a = [1,2];
        val v = a[:];
        a.push(42);
        return v[0];
    }"
        )
        .is_err()
    );
}

#[test]
fn fixed_literals_check_arity_and_element_type() {
    assert_eq!(
        run("pub fnc main():int {
            val FixedArray<int,3> a = [1,42,3];
            return a[1:2][0] + a.slice(1,3).len() - 2;
        }"),
        Some(42)
    );
    for body in [
        "val FixedArray<int,2> a = [42];",
        "val FixedArray<int,1> a = [42,1];",
        "val FixedArray<bool,1> a = [42];",
        "val FixedArray<int,1> a = [42]; a.push(1);",
        "val FixedArray<int,999999999> a = [42];",
    ] {
        assert!(
            compile(&format!("pub fnc main():int {{ {body} return 0; }}")).is_err(),
            "{body}"
        );
    }
}

#[test]
fn traversal_captures_bounds_and_pins_storage() {
    for source in [
        "let int lo=1; let int sum=0; for x in a[lo:] { set lo <- 0; set sum <- sum+x; } return sum;",
        "val v=a[1:]; let int sum=0; for x in v { set sum <- sum+x; } return sum;",
        "let int sum=42; for x in a[2:1] { set sum <- sum+x; } return sum;",
        "let int sum=0; for x in a[:] { if x == 1 { continue; } set sum <- sum+x; } return sum;",
    ] {
        let guest = format!("pub fnc main():int {{ val Array<int> a=[1,10,32]; {source} }}");
        assert_eq!(run(&guest), Some(42), "{guest}");
    }
    assert!(compile("pub fnc main():int {let mut Array<int> a=[1,2]; for x in a[:] { a.push(x); } return 0;}").is_err());
    assert_eq!(
        run("pub fnc main():int {val Array<int> a=[1]; for x in a[:2] { return x; } return 0;}"),
        None
    );
}

#[test]
fn materialized_window_is_independent() {
    assert_eq!(
        run("pub fnc main():int {
        let mut Array<int> a=[1,42,3];
        val b=a[1:][:1].to_array();
        a.set(1,9);
        return b[0]+b.len()-1;
    }"),
        Some(42)
    );
    assert_eq!(run(&program("a[2:1].to_array().size")), Some(0));
    assert_eq!(run(&program("a[:4].to_array().size")), None);
}

#[test]
fn exclusive_slice_writes_are_relative_and_visible_after_last_use() {
    for store in ["v[0] = 42;", "v.set(0,42);", "set v[0] <- v[0]+40;"] {
        let guest = format!(
            "pub fnc main():int {{
            let mut Array<int> a=[1,2,3]; val v=a.slice_mut(1,2);
            {store}
            val result=v[0];
            return result+a[0]+a[1]+a[2]-46;
        }}"
        );
        assert_eq!(run(&guest), Some(42), "{guest}");
    }
    for index in ["-1", "1", "9223372036854775807"] {
        let guest = format!(
            "pub fnc main():int {{
            let mut Array<int> a=[1,2,3]; val v=a.slice_mut(1,2);
            v[{index}]=42; return v[0];
        }}"
        );
        assert_eq!(run(&guest), None, "{guest}");
    }
}

#[test]
fn exclusive_window_excludes_the_owner_and_other_loans() {
    for action in [
        "val n=a[0];",
        "a.add(7);",
        "a.set(1,9);",
        "val w=a[:];",
        "val w=a.slice_mut(0,1);",
        "v.push(7);",
        "val w=v;",
        "val w=v[:]; v[0]=1; val n=w[0];",
        "for x in v { v[0]=x; }",
    ] {
        let guest = format!(
            "pub fnc main():int {{
            let mut Array<int> a=[1,2]; val v=a.slice_mut(1,2);
            {action} return v[0];
        }}"
        );
        assert!(compile(&guest).is_err(), "{guest}");
    }
    assert!(
        compile(
            "pub fnc main():int { const Array<int> a=[1,2]; val v=a.slice_mut(0,2); return v[0]; }"
        )
        .is_err()
    );
    assert!(compile("pub fnc main():int { let mut Array<int> a=[1,2]; val w=a[:]; val v=a.slice_mut(0,2); return v[0]+w[0]; }").is_err());
}
