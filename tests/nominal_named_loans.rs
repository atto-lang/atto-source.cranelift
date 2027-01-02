//! A named loan ends at its last use, not at the end of its block (atto-spec,
//! "inferred lifetimes"). Each refused program differs from an accepted one only
//! in a later use that keeps the loan open.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};

const COMMON: &str = r#"
define class Box as
  pub let int value;
  pub constructor(int value) { self.value = value; }
  pub grow(): void { set self.value <- self.value + 1; }
end
define enum Shape { Empty, One { box: Box } }
fnc show(Box b): int { return b.value; }
fnc grow(mut Box b): void { b.grow(); }
fnc eat(rebind Box b): int { return b.value; }
susp fnc show_later(Box b): int { return b.value; }
fnc fail(bool now): int { if now do throw! new Error("x"); fi return 0; }
"#;
fn program(body: &str) -> String {
    let kind = if body.contains("await") {
        "susp fnc"
    } else {
        "fnc"
    };
    format!("{COMMON}pub {kind} main(): int {{ {body} }}")
}
fn accept(body: &str, expected: i64) {
    assert_eq!(run(&program(body)), Some(expected), "{body}");
}
fn refuse(body: &str) {
    let error = match compile(&program(body)) {
        Ok(_) => panic!("accepted: {body}"),
        Err(error) => error.to_string(),
    };
    let ownership = [
        "loan",
        "borrow",
        "moved",
        "owner move",
        "E_MOVED",
        "E_BORROW",
    ];
    assert!(
        ownership.iter().any(|word| error.contains(word)),
        "{body}\n{error}"
    );
}

#[test]
fn the_owner_can_move_after_the_last_use_of_a_loan() {
    accept(
        "val a = new Box(4); val v = borrow! a; val int n = show(v); return n * 10 + eat(take! a);",
        44,
    );
    refuse("val a = new Box(4); val v = borrow! a; val int n = eat(take! a); return n + show(v);");
}

#[test]
fn a_changing_loan_ends_before_the_owner_is_read() {
    accept(
        "val a = new Box(4); val v = borrow! mut a; grow(borrow! mut v); return show(a);",
        5,
    );
    refuse(
        "val a = new Box(4); val v = borrow! mut a; val int n = show(a); grow(borrow! mut v); return n;",
    );
}

#[test]
fn a_loan_of_a_loan_keeps_the_owner_lent() {
    accept(
        "val a = new Box(4); val v = borrow! a; val w = borrow! v; val int n = show(w); return n + eat(take! a);",
        8,
    );
    refuse(
        "val a = new Box(4); val v = borrow! a; val w = borrow! v; val int n = eat(take! a); return n + show(w);",
    );
}

#[test]
fn a_loan_with_two_possible_lenders_keeps_both_lent() {
    let pick = "val a = new Box(1); val b = new Box(2); let Box v <- b; \
                if show(a) > 5 do set v <- a; fi";
    accept(
        &format!("{pick} val int n = show(v); return n * 100 + eat(take! a) * 10 + eat(take! b);"),
        212,
    );
    refuse(&format!(
        "{pick} val int n = eat(take! a); return n + show(v);"
    ));
    refuse(&format!(
        "{pick} val int n = eat(take! b); return n + show(v);"
    ));
    refuse(&format!(
        "{pick} val w = borrow! v; val int n = eat(take! b); return n + show(w);"
    ));
}

#[test]
fn a_loan_used_in_a_later_round_stays_open() {
    accept(
        "val a = new Box(3); val v = borrow! a; let int i = 0; let int n = 0; \
         while i < 3 do set n <- n + show(v); set i <- i + 1; done return n + eat(take! a);",
        12,
    );
    refuse(
        "val a = new Box(3); val v = borrow! a; let int i = 0; let int n = 0; \
         while i < 3 do set n <- n + show(v); grow(borrow! mut a); set i <- i + 1; done return n;",
    );
}

