//! `try … end` gives a value and `do try … end` is the statement (atto-spec
//! try-value-form-v1).
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};

/// `risky(n)` gives n * 10 and throws for n over 2.
const COMMON: &str = r#"
define class C as
  pub let int x = 1;
  pub grow(): int { set self.x <- self.x + 1; return self.x; }
end
define enum Slot { Empty, Full { item: C } }
fnc risky(int n): int { if n > 2 do throw new Error("big"); fi return n * 10; }
fnc nothing(): void { }
define class Box as pub let int x; constructor(int x) { self.x = x; } end
fnc first(Array<int> items, int n): int { return items[0] * 10 + n; }
fnc show(C c): int { return c.x; }
fnc both(mut C c, int n): int { return c.x * 100 + n; }
fnc full(Slot slot): int { return match slot over on Full { item } -> item.x + 9, on Empty -> 7 end; }
"#;
/// `main` gives `pick(1) * 1000 + pick(5)`.
fn program(body: &str) -> String {
    format!(
        "{COMMON}fnc pick(int n): int {{ {body} }}\n\
         pub fnc main(): int {{ return pick(1) * 1000 + pick(5); }}"
    )
}
fn gives(expected: i64, body: &str) {
    assert_eq!(run(&program(body)), Some(expected), "{body}");
}
fn refused(reason: &str, body: &str) {
    let error = compile(&program(body)).expect_err(body);
    assert!(error.contains(reason), "{body}\n{error}");
}

#[test]
fn the_value_is_the_last_expression_of_the_body_or_of_the_catch() {
    gives(
        10_007,
        "let int v = try risky(n); catch (Error e) 7; end; return v;",
    );
    gives(
        10_007,
        "let int v = try risky(n) catch (e) 7 end; return v;",
    );
    gives(10_007, "let v = try risky(n) catch () 7 end; return v;");
    gives(
        12_008,
        "let int v = try let int r = risky(n); return r + 1; catch (e) return 7; end; return v + 1;",
    );
    gives(9_920, "return risky(try risky(n) catch (e) 1 end - 9);");
    gives(
        10_033,
        "let int s = 0; let int i = 0; while i < n do set i <- i + 1; \
         set s <- s + try risky(i) catch (e) 1 end; done return s;",
    );
    gives(
        9_003,
        "let int v = 0; set v <- try (risky(n) - 1) catch (e) (risky(1) - 7) end; return v;",
    );
    gives(
        10_006,
        "let Option<int> o = try Some(risky(n)) catch (e) None end; \
         return match o over on Some(v) -> v, on None -> 6 end;",
    );
}

#[test]
fn finally_runs_once_after_the_value_and_does_not_change_it() {
    gives(
        115_075,
        "let int log = 1; let int v = try risky(n) + log; catch (e) 7; finally set log <- 5; end; \
         return v * 10 + log;",
    );
    gives(
        22_998,
        "let int log = 0; let int v = try let int r = risky(n); defer set log <- log + 3; r + 10 catch (e) 1 \
         finally set log <- log + 1; set log <- log * 2; end; return v + log - try 5; finally set log <- 9; end;",
    );
}

#[test]
fn a_value_can_hold_another() {
    gives(
        10_009,
        "return try try risky(n) catch (e) risky(n + 1) end catch () 9 end;",
    );
    gives(
        9_009,
        "return try let int a = try risky(n); catch (e) 3; end; risky(a); catch () 9 end;",
    );
    gives(
        10_008,
        "return try try risky(n) catch (Error e) throw! new Error(\"again\"); end catch (e) 8 end;",
    );
    gives(
        10_008,
        "return try match n over on 1 -> risky(1), on _ -> risky(n) end catch (e) if n > 2 then 8 else 9 fi end;",
    );
    gives(
        10_004,
        "return match n over on 9 -> 0, on _ -> try risky(n) catch (e) match n over on 5 -> 4, on _ -> 3 end end end;",
    );
}

