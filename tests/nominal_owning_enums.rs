//! Enums that own objects, arrays or themselves (atto-spec decision
//! 2027-01-01-enums-own-their-fields): a variant takes its fields, `match` on a
//! name lends them, and `match take! name` moves them into the arm.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run};

const COMMON: &str = r#"
define class Box as
  pub let int value;
  pub constructor(int value) { self.value = value; }
  pub grow(): void { set self.value <- self.value + 1; }
end
define class OneItem as
  pub let Option<Box> item;
  pub constructor(int n) { self.item = Some(new Box(n)); }
end
define enum Shape { Empty, One { box: Box }, Many { items: Array<int>, tag: String } }
define enum Tree<T> { Leaf, Node { left: Tree<T>, value: T, right: Tree<T> } }
define enum Json { Null, Num { n: int }, Str { s: String }, List { items: Array<Json> } }
define enum Chain { End, Link { box: Box, next: Option<Chain> } }
define enum Poll<T> { Ready { value: T }, Pending }
define enum Res { Ok { box: Box }, Err }
fnc keep(mut Box b): Box { return b; }
fnc show(Box b): int { return b.value; }
fnc area(Shape s): int {
  return match s over
    on Empty -> 0,
    on One { box } -> box.value,
    on Many { items, tag } -> items.size + tag.length
  end;
}
fnc insert(mut Tree<int> tree, int key): Tree<int> {
  return match take! tree over
    on Leaf -> Tree<int>.Node { left: Tree<int>.Leaf, value: key, right: Tree<int>.Leaf },
    on Node { left, value, right } -> key < value
      ? Tree<int>.Node { left: insert(take! left, key), value: value, right: right }
      : Tree<int>.Node { left: left, value: value, right: insert(take! right, key) }
  end;
}
fnc total(Tree<int> tree): int {
  return match tree over on Leaf -> 0, on Node { left, value, right } -> total(left) + value + total(right) end;
}
fnc depth(Tree<int> tree): int {
  match tree over
    on Leaf -> { return 0; }
    on Node { left, right } -> { val int a = depth(left); val int b = depth(right); return 1 + (a > b ? a : b); }
  end
}
"#;
fn program(declarations: &str, body: &str) -> String {
    format!("{COMMON}{declarations}\npub fnc main(): int {{ {body} }}")
}
fn accept(declarations: &str, body: &str, expected: i64) {
    assert_eq!(run(&program(declarations, body)), Some(expected), "{body}");
}
fn refuse(declarations: &str, body: &str, message: &str) {
    let error = compile(&program(declarations, body)).expect_err(body);
    assert!(error.contains(message), "{declarations}{body}\n{error}");
}

#[test]
fn objects_and_arrays_move_into_a_variant_and_are_read_back() {
    accept(
        "",
        "val b = new Box(5); val s = Shape.One { box: take! b }; return area(s) + area(s);",
        10,
    );
    accept(
        "",
        r#"val s = Shape.Many { items: [1, 2, 3], tag: "ab" }; return area(s) * 10 + area(Shape.Empty);"#,
        50,
    );
    // The same lent value can be read again inside an arm.
    accept(
        "",
        "val s = Shape.One { box: new Box(5) }; return match s over on One { box } -> show(box) + area(s), on _ -> 0 end;",
        10,
    );
    accept(
        "",
        "val s = Shape.One { box: new Box(5) }; return match s over on One as r -> r.box.value + show(r.box), on _ -> 0 end;",
        10,
    );
    // `return` ends the local, so its name is enough, as in `Some`.
    accept(
        "fnc pick(int n): Shape { val b = new Box(6); val Array<int> xs = [1, 2]; return n == 1 ? Shape.One { box: b } : Shape.Many { items: xs, tag: \"\" }; }",
        "return area(pick(1)) * 10 + area(pick(0));",
        62,
    );
}

