//! Receivers of class methods in the nominal front end: the written forms, the
//! writable receiver worked out from the body, and overloads. Accepted programs
//! are compiled to a native object, linked with a checked record host and run.
use std::{
    fs,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

/// Records with a fixed schema, field count and writable-field mask. A call that
/// breaks its record's contract aborts, so it can't pass for a guest failure.
const HOST: &str = r#"
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
struct record { int64_t schema, count, mask, field[64]; };
static struct record records[256];
static int64_t used;
static struct record *find(int64_t handle) {
    if (handle < 1 || handle > used) abort();
    return &records[handle - 1];
}
int64_t ores_record_region_begin(void) { return 0; }
int64_t ores_record_region_end(void) { return 0; }
int64_t atto_native_stack_limit_v1(void) { return 0; }
int64_t ores_record_new_mutable(int64_t schema, int64_t count, const int64_t *values, int64_t mask) {
    if (used == 256 || count < 0 || count > 64) abort();
    struct record *made = &records[used++];
    made->schema = schema; made->count = count; made->mask = mask;
    for (int64_t i = 0; i < count; i++) made->field[i] = values[i];
    return used;
}
int64_t ores_record_new(int64_t schema, int64_t count, const int64_t *values) {
    return ores_record_new_mutable(schema, count, values, 0);
}
int64_t ores_record_check(int64_t handle, int64_t schema) {
    if (find(handle)->schema != schema) abort();
    return 0;
}
int64_t ores_record_check_shape(int64_t handle, int64_t schema, int64_t count) {
    if (find(handle)->count != count) abort();
    return ores_record_check(handle, schema);
}
int64_t ores_record_get(int64_t handle, int64_t schema, int64_t index) {
    ores_record_check(handle, schema);
    if (index < 0 || index >= find(handle)->count) abort();
    return find(handle)->field[index];
}
typedef struct { int64_t value; int64_t status; } OresRecordField;
OresRecordField ores_record_read(int64_t handle, int64_t schema, int64_t fields, int64_t field) {
    OresRecordField read = {0, 0};
    read.status = fields < 0 ? ores_record_check(handle, schema) : ores_record_check_shape(handle, schema, fields);
    if (!read.status) read.value = ores_record_get(handle, schema, field);
    return read;
}
int64_t ores_record_set(int64_t handle, int64_t schema, int64_t index, int64_t value) {
    ores_record_check(handle, schema);
    if (index < 0 || index >= find(handle)->count) abort();
    if (!(find(handle)->mask >> index & 1)) abort();
    find(handle)->field[index] = value;
    return 0;
}
int32_t oreslang_nominal_entry_v1(int64_t *);
int main(void) {
    int64_t value = -77;
    if (oreslang_nominal_entry_v1(&value) != 0) return 9;
    printf("%lld\n", (long long)value);
    return 0;
}
"#;

fn scratch() -> std::path::PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let directory = std::env::temp_dir().join(format!(
        "atto-nominal-receivers-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&directory).unwrap();
    directory
}

fn compile(source: &str) -> Result<Vec<u8>, String> {
    let directory = scratch();
    let path = directory.join("guest.atto");
    fs::write(&path, source).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("emit-hosted-nominal-object-v1")
        .arg(&path)
        .output()
        .unwrap();
    fs::remove_dir_all(&directory).unwrap();
    if out.status.success() {
        return Ok(out.stdout);
    }
    assert!(out.stdout.is_empty(), "rejected source wrote an object");
    Err(String::from_utf8_lossy(&out.stderr).into_owned())
}

#[track_caller]
fn returns(source: &str, expected: i64) {
    let object = compile(source).unwrap_or_else(|error| panic!("{source}\n{error}"));
    let directory = scratch();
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
    assert!(out.status.success(), "{source}\nexit {:?}", out.status);
    let value = String::from_utf8(out.stdout).unwrap();
    assert_eq!(value.trim(), expected.to_string(), "{source}");
}

#[track_caller]
fn rejected(source: &str, message: &str) {
    let error = compile(source).expect_err(source);
    assert!(error.contains(message), "{source}\n{error}");
}

/// Either the object is held by a read-only loan or its place is fixed.
const NEEDS_WRITE: [&str; 2] = [
    "E_BORROW: a readonly loan cannot acquire exclusive authority",
    "E_MUTABILITY: exclusive loan requires writable object authority",
];

#[track_caller]
fn denied(source: &str) {
    let error = compile(source).expect_err(source);
    assert!(
        NEEDS_WRITE.iter().any(|message| error.contains(message)),
        "{source}\n{error}"
    );
}

/// One counter whose `bump` is written as `method`, bumped by 2 and then 5.
fn counter(method: &str) -> String {
    format!(
        "define class Counter as
           pub let int count = 0;
           {method}
         end
         pub fnc main(): int {{
           val mut c = new Counter();
           c.bump(2);
           c.bump(5);
           return c.count;
         }}"
    )
}

#[test]
fn every_receiver_form_writes_the_same_object() {
    for method in [
        "pub bump(int by): void { set self.count <- self.count + by; return; }",
        "pub bump(mut self)(int by): void { set self.count <- self.count + by; return; }",
        "pub bump(mut self, int by): void { set self.count <- self.count + by; return; }",
        "pub bump(mut this)(int by): void { set this.count <- this.count + by; return; }",
    ] {
        returns(&counter(method), 7);
    }
}

#[test]
fn a_renamed_receiver_replaces_self() {
    rejected(
        &counter("pub bump(mut this)(int by): void { set self.count <- by; return; }"),
        "unbound name self",
    );
    rejected(
        &counter("pub bump(mut this)(int this): void { return; }"),
        "duplicate",
    );
    // In a single list, `this` can only be a parameter without a type.
    assert!(compile(&counter("pub bump(mut this, int by): void { return; }")).is_err());
}

#[test]
fn a_written_read_only_receiver_is_checked() {
    for method in [
        "pub bump(self)(int by): void { set self.count <- by; return; }",
        "pub bump(self, int by): void { set self.count <- by; return; }",
        "pub bump(this)(int by): void { set this.count <- by; return; }",
        "pub bump(self)(int by): void { self.put(by); return; }
         put(int by): void { set self.count <- by; return; }",
    ] {
        denied(&counter(method));
    }
}

#[test]
fn a_receiver_is_written_once() {
    for lists in [
        "(mut self)(mut self)",
        "(self)(self)",
        "(self)(mut self)",
        "(mut this)(mut self)",
        "(mut self)(mut this)",
        "(mut self)(mut self)(int by)",
        "(mut self)(mut self, int by)",
        "(mut self, mut self)",
        "(mut self, mut self, int by)",
    ] {
        assert!(
            compile(&format!(
                "define class Counter as pub bump{lists}: void {{ return; }} end
                 pub fnc main(): int {{ return 0; }}"
            ))
            .is_err(),
            "{lists}"
        );
    }
}

#[test]
fn the_receiver_itself_cannot_be_assigned() {
    rejected(
        &counter("pub bump(int by): void { set self <- new Counter(); return; }"),
        "set requires a rebindable scalar",
    );
}

/// `Outer` changes `Inner` only through its field and through other methods.
fn nested(field: &str, main: &str) -> String {
    format!(
        "define class Inner as
           pub let int n = 0;
           pub add(int by): void {{ set self.n <- self.n + by; return; }}
           pub read(): int {{ return self.n; }}
         end
         define class Outer as
           pub {field} Inner inner;
           pub direct(int by): void {{ self.inner.add(by); return; }}
           pub indirect(int by): void {{ self.direct(by); return; }}
           pub read(): int {{ return self.inner.read(); }}
         end
         {main}"
    )
}

#[test]
fn writes_through_objects_and_methods_reach_the_caller() {
    let main = "pub fnc main(): int {
        val mut o = new Outer(new Inner());
        o.direct(3);
        o.indirect(4);
        return o.read();
      }";
    returns(&nested("val mut", main), 7);
    denied(&nested("final", main));
    denied(&nested("val", main));
}

#[test]
fn a_read_only_borrow_admits_only_methods_that_change_nothing() {
    let main = |call: &str| {
        nested(
            "val mut",
            &format!(
                "fnc look(Outer o): int {{ {call} }}
                 pub fnc main(): int {{
                   val mut o = new Outer(new Inner());
                   o.direct(6);
                   return look(o);
                 }}"
            ),
        )
    };
    returns(&main("return o.read();"), 6);
    denied(&main("o.direct(1); return 0;"));
    denied(&main("o.indirect(1); return 0;"));
}

#[test]
fn recursive_methods_settle_on_one_receiver() {
    let source = |look: &str| {
        format!(
            "define class Walk as
               pub let int seen = 0;
               pub even(int n): int {{ if n == 0 do return self.seen; fi return self.odd(n - 1); }}
               pub odd(int n): int {{
                 set self.seen <- self.seen + 1;
                 if n == 0 do return 0 - 1; fi
                 return self.even(n - 1);
               }}
               pub down(int n): int {{ if n == 0 do return self.seen; fi return self.down(n - 1); }}
             end
             fnc look(Walk w): int {{ return {look}; }}
             pub fnc main(): int {{
               val mut w = new Walk();
               val int walked = w.even(6);
               return walked * 10 + look(w);
             }}"
        )
    };
    returns(&source("w.down(9)"), 33);
    denied(&source("w.even(2)"));
}

#[test]
fn the_receiver_is_not_part_of_the_overload() {
    let forms = |name: &str, body: &str, arg: &str| {
        let lead = if arg.is_empty() { "" } else { ", " };
        [
            format!("pub {name}({arg}): void {{ {body} }}"),
            format!("pub {name}(mut self)({arg}): void {{ {body} }}"),
            format!("pub {name}(mut self{lead}{arg}): void {{ {body} }}"),
            format!(
                "pub {name}(mut this)({arg}): void {{ {} }}",
                body.replace("self", "this")
            ),
        ]
    };
    let none = forms("x", "set self.count <- self.count + 1; return;", "");
    let one = forms("x", "set self.count <- self.count + n; return;", "int n");
    // Every pair of forms coexists at different argument counts.
    let mut classes = String::new();
    let mut body = String::new();
    for (index, (first, second)) in none
        .iter()
        .flat_map(|first| one.iter().map(move |second| (first, second)))
        .enumerate()
    {
        classes +=
            &format!("define class C{index} as pub let int count = 0; {first} {second} end\n");
        body += &format!(
            "val mut c{index} = new C{index}(); c{index}.x(); c{index}.x(41);
             if c{index}.count != 42 do return {}; fi\n",
            index + 1
        );
    }
    returns(
        &format!("{classes} pub fnc main(): int {{ {body} return 0; }}"),
        0,
    );
    // Every pair of forms at the same argument count is one method twice.
    std::thread::scope(|scope| {
        for same in [&none, &one] {
            for index in 0..same.len() {
                scope.spawn(move || {
                    for other in index..same.len() {
                        rejected(
                            &format!(
                                "define class Counter as pub let int count = 0; {} {} end
                                 pub fnc main(): int {{ return 0; }}",
                                same[index], same[other]
                            ),
                            "duplicate callable",
                        );
                    }
                });
            }
        }
    });
}

#[test]
fn constructors_take_no_receiver() {
    for formals in [
        "(mut self)(int n)",
        "(mut self, int n)",
        "(self)",
        "(mut this)(int n)",
    ] {
        assert!(
            compile(&format!(
                "define class Counter as
                   pub let int count;
                   pub constructor{formals} {{ set self.count <- 1; }}
                 end
                 pub fnc main(): int {{ return 0; }}"
            ))
            .is_err(),
            "{formals}"
        );
    }
}

#[test]
fn an_interface_says_which_methods_may_write() {
    let source = |contract: &str, body: &str| {
        format!(
            "define interface Step as step{contract}(int by): int; end
             define class Counter implements Step as
               pub let int count = 1;
               pub step(int by): int {{ {body} }}
             end
             fnc drive(mut Step s): int {{ return s.step(4); }}
             pub fnc main(): int {{
               val mut Step s = new Counter();
               return drive(borrow! mut s);
             }}"
        )
    };
    let write = "set self.count <- self.count + by; return self.count;";
    returns(&source("(mut self)", write), 5);
    returns(&source("(mut this)", write), 5);
    returns(&source("", "return self.count + by;"), 5);
    rejected(
        &source("", write),
        "interface implementation signature mismatch",
    );
    rejected(
        &source("(self)", write),
        "interface implementation signature mismatch",
    );
}

const PARTS: &str = "define class Item as
  pub let mut int n = 1;
  pub put(mut self)(int v): int { set self.n <- self.n + v; return self.n; }
  pub get(): int { return self.n; }
end
define class Pack as
  pub let mut int n = 2;
  pub let mut Item a = new Item();
  pub let mut Item b = new Item();
  pub put(int v): int { set self.n <- self.n + v; return self.n; }
  pub own(int v): int { return self.a.put(self.n + self.b.put(v)); }
end
fnc look(Item i): int { return i.n; }
fnc both(mut Item i, int v): int { return i.put(v); }
fnc pair(mut Item i, mut Item j): int { return i.put(j.put(1)); }
fnc beside(Item i, int v): int { return i.n * 10 + v; }
";

/// atto-spec language/field-sensitive-borrow-effects-v1.md, rule 1: different
/// fields of one object do not overlap.
#[test]
fn a_call_that_changes_one_field_leaves_the_others_free() {
    for (body, expected) in [
        ("return p.a.put(p.n);", 3),
        ("return p.a.put(p.b.n);", 2),
        ("return p.a.put(p.b.get());", 2),
        ("return p.a.put(look(p.b));", 2),
        ("return p.a.put(look(borrow! p.b));", 2),
        // 1 + (1 + 5), and then `b` is free again in the same argument.
        ("return p.a.put(p.b.put(5) + p.b.n) + p.b.n;", 19),
        ("return p.own(4);", 8),
        ("return both(borrow! p.a, p.n);", 3),
        ("return pair(borrow! p.a, borrow! p.b) * 10 + p.b.n;", 32),
        // The loan ends with the call.
        (
            "p.a.put(p.n); return p.a.put(p.a.get() - p.a.n) + p.put(1);",
            -1,
        ),
        (
            "p.a.put(p.n); const int now = p.a.n; return p.a.put(now) + p.put(1);",
            9,
        ),
    ] {
        let source =
            format!("{PARTS} pub fnc main(): int {{ let mut Pack p = new Pack(); {body} }}");
        if expected < 0 {
            rejected(&source, "E_BORROW");
        } else {
            returns(&source, expected);
        }
    }
}

#[test]
fn a_call_that_changes_a_field_keeps_that_field_and_the_whole_object() {
    for body in [
        "return p.a.put(p.a.n);",
        "return p.a.put(p.a.get());",
        "return p.a.put(p.a.put(1));",
        "return p.a.put(look(p.a));",
        "return p.a.put(p.put(1));",
        "return p.a.put(p.own(1));",
        "return p.put(p.n);",
        "return p.put(p.a.n);",
        "return p.a.put(look(take! p.a));",
        "return both(borrow! p.a, p.a.n);",
        "return pair(borrow! p.a, borrow! p.a);",
        // `b` is lent to the outer call, and the argument would change it.
        "return p.a.put(beside(p.b, p.b.put(1)));",
        "return p.a.put(beside(borrow! p.b, p.b.put(1)));",
    ] {
        let source =
            format!("{PARTS} pub fnc main(): int {{ let mut Pack p = new Pack(); {body} }}");
        rejected(&source, "E_BORROW");
    }
}

/// A number that was read is a copy, so the rest of the expression may change the
/// object that it came from. A loan of the object still lasts until the call ends.
#[test]
fn a_finished_read_does_not_hold_the_object() {
    let program = |body: &str| {
        format!(
            "{PARTS}
             fnc two(int v, mut Item i): int {{ return v * 100 + i.put(1); }}
             pub fnc main(): int {{ let mut Pack p = new Pack(); let mut Item i = new Item(); {body} }}"
        )
    };
    for (body, expected) in [
        ("return i.n * 100 + i.put(1);", 102),
        ("return two(i.n, borrow! i);", 102),
        ("return two(p.a.n, borrow! p.a) + p.put(0);", 104),
        ("return p.n * 100 + p.a.put(p.n + p.b.n) + p.put(1);", 207),
    ] {
        returns(&program(body), expected);
    }
    for body in [
        "return beside(i, i.put(1));",
        "return beside(p.a, p.a.put(1));",
        "return i.put(i.n + i.put(1));",
    ] {
        rejected(&program(body), "E_BORROW");
    }
}

/// An object that a call returns has no name, so a loan of a part of it would have
/// no owner. Its numbers, text and sizes can still be read.
#[test]
fn a_part_of_an_unnamed_object_is_read_and_not_lent() {
    let program = |body: &str| {
        format!(
            "define class Due as pub val int ticks; pub val String name; pub val Array<int> list; end
             define class Box as pub val Due due; end
             define class Crate as pub val Box b; end
             fnc f(): Box {{ return new Box(new Due(7, \"abc\", [1, 2])); }}
             fnc g(): Crate {{ return new Crate(f()); }}
             fnc sum(Array<int> all): int {{ let int s = 0; for (const x of all) {{ set s <- s + x; }} return s; }}
             fnc ticks(Due due): int {{ return due.ticks; }}
             pub fnc main(): int {{ {body} }}"
        )
    };
    // `parts_of_the_message.atto` runs such reads; the host here has no arrays.
    for body in [
        "return f().due.ticks;",
        "return f().due.name.length;",
        "return f().due.list.size;",
        "return g().b.due.ticks;",
        "val Box b = f(); return sum(b.due.list) + ticks(b.due);",
    ] {
        compile(&program(body)).unwrap_or_else(|error| panic!("{body}\n{error}"));
    }
    for body in [
        "return sum(f().due.list);",
        "return ticks(f().due);",
        "return sum(g().b.due.list);",
        "return sum(new Box(new Due(7, \"abc\", [1, 2])).due.list);",
        "return f().due.list.get(0);",
        "return f().due.list[0];",
        "let int s = 0; for (const x of f().due.list) { set s <- s + x; } return s;",
    ] {
        rejected(&program(body), "E_BORROW_AMBIGUOUS");
    }
}