#[test]
fn an_object_or_enum_is_handed_over() {
    gives(
        10_001,
        "let mut C c = try let mut C t = new C(); set t.x <- risky(n); take! t catch (e) new C() end; return c.x;",
    );
    gives(
        10_007,
        "val c = new C(); val s = try let int r = risky(n); Slot.Full { item: take! c } catch (e) Slot.Empty end; return full(s);",
    );
    gives(
        10_001,
        "return show(try let mut t = new C(); set t.x <- risky(n); take! t catch (e) new C() end);",
    );
}

#[test]
fn return_gives_up_a_local_in_either_body() {
    let source = format!(
        "{COMMON}fnc make(int n): C {{ let mut c = new C(); let mut d = new C(); set d.x <- 4; \
         return try set c.x <- risky(n); c catch (e) d end; }}\n\
         pub fnc main(): int {{ return make(1).x * 1000 + make(5).x; }}"
    );
    assert_eq!(run(&source), Some(10_004));
    // Also where the value only goes to a local.
    gives(
        10_007,
        "let C kept = try let mut c = new C(); set c.x <- risky(n); return c; \
         catch (e) let mut d = new C(); set d.x <- 7; return d; end; return kept.x;",
    );
}

#[test]
fn do_try_is_the_statement() {
    gives(
        10_007,
        "do try let int r = risky(n); return r; catch (Error e) return 7; end",
    );
    gives(
        11_022,
        "let int i = 0; while true do set i <- i + 1; \
         do try risky(i); if i == n do break; fi catch (e) break; finally set i <- i + 10; end done return i;",
    );
    gives(
        2_001,
        "let int v = 1; do try risky(n); set v <- 2; catch (e) end return v;",
    );
}

#[test]
fn earlier_operands_keep_their_value_and_their_loans() {
    gives(
        13_013,
        "let int a = 3; return a + try set a <- 9; risky(n) catch (e) 10 end;",
    );
    refused(
        "read conflicts with exclusive",
        "val c = new C(); return both(borrow! mut c, try c.grow() catch (e) 1 end);",
    );
    refused(
        "read conflicts with exclusive",
        "val c = new C(); return both(borrow! mut c, if n > 1 then val k = 1; c.x + k else 3 fi);",
    );
}

/// Two objects, two arrays and a number to start from. `risky(5)` fails.
const LENT: &str = "let Box a = new Box(1); let Box b = new Box(2); let int k = 0; \
    let Array<int> xs = [1, 1]; let Array<int> ys = [2, 2]; ";

/// A number that was read is a copy; an object that was lent is not.
#[test]
fn a_body_may_change_an_object_that_was_only_read() {
    gives(
        // 1 * 100 + 10, and for the failure 1 * 100 + 7.
        110_107,
        "let mut C c = new C(); return c.x * 100 + try set c.x <- risky(n); c.x catch (e) 7 end;",
    );
    gives(
        10_003,
        "let mut Box b = new Box(3); let int v = b.x; \
         set v <- b.x - 3 + try set b.x <- risky(n); b.x catch (e) b.x end; return v;",
    );
    refused(
        "E_BORROW",
        "let mut C c = new C(); return both(borrow! c, try set c.x <- 2; 1 catch (e) 2 end);",
    );
}

#[test]
fn a_loan_that_starts_in_a_body_lasts_as_long_as_it_is_used() {
    for (expected, body) in [
        (
            12,
            "set k <- try set b <- a; risky(1) + b.x; catch (e) b.x end; return k + b.x;",
        ),
        (
            2,
            "set k <- try set b <- a; risky(5) + b.x; catch (e) b.x end; return k + b.x;",
        ),
        (
            12,
            "let int v = try set b <- a; risky(1); catch (e) 3 end; return v + b.x + k + 1;",
        ),
        (
            11,
            "return try set b <- a; risky(1) + b.x; catch (e) b.x end;",
        ),
        (
            2,
            "set k <- try risky(5) catch (e) set b <- a; b.x end; return k + b.x;",
        ),
        (
            11,
            "set k <- try risky(1) catch (e) 1 finally set b <- a; end; return k + b.x;",
        ),
        (
            12,
            "set k <- try let int z = try set b <- a; risky(1) catch (e) 4 end; z + b.x catch (e) 3 end; return k + b.x;",
        ),
        (
            11,
            "set k <- try set b <- a; risky(1) catch (e) 2 end; let Box d = take! a; return k + d.x;",
        ),
        (
            22,
            "set k <- try set ys <- xs; risky(1) + 10 catch (e) 1 end; return k + ys[0] + ys[1];",
        ),
        (
            7,
            "let int i = 0; while i < 2 do set i <- i + 1; set k <- k + b.x; \
             let int q = try set b <- a; 1 catch (e) 5 end; set k <- k + q + 1; done return k;",
        ),
    ] {
        // `pick` does not use its parameter here.
        gives(expected * 1001, &format!("{LENT}{body}"));
    }
}