#[test]
fn an_enum_can_contain_itself() {
    accept(
        "",
        "let mut Tree<int> tree = Tree.Leaf;
         for (let int i = 0; i < 7; i++) { set tree <- insert(take! tree, Integer.mod(i * 5, 7)); }
         return total(tree) * 10 + depth(tree);",
        215,
    );
    accept(
        "fnc size(Json j): int {
           match j over
             on Null -> { return 1; }
             on Num { n } -> { return n; }
             on Str { s } -> { return s.length; }
             on List { items } -> { let int sum = 0; for (let int i = 0; i < items.size; i++) { set sum <- sum + size(items.get(i)); } return sum; }
           end
         }",
        r#"val j = Json.List { items: [Json.Num { n: 4 }, Json.Str { s: "abc" }, Json.List { items: [Json.Num { n: 5 }] }, Json.Null] }; return size(j);"#,
        13,
    );
    accept(
        "fnc len(Chain c): int {
           match c over
             on End -> { return 0; }
             on Link { box, next } -> { match next over on Some(rest) -> { return box.value + len(rest); } on None -> { return box.value; } end }
           end
         }",
        "val c = Chain.Link { box: new Box(1), next: Some(Chain.Link { box: new Box(2), next: None }) }; return len(c);",
        3,
    );
    // Two enums that contain each other.
    accept(
        "define enum Term { Lit { n: int }, Paren { e: Sum } }
         define enum Sum { Only { t: Term }, Add { l: Term, r: Term } }
         fnc sum(Sum e): int { return match e over on Only { t } -> term(t), on Add { l, r } -> term(l) + term(r) end; }
         fnc term(Term t): int { return match t over on Lit { n } -> n, on Paren { e } -> sum(e) end; }",
        "val e = Sum.Add { l: Term.Lit { n: 2 }, r: Term.Paren { e: Sum.Only { t: Term.Lit { n: 3 } } } }; return sum(e);",
        5,
    );
}

#[test]
fn a_match_that_takes_gives_the_fields_to_the_arm() {
    accept(
        "fnc open(mut Shape s): Box { return match take! s over on One { box } -> box, on _ -> new Box(0) end; }",
        "val s = Shape.One { box: new Box(5) }; val b = open(take! s); return b.value;",
        5,
    );
    accept(
        "",
        "let int r = 0; val s = Shape.One { box: new Box(5) };
         match take! s over on One { box } -> { val Box k = keep(take! box); set r <- k.value; } on _ -> { } end
         return r;",
        5,
    );
    // A fresh value has no other owner, so matching it takes it.
    accept(
        "fnc make(): Shape { return Shape.One { box: new Box(3) }; }",
        "return match make() over on One { box } -> keep(take! box).value, on _ -> 0 end;",
        3,
    );
    accept(
        "",
        "val s = Shape.One { box: new Box(5) }; return match take! s over on One { box } when box.value > 4 -> box.value, on _ -> 0 end;",
        5,
    );
    // Fields that the arm does not name are dropped with the value.
    accept(
        "",
        r#"let int n = 0;
         for (let int i = 0; i < 200; i++) { val s = Shape.Many { items: [1, 2, 3], tag: "ab" }; match take! s over on Many { tag } -> { set n <- n + tag.length; } on _ -> { } end }
         return n;"#,
        400,
    );
    // `Option` follows the same rule.
    accept(
        "",
        "let Option<Box> o = Some(new Box(9)); match take! o over on Some(b) -> { val k = keep(take! b); return k.value; } on None -> { return 0; } end",
        9,
    );
}

/// A scalar is copied out of the value, so such an arm holds nothing of it.
#[test]
fn an_arm_that_only_copies_fields_lends_nothing() {
    accept(
        "define enum Tagged { Bare, With { n: int, box: Box } }
         fnc eat(mut Tagged t): int { return 3; }",
        "let Tagged t = Tagged.With { n: 4, box: new Box(1) }; let int r = 0;
         match t over on With { n } -> { set r <- n + eat(take! t); } on Bare -> { } end return r;",
        7,
    );
    accept(
        "define enum Tagged { Bare, With { n: int, box: Box } }",
        "let Tagged t = Tagged.With { n: 4, box: new Box(1) }; let int r = 0;
         match t over on With { n } -> { set t <- Tagged.With { n: 5, box: new Box(2) }; set r <- n; } on Bare -> { } end
         match t over on With { n } -> { set r <- r + n; } on Bare -> { } end return r;",
        9,
    );
}