/// A let object may borrow in one round of a loop and own its value in the next.
#[test]
fn a_loop_can_change_what_a_local_borrows() {
    let best = |round: &str, last: &str| {
        format!(
            "val a = new Box(1); val b = new Box(5); let Box v <- a; let int i = 0; let int n = 0; \
             while i < 3 do set n <- n + show(v); {round} set i <- i + 1; done {last}"
        )
    };
    accept(
        &best("if i eq 0 do set v <- b; fi", "return n * 10 + show(v);"),
        115,
    );
    accept(
        &best("set v <- new Box(2);", "return n * 10 + show(v);"),
        52,
    );
    accept(
        &best(
            "set v <- b;",
            "return n * 10 + eat(take! a) + eat(take! b);",
        ),
        116,
    );
    // v may hold either loan at the start of a round and after the loop.
    refuse(&best("set v <- b; set n <- eat(take! b);", "return n;"));
    refuse(&best(
        "if i eq 1 do set v <- b; fi",
        "set n <- eat(take! a); return n + show(v);",
    ));
    refuse(&best(
        "if i eq 1 do set v <- b; fi",
        "set n <- eat(take! b); return n + show(v);",
    ));
    refuse(&best(
        "set v <- new Box(2);",
        "set n <- eat(take! a); return n + show(v);",
    ));
    // It may borrow, so it cannot be moved.
    refuse(&best("set v <- new Box(2);", "return n + eat(take! v);"));
    // A local of the round is gone at the next.
    refuse(&best("val t = new Box(2); set v <- t;", "return n;"));
    // The chain a <- v <- w: what w borrows follows v.
    refuse(
        "val a = new Box(1); val b = new Box(5); let Box v <- a; let Box w <- a; let int i = 0; let int n = 0; \
         while i < 3 do set w <- v; set v <- b; set i <- i + 1; done \
         set n <- eat(take! b); return n + show(w);",
    );
}

#[test]
fn a_match_that_refills_an_owner_in_every_arm_keeps_it_filled() {
    let body = |last: &str| {
        format!(
            "let mut Box a = new Box(1); let int n = eat(take! a); \
             do match n over on 1 -> {{ set a <- new Box(4); }} on _ -> {{ {last} }} end return show(a);"
        )
    };
    accept(&body("set a <- new Box(5);"), 4);
    refuse(&body("set n <- 2;"));
}

#[test]
fn a_handler_and_a_cleanup_keep_the_loans_that_they_use() {
    accept(
        "val a = new Box(3); val v = borrow! a; let int n = show(v); \
         try { set n <- n + eat(take! a) + fail(true); } catch (e) { set n <- n + 1; } return n;",
        4,
    );
    refuse(
        "val a = new Box(3); val v = borrow! a; let int n = 0; \
         try { set n <- eat(take! a) + fail(true); } catch (e) { set n <- show(v); } return n;",
    );
    refuse(
        "val a = new Box(3); val v = borrow! a; let int n = 0; \
         try { set n <- eat(take! a); } finally { set n <- n + show(v); } return n;",
    );
    refuse(
        "val a = new Box(3); val v = borrow! a; let int n = 0; \
         defer { set n <- show(v); }; set n <- eat(take! a); return n;",
    );
}

/// A cleanup runs after several exits. A loan that is over on one of them is still
/// open on another, and the code after the cleanup continues only that one.
#[test]
fn a_cleanup_cannot_touch_an_owner_that_is_lent_on_one_way_into_it() {
    let body = |cleanup: &str, last: &str| {
        format!(
            "let mut Box a = new Box(3); val v = borrow! a; let int n = 0; \
             try {{ set n <- 1; }} catch (e) {{ }} finally {{ {cleanup} }} {last}"
        )
    };
    accept(&body("a.grow();", "return n * 10 + show(a);"), 14);
    refuse(&body("a.grow();", "return show(v);"));
    refuse(&body("set a <- new Box(7);", "return show(v);"));
    refuse(&body("set n <- eat(take! a);", "return n + show(v);"));
    // On the way out of the throw, v borrows a local that is gone.
    let left = |last: &str| {
        format!(
            "val a = new Box(3); let Box v <- a; let int n = 0; \
             try {{ if n > 5 do val t = new Box(1); set v <- t; throw! new Error(\"x\"); fi }} \
             finally {{ set n <- eat(take! a); }} {last}"
        )
    };
    accept(&left("return n;"), 3);
    refuse(&left("return n + show(v);"));
}

#[test]
fn a_loan_lent_to_an_awaited_call_ends_after_it() {
    // Only compiled: the small test host cannot wait for a call.
    let body = "val a = new Box(3); val v = borrow! a; val int n = await show_later(v); return n + eat(take! a);";
    if let Err(error) = compile(&program(body)) {
        panic!("{body}\n{error}");
    }
    refuse(
        "val a = new Box(3); val v = borrow! a; \
         val int n = eat(take! a); return n + await show_later(v);",
    );
}