#[test]
fn a_loan_that_starts_in_a_body_keeps_its_lender_in_place() {
    for (reason, body) in [
        (
            "any active loans",
            "set k <- try set b <- a; 1 catch (e) 2 end; let Box d = take! a; return b.x + d.x;",
        ),
        (
            "any active loans",
            "set k <- try set b <- a; risky(1) catch (e) let Box d = take! a; d.x end; return k + b.x;",
        ),
        (
            "any active loans",
            "let Box d = try set b <- a; take! a catch (e) new Box(2) end; return d.x + b.x;",
        ),
        (
            "E_LIFETIME",
            "set k <- try let Box t = new Box(7); set b <- t; 1 catch (e) 2 end; return k + b.x;",
        ),
    ] {
        refused(reason, &format!("{LENT}{body}"));
    }
}

/// The call already holds the old array, and setting the local frees it.
#[test]
fn a_body_cannot_replace_what_the_call_around_it_holds() {
    for value in ["xs", "take! xs", "[7, 7]"] {
        refused(
            "bind the value of the try to a local first",
            &format!("{LENT}return first(ys, try set ys <- {value}; 1 catch (e) 2 end);"),
        );
    }
    refused(
        "bind the value of the try to a local first",
        &format!(
            "{LENT}return first(ys, try throw! new Error(\"a\"); catch (e) set ys <- [7, 7]; 1 end);"
        ),
    );
    gives(
        21 * 1001,
        &format!("{LENT}let int m = try set ys <- [2, 7]; 1 catch (e) 2 end; return first(ys, m);"),
    );
}

#[test]
fn wrong_forms_are_refused() {
    refused(
        "E_CATCH_UNREACHABLE",
        "let int v = try risky(n) catch (e) 1 catch (Error e) 2 end; return v;",
    );
    refused(
        "type",
        "let int v = try risky(n) catch (e) \"x\" end; return v;",
    );
    refused(
        "type",
        "let v = try risky(n) catch (e) \"x\" end; return v;",
    );
    refused(
        "cannot leave a try value",
        "while true do let int v = try break; risky(n) catch (e) 1 end; done return 1;",
    );
    refused(
        "'return' may only stand at the end",
        "let int v = try if n > 1 do return 3; fi risky(n) catch (e) 1 end; return v;",
    );
    refused(
        "ends without an expression",
        "let int v = try risky(n) catch (e) let int k = 1; end; return v;",
    );
    refused(
        "gives void",
        "let v = try nothing() catch (e) nothing() end; return 1;",
    );
    refused(
        "no body of this try gives a value",
        "let int v = try throw! new Error(\"a\"); catch (e) throw! new Error(\"b\"); end; return v;",
    );
    refused(
        "is a statement and gives no value",
        "let int v = try { risky(n); } catch (e) { 7; }; return v;",
    );
    refused(
        "takes no braces",
        "do try { return risky(n); } catch (e) { return 7; }",
    );
    refused(
        "one attempt",
        "do try readch n; catch (e) return 1; end return 2;",
    );
    refused(
        "write 'do try … end'",
        "try risky(n); catch (e) return 1; end return 2;",
    );
    refused(
        "nothing uses the value",
        "return try try risky(n) catch (e) 1 end; 5 catch (e) 2 end;",
    );
    refused(
        "E_BORROW",
        "let C c = try let mut C t = new C(); borrow! t catch (e) new C() end; return c.x;",
    );
    refused(
        "E_MOVED",
        "let mut C a = new C(); let C c = try take! a catch (e) new C() end; return c.x + a.x;",
    );
    refused(
        "unbound name k",
        "let int v = try let int k = risky(1); k catch (e) k end; return v;",
    );
}