#[test]
fn fields_arrays_and_generic_copies_hold_owning_enums() {
    accept(
        "define class Holder as
           let Tree<int> tree;
           pub constructor() { self.tree = Tree<int>.Leaf; }
           pub put(int v): void { let Tree<int> old = take! self.tree; set self.tree <- Tree<int>.Leaf; set self.tree <- insert(take! old, v); }
           pub sum(): int { return total(self.tree); }
           pub top(): int { return match self.tree over on Leaf -> 0, on Node { value } -> value end; }
         end",
        "val h = new Holder(); h.put(7); h.put(8); return h.sum() * 10 + h.top();",
        157,
    );
    accept(
        "",
        r#"let mut Array<Shape> a = new Array<Shape>(); a.add(Shape.One { box: new Box(4) });
         val s = Shape.Many { items: [1, 2], tag: "q" }; a.add(take! s);
         let int n = 0; for (let int i = 0; i < a.size; i++) { set n <- n + area(a[i]); } return n;"#,
        7,
    );
    accept(
        "",
        "val p = Poll.Ready { value: new Box(3) }; val q = Poll<Box>.Pending;
         return match p over on Ready { value } -> value.value, on Pending -> 0 end + match q over on Ready { value } -> 9, on Pending -> 1 end;",
        4,
    );
    // Arms named like a built-in outcome lend as well.
    accept(
        "",
        "val r = Res.Ok { box: new Box(5) }; let int n = 0;
         match r over on Ok { box } -> { set n <- box.value; } on Err -> { } end
         match r over on Ok { box } -> { set n <- n + box.value; } on Err -> { } end
         return n;",
        10,
    );
    // Plain enums stay values inside an owning one.
    accept(
        "define enum Color { Red, Green }
         define enum Pair { Both { a: int, b: String }, None_ }
         define enum Outer { In { shape: Shape, c: Color, p: Pair }, Out }",
        r#"val o = Outer.In { shape: Shape.One { box: new Box(8) }, c: Color.Green, p: Pair.Both { a: 1, b: "xy" } };
         return match o over on In { shape, c, p } -> area(shape) * 100 + (c eq Color.Green ? 10 : 0) + match p over on Both { a, b } -> a + b.length, on None_ -> 0 end, on Out -> 0 end;"#,
        813,
    );
}

#[test]
fn a_lent_or_moved_value_is_refused() {
    let one = "let Shape s = Shape.One { box: new Box(5) };";
    for (body, message) in [
        // Building a variant takes the value, so a name alone is not enough.
        (
            "val b = new Box(5); val t = Shape.One { box: b }; return 0;",
            "E_BORROW",
        ),
        (
            "val b = new Box(5); val t = Shape.One { box: take! b }; return b.value;",
            "E_MOVED",
        ),
        (
            "val b = new Box(5); val c = Chain.Link { box: take! b, next: Some(Chain.Link { box: take! b, next: None }) }; return 0;",
            "E_MOVED",
        ),
        // A match on a name only lends.
        (
            "match s over on One { box } -> { val k = keep(take! box); } on _ -> { } end return 0;",
            "E_BORROW",
        ),
        (
            "val h = new OneItem(5); match h.item over on Some(b) -> { val k = keep(take! b); } on None -> { } end return 0;",
            "E_BORROW",
        ),
        (
            "val h = new OneItem(5); match take! h.item over on Some(b) -> { } on None -> { } end \
             match take! h.item over on Some(b) -> { } on None -> { } end return 0;",
            "E_MOVED: field h.item was moved",
        ),
        (
            "match s over on One { box } -> { box.grow(); } on _ -> { } end return 0;",
            "E_BORROW",
        ),
        (
            "match s over on One { box } -> { set s <- Shape.Empty; return box.value; } on _ -> { return 0; } end",
            "E_BORROW",
        ),
        (
            "match s over on One { box } -> { val t = take! s; return box.value; } on _ -> { return 0; } end",
            "E_BORROW",
        ),
        (
            "let Box k = new Box(1); match s over on One { box } -> { set k <- box; } on _ -> { } end set s <- Shape.Empty; return k.value;",
            "E_BORROW",
        ),
        // A match that takes ends the use of the name.
        (
            "val int k = match take! s over on One { box } -> 1, on _ -> 0 end; return area(s);",
            "E_MOVED",
        ),
        (
            "match take! s over on One { box } -> { val a = keep(take! box); val b = keep(take! box); } on _ -> { } end return 0;",
            "E_MOVED",
        ),
        (
            "let int i = 0; while i < 2 do match take! s over on One { box } -> { set i <- i + 1; } on _ -> { } end done return i;",
            "owner move",
        ),
        (
            "return match take! s over on One as r -> r.box.value, on _ -> 0 end;",
            "E_BORROW: `as`",
        ),
        (
            "return match take! s over on One { box } when show(take! box) > 4 -> 1, on _ -> 0 end;",
            "match guard",
        ),
        ("val t = Shape.Empty; return s eq t ? 1 : 0;", "E_EQUALITY"),
    ] {
        refuse("", &format!("{one} {body}"), message);
    }
    refuse(
        "fnc steal(Shape s): Box { return match s over on One { box } -> box, on _ -> new Box(0) end; }",
        "return 0;",
        "E_BORROW",
    );
    refuse(
        "",
        "let mut Array<Shape> a = new Array<Shape>(); val s = Shape.Empty; a.add(s); return 0;",
        "E_BORROW",
    );
}

