//! `@CallOnly` classes: a name that holds one can only receive a method call.
#[path = "support/nominal_guest.rs"]
#[allow(dead_code)]
mod nominal_guest;
use nominal_guest::{compile, run};

const BLOCK: &str = r#"
define class Log as
  let int total;
  pub constructor() { self.total = 0; }
  pub add(mut self)(int n): void { self.total = self.total + n; return; }
  pub sum(): int { return self.total; }
end
@CallOnly
define pub class Block as
  val int id;
  let int calls;
  pub constructor(int id) { self.id = id; self.calls = 0; }
  pub before(mut self)(int n): void { self.note(n); return; }
  note(mut self)(int n): void { self.calls = self.calls + n; return; }
  pub seen(): int { return self.calls; }
end
define class Plain as
  pub val int id;
  pub constructor(int id) { self.id = id; }
end
fnc keep(Block other): int { return other.seen(); }
fnc give(rebind Block other): int { return other.seen(); }
fnc block(int id, (Block) => int body): int { return body(new Block(id)); }
"#;

fn program(more: &str) -> String {
    format!("{BLOCK}{more}")
}

/// Every program must be refused by the rule itself, not by another one.
fn refused(programs: impl IntoIterator<Item = String>) {
    let wrong: Vec<_> = programs
        .into_iter()
        .filter_map(|more| match compile(&program(&more)) {
            Ok(_) => Some(format!("{more}: accepted")),
            Err(why) if why.contains("E_CALL_ONLY") => None,
            Err(why) => Some(format!("{more}: {why}")),
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_direct_call_works_everywhere_in_its_own_block() {
    let source = program(
        r#"
fnc outer(Block b): int {
  val int first = b.seen();
  val int inner = block(2, { b -> return b.seen() + 2; });
  if first == 0; do return b.seen() + inner; fi
  return 0;
}
pub fnc main(): int {
  let mut b = new Block(1);
  b.before(20);
  for (let int i = 0; i < 2; set i <- i + 1) do b.before(10); done
  val int seen = b.seen();
  set b <- new Block(2);
  return seen + b.seen() + block(3, { b -> return b.seen(); }) + outer(new Block(4)) + keep(new Block(5));
}"#,
    );
    assert_eq!(run(&source), Some(42));
}

#[test]
fn every_second_way_to_the_object_is_refused() {
    let mut programs = Vec::new();
    for bad in [
        "val x = b;",
        "val x = borrow! b;",
        "val x = take! b;",
        "val x = share! b;",
        "val int x = b.id;",
        "val x = keep(b);",
        "val x = keep(borrow! b);",
        "val x = give(take! b);",
        "val c = new Block(2); set b <- c;",
        "val x = Array.of(b);",
        "val x = Some(take! b);",
        "val fnc() => int x = || -> b.seen();",
        "val int x = block(2, { |Block c| -> return b.seen(); });",
    ] {
        programs.push(format!(
            "pub fnc main(): int {{ let mut b = new Block(1); {bad} return 0; }}"
        ));
    }
    refused(programs);
}

#[test]
fn a_parameter_has_the_same_rule() {
    let mut programs = Vec::new();
    for bad in ["return b.id;", "return keep(b);", "val x = b; return 0;"] {
        programs.push(format!(
            "pub fnc main(): int {{ return block(1, {{ |Block b| -> {bad} }}); }}"
        ));
        programs.push(format!(
            "fnc use_it(Block b): int {{ {bad} }} pub fnc main(): int {{ return use_it(new Block(1)); }}"
        ));
    }
    programs.push(
        "fnc same(rebind Block b): Block { return b; } pub fnc main(): int { return 0; }".into(),
    );
    refused(programs);
}

#[test]
fn nothing_can_keep_the_object() {
    let programs = [
        "define class Holder as val Block b; pub constructor() { self.b = new Block(1); } end",
        "define enum Maybe { Has { block: Block }, Nothing }",
        "fnc find(): Option<Block> { return Some(new Block(1)); }",
        "fnc all(): int { val list = Array.of(new Block(1)); return list.size; }",
        "@CallOnly define class Mark as val int id; pub constructor() { self.id = 1; } pub show(): int { return self.id; } end fnc shared(Shared<Mark> m): int { return m.show(); }",
    ];
    refused(programs.map(|bad| format!("{bad} pub fnc main(): int {{ return 0; }}")));
}

#[test]
fn the_class_cannot_let_its_object_out() {
    let programs = [
        "@CallOnly define class C as pub val int id; pub constructor() { self.id = 1; } end",
        "@CallOnly define class C as val int id; pub constructor() { self.id = 1; } pub me(): C { return self; } end",
        "@CallOnly define class C as val int id; pub constructor() { self.id = 1; } pub me(): int { return peek(self); } end fnc peek(C c): int { return 1; }",
        "@CallOnly define class C as val int id; pub constructor() { self.id = 1; } end impl C as pub mtd me(): C { return self; } end",
        "@CallOnly define struct C as int id; end",
        "@CallOnly define enum C as A, B end",
        "define interface Named as id(): int; end @CallOnly define class C implements Named as pub constructor() { } pub id(): int { return 1; } end",
        "@CallOnly fnc helper(): int { return 1; }",
    ];
    refused(programs.map(|bad| format!("{bad} pub fnc main(): int {{ return 0; }}")));
    for bad in ["@callonly", "@Callonly", "@CallOnly @CallOnly"] {
        let source = format!(
            "{bad} define class C as pub constructor() {{ }} end pub fnc main(): int {{ return 0; }}"
        );
        assert!(compile(&source).is_err(), "{bad}");
    }
}

#[test]
fn an_ordinary_class_is_as_before() {
    let source = program(
        "pub fnc main(): int { val p = new Plain(21); val int a = p.id; return a + p.id; }",
    );
    assert_eq!(run(&source), Some(42));
}