#[test]
fn a_loan_of_an_enum_field_keeps_the_enum_lent() {
    accept(
        "val s = Shape.One { box: new Box(3) }; let int n = 0; \
         match s over on One { box } -> { val v = borrow! box; set n <- show(v); } on _ -> { } end \
         match take! s over on One { box } -> { set n <- n * 10 + eat(take! box); } on _ -> { } end return n;",
        33,
    );
    refuse(
        "val s = Shape.One { box: new Box(3) }; let int n = 0; \
         match s over on One { box } -> { val v = borrow! box; \
           match take! s over on One as r -> { set n <- 1; } on _ -> { } end \
           set n <- n + show(v); } on _ -> { } end return n;",
    );
}

#[test]
fn a_loan_of_an_element_keeps_the_array_lent() {
    accept(
        "val mut Array<Box> items = new Array<Box>(); items.add(new Box(3)); items.add(new Box(4)); val v = borrow! items[0]; val int n = show(v); \
         items.add(new Box(9)); return n * 10 + show(items[2]);",
        39,
    );
    refuse(
        "val mut Array<Box> items = new Array<Box>(); items.add(new Box(3)); items.add(new Box(4)); val v = borrow! items[0]; \
         items.add(new Box(9)); return show(v);",
    );
}

#[test]
fn a_loop_over_a_borrowed_array_keeps_it_lent() {
    let numbers = "let mut b = new Array<int>(); b.add(1); b.add(2); let a <- b; let int n = 0;";
    accept(
        &format!(
            "{numbers} for (val x of a) {{ set n <- n + x; }} b.add(3); return n * 10 + b[2];"
        ),
        33,
    );
    refuse(&format!(
        "{numbers} for (val x of a) {{ b.add(x); }} return n;"
    ));
    refuse(&format!(
        "{numbers} for (val x of a) {{ set n <- n + x; }} b.add(3); return n + a[0];"
    ));
}

#[test]
fn the_step_of_a_for_starts_where_the_body_ends() {
    // The body fills `a` again, so the step may use it.
    accept(
        "let mut a = new Box(4); let int n = eat(take! a); \
         for (let int i = 0; i < 3; set i <- i + show(a)) { set a <- new Box(1); set n <- n + 10; } return n;",
        34,
    );
    // A `continue` can skip that.
    refuse(
        "let mut a = new Box(4); let int n = eat(take! a); \
         for (let int i = 0; i < 3; set i <- i + show(a)) { if n > 20 { continue; } set a <- new Box(1); } return n;",
    );
    // The step runs again after the next body.
    refuse(
        "let mut a = new Box(4); let int n = 0; \
         for (let int i = 0; i < 3; set i <- i + eat(take! a)) { set n <- n + 1; } return n;",
    );
    // `c` borrows `b` when the step runs.
    refuse(
        "let mut a = new Box(4); let mut b = new Box(5); let int n = 0; let c <- a; \
         for (let int i = 0; i < 3; set n <- n + show(c)) { set i <- i + 1; set c <- b; b.grow(); } return n;",
    );
}

/// Nothing can use the array of the round before, so a round frees it. Without
/// that the loops here run out of arrays.
#[test]
fn a_round_refills_an_array_that_was_moved_before_the_loop() {
    let start = "let mut Array<int> xs = [1, 2]; let Array<int> gone = take! xs; \
                 let int n = gone.size; let int i = 0;";
    let fill = "set xs <- [i, 7]; set n <- n + xs[1];";
    for rounds in [
        format!("for (let int k = 0; k < 3000; k++) {{ {fill} }}"),
        format!("while i < 3000 do set i <- i + 1; {fill} done"),
        // A `continue` goes to the step, which frees the array too.
        format!(
            "for (let int k = 0; k < 3000; k++) {{ {fill} if k > 3 {{ continue; }} set i <- 1; }}"
        ),
    ] {
        accept(&format!("{start} {rounds} return n;"), 2 + 7 * 3000);
        // The loop may have had no round.
        refuse(&format!("{start} {rounds} return n + xs.size;"));
        refuse(&format!(
            "{start} {} return n;",
            rounds.replace(fill, &format!("set n <- xs.size; {fill}"))
        ));
    }
    // The last array is still there after a `break`.
    accept(
        &format!(
            "{start} loop {{ set i <- i + 1; {fill} if i > 3000 {{ break; }} }} return n + xs[0];"
        ),
        2 + 7 * 3001 + 3001,
    );
    let each = format!("for (const g of gone) {{ {fill} }}");
    accept(&format!("{start} {each} return n + gone.size;"), 18);
    // Two names, and one of them has moved again at the end of the round.
    accept(
        &format!(
            "{start} let mut Array<int> ys = take! gone; let Array<int> last = take! ys; \
             while i < 3000 do set i <- i + 1; {fill} set ys <- take! xs; set n <- n + ys.size; done \
             return n + last.size;"
        ),
        2 + 9 * 3000 + 2,
    );
}