#[test]
fn impossible_and_unowned_fields_are_refused() {
    refuse(
        "define enum Bad { A { next: Bad } }",
        "return 0;",
        "no value of it can be made",
    );
    refuse(
        "define enum Bad { A { f: Future<int> }, B }",
        "return 0;",
        "enum fields are",
    );
    refuse(
        "define enum Bad { A { f: Array<Future<int>> }, B }",
        "return 0;",
        "E_",
    );
}

#[test]
fn a_class_field_can_start_as_a_variant() {
    // With and without a constructor, and a fresh value for every object.
    accept(
        "define class Hold as pub let Tree<int> tree = Tree.Leaf; pub let int n = 0; \
           pub add(int key): void { set self.n <- self.n + 1; set self.tree <- insert(Tree.Leaf, key); } end",
        "val a = new Hold(); val b = new Hold(); a.add(3); a.add(4); \
         return total(a.tree) * 100 + total(b.tree) * 10 + a.n;",
        402,
    );
    accept(
        "define class Hold as pub let Shape shape = Shape.Empty; pub let Poll<int> poll = Poll<int>.Ready { value: 7 }; \
           pub let Option<Json> json = None; pub let int n; \
           pub constructor(int n) { self.n = n; } end",
        "val h = new Hold(3); val p = h.poll; \
         return area(h.shape) * 100 + h.n * 10 + (match p over on Ready { value } -> value, on Pending -> 0 end);",
        37,
    );
    // A field of the variant may be a variant, a negative number or `None`.
    accept(
        "define enum Color as Red, Green end \
         define enum Pair<A, B> { Both { left: A, right: B } } \
         define class Hold as pub let Pair<Poll<Color>, int> pair = Pair.Both { left: Poll.Ready { value: Color.Green }, right: -5 }; \
           pub let Chain chain = Chain.End; pub let double d = 1.5; end",
        "val h = new Hold(); return match h.pair over on Both { left, right } -> \
           (match left over on Ready { value } -> value == Color.Green ? 9 : 1, on Pending -> 2 end) + right end;",
        4,
    );
    // A parameter with the name of the enum does not hide it from the default.
    accept(
        "define class Hold as pub let Tree<int> tree = Tree.Leaf; pub let int n; pub constructor(int Tree) { self.n = Tree; } end",
        "val h = new Hold(8); return h.n + total(h.tree);",
        8,
    );
}

#[test]
fn a_default_variant_has_the_type_of_its_field() {
    let hold =
        |ty: &str, init: &str| format!("define class Hold as pub let {ty} field = {init}; end");
    for (ty, init, message) in [
        (
            "Tree<int>",
            "Shape.Empty",
            "field initializer type mismatch",
        ),
        (
            "Tree<int>",
            "Tree<bool>.Leaf",
            "field initializer type mismatch",
        ),
        ("Tree<int>", "Tree.Nothing", "unknown enum variant Nothing"),
        ("Poll<int>", "Poll.Ready", "field count"),
        (
            "Poll<int>",
            "Poll.Ready { value: true }",
            "a field of a default variant is",
        ),
        (
            "Shape",
            "Shape.One { box: new Box(1) }",
            "a field of a default variant is",
        ),
        (
            "Poll<int>",
            "Poll.Ready { other: 1 }",
            "enum variant Ready field",
        ),
        ("Tree<int>", "7", "unsupported field initializer"),
    ] {
        refuse(&hold(ty, init), "val h = new Hold(); return 0;", message);
    }
}

#[test]
fn a_fresh_variant_without_type_arguments_is_owned() {
    accept(
        "",
        "val t = insert(insert(Tree.Leaf, 3), 4); val u = insert(Tree<int>.Leaf, 5); return total(t) * 10 + total(u);",
        75,
    );
    // A local with the name of the enum is an object, and its field is a loan.
    refuse(
        "define class Hold as pub let Tree<int> Leaf = Tree.Leaf; end",
        "val Tree = new Hold(); val t = insert(Tree.Leaf, 3); return 0;",
        "cannot consume a borrowed value",
    );
}

#[test]
fn parentheses_around_the_fields_change_nothing() {
    accept("", "return area(Shape.One({ box: new Box(7) }));", 7);
    accept(
        "",
        "return area(Shape.Many({ tag: \"ab\", items: [1, 2, 3], }));",
        5,
    );
    accept(
        "",
        "return total(Tree<int>.Node({ left: Tree<int>.Leaf, value: 4, right: Tree<int>.Leaf }));",
        4,
    );
    accept(
        "",
        "val p = Poll.Ready({ value: 9 }) with <T=int>; return match p over on Ready { value } -> value, on Pending -> 0 end;",
        9,
    );
    // Like the form without parentheses, it takes its fields.
    refuse(
        "",
        "val Box b = new Box(1); val s = Shape.One({ box: b }); return show(b);",
        "E_",
    );
    refuse(
        "",
        "return area(Shape.One({ other: 1 }));",
        "enum variant One field",
    );
    refuse(
        "",
        "return area(Shape.One({ box: new Box(1), box: new Box(2) }));",
        "E_DUPLICATE",
    );
    refuse(
        "",
        "return area(Shape.One({ box: new Box(1) }, 2));",
        "expected )",
    );
    refuse("", "return show({ value: 1 });", "expected");
}

#[test]
fn a_list_can_end_with_a_comma() {
    accept(
        "",
        "val Array<int> few = [1, 2, 3,]; return few.size * 10 + few.get(2);",
        33,
    );
    accept(
        "",
        "return area(Shape.Many({ tag: \"\", items: [1,] }));",
        1,
    );
    refuse(
        "",
        "val Array<int> none = [,]; return none.size;",
        "expected",
    );
    refuse(
        "",
        "val Array<int> two = [1,,]; return two.size;",
        "expected",
    );
}

#[test]
fn a_match_may_take_an_optional_error() {
    let declarations = "fnc thrown(rebind Option<Error> reason): int {
      match take! reason over on Some(e) -> { throw! e; } on None -> { return 21; } end
    }
    fnc length(rebind Option<Error> reason): int {
      return match take! reason over on Some(e) -> e.message.length, on None -> 1 end;
    }";
    accept(
        declarations,
        "try { return thrown(Some(new Error(\"stop\"))); } catch (e) { return thrown(None) + e.message.length * length(Some(new Error(\"four\"))) + length(None) + 4; }",
        42,
    );
    refuse(
        "",
        "val Option<Error> reason = Some(new Error(\"stop\")); match reason over on Some(e) -> { throw! e; } on None -> { } end return 0;",
        "E_BORROW",
    );
}
