//! `inverted` keeps ordinary object code and stores the objects in columns
//! (atto-spec chapter 27).
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::{compile, run, run_package};

const PARTICLE: &str = "define inverted class Particle as
  pub let int x;
  pub let int v;
  pub val int id;
  pub constructor(int x, int v, int id) { self.x = x; self.v = v; self.id = id; }
  pub step(mut self)(int dt): void { self.x = self.x + self.v * dt; return; }
  pub energy(): int { return self.v * self.v; }
  pub twice(): int { return self.energy() * 2; }
end
";
const POINT: &str = "define inverted struct Point as
  let x: int;
  let y: int;
end
";

fn check(source: &str, expected: i64) {
    assert_eq!(run(source), Some(expected), "{source}");
}
fn rejects(source: &str, message: &str) {
    let error = compile(source).expect_err(source);
    assert!(error.contains(message), "{message}\n{source}\n{error}");
}
fn particles(main: &str) -> String {
    format!(
        "{PARTICLE}pub fnc main(): int {{ const mut ps = new InvertedArray<Particle>(); {main} }}"
    )
}
fn points(main: &str) -> String {
    format!("{POINT}pub fnc main(): int {{ const mut ps = new InvertedArray<Point>(); {main} }}")
}

#[test]
fn methods_run_on_stored_rows() {
    check(
        &particles(
            "ps.push(new Particle(1, 2, 7)); ps.push(new Particle(10, 3, 8));
             ps[0].step(5); ps[1].step(1);
             return ps[0].x * 10000 + ps[1].x * 100 + ps[1].twice() + ps[0].id;",
        ),
        111_325,
    );
}

#[test]
fn loops_read_and_change_rows() {
    check(
        &particles(
            "for (let int i = 0; i < 5; i++) { ps.push(new Particle(i, i + 1, i)); }
             for (borrow! mut p of ps) { if (p.id == 3) { continue; } p.step(10); }
             let int sum = 0;
             for (const p of ps) { set sum <- sum + p.x; if (p.id == 3) { break; } }
             for (borrow! mut p: Particle in ps) { p.x = p.x + 1; }
             return sum * 1000 + ps[4].x;",
        ),
        // 10 + 21 + 32 + 3 = 66; 4 + 50 + 1 = 55
        66_055,
    );
}

#[test]
fn rows_pass_to_functions_like_objects() {
    check(
        &format!(
            "{PARTICLE}
             fnc speed(Particle p): int {{ return p.v; }}
             fnc gap(Particle a, int scale, Particle b): int {{ return (b.x - a.x) * scale; }}
             fnc push(mut Particle p, int by): void {{ p.x = p.x + by; p.step(1); return; }}
             pub fnc main(): int {{
               const mut ps = new InvertedArray<Particle>();
               ps.push(new Particle(1, 2, 7)); ps.push(new Particle(10, 3, 8));
               const lone = new Particle(100, 9, 1);
               push(borrow! ps[1], 5);
               val named = gap(b: ps[1], a: ps[0], scale: 2);
               return speed(ps[1]) * 1000000 + gap(ps[0], 1, lone) * 1000 + named * 10 + speed(lone);
             }}"
        ),
        // x1 = 10 + 5 + 3 = 18; named 34; gap 99
        3_099_349,
    );
}

#[test]
fn structs_use_literals_and_positional_rows() {
    check(
        &points(
            "ps.push(Point { y: 2, x: 1 }); ps.push(3, 4);
             ps.set(0, x, 9); ps.set(1, Point { x: 5, y: 6 }); ps[0] = Point { x: ps[0].x, y: 7 };
             ps[1].y++;
             return ps.get(0, x) * 1000 + ps[0].y * 100 + ps[1].x * 10 + ps[1].y;",
        ),
        9757,
    );
}

#[test]
fn impl_and_outside_methods_apply_to_rows() {
    check(
        &format!(
            "{POINT}
             impl Point as
               pub mtd total(): int {{ return self.x + self.y; }}
               pub mtd shift(mut self)(int by): void {{ self.x = self.x + by; return; }}
             end
             pub mtd (self: Point) scaled(int by): int {{ return self.total() * by; }}
             pub fnc main(): int {{
               const mut ps = InvertedArray<Point>.with_capacity(4);
               ps.push(1, 2); ps.push(3, 4);
               for (borrow! mut p of ps) {{ p.shift(10); }}
               return ps[0].total() * 1000 + ps[1].scaled(2);
             }}"
        ),
        13_034,
    );
}

#[test]
fn an_ordinary_class_can_be_stored_in_columns() {
    let program = |collection: &str| {
        format!(
            "define class Cell as
               pub let int n; pub val String name; pub val bool live;
               pub constructor(int n, String name, bool live) {{ self.n = n; self.name = name; self.live = live; }}
               pub grow(mut self)(int by): void {{ if (self.live) {{ self.n = self.n + by; }} return; }}
             end
             pub fnc main(): int {{
               const mut cells = new {collection}<Cell>();
               cells.add(new Cell(1, \"ab\", true)); cells.add(new Cell(2, \"cdef\", false));
               for (borrow! mut c of cells) {{ c.grow(5); }}
               let int sum = 0;
               for (const c of cells) {{ set sum <- sum * 100 + c.n * 10 + c.name.length; }}
               return sum * 10 + cells.size;
             }}"
        )
    };
    let rows = run(&program("Array"));
    assert_eq!(rows, Some(62_242));
    assert_eq!(run(&program("InvertedArray")), rows);
}

#[test]
fn snapshots_are_detached_objects() {
    check(
        &particles(
            "ps.push(new Particle(1, 2, 7));
             const mut a = ps.snapshot(0); val b = ps[0].snapshot();
             a.step(100); ps[0].step(1);
             const mut whole = new Array<int>(); whole.add(b.x);
             ps.push(take! a);
             return ps[1].x * 100 + ps[0].x * 10 + whole[0];",
        ),
        20_131,
    );
}

#[test]
fn erase_swap_moves_the_last_row() {
    check(
        &points(
            "ps.push(1, 10); ps.push(2, 20); ps.push(3, 30);
             ps.erase_swap(0); val n = ps.size; ps.push(4, 40); ps.erase_swap(2);
             return n * 100000 + ps[0].x * 10000 + ps[0].y * 100 + ps[1].y + ps.size;",
        ),
        233_022,
    );
}

#[test]
fn insert_and_remove_at_keep_the_order() {
    // Each digit is one row.
    let digits =
        "let int all = 0; for (const p of ps) { set all <- all * 10 + p.x + p.y - 7; } return all;";
    for (edits, expected) in [
        (
            "ps.insert(0, 1, 7); ps.insert(1, 2, 7); ps.insert(0, 3, 7); ps.insert(1, 4, 7);",
            3412,
        ),
        (
            "for (let int i = 1; i < 7; i++) { ps.insert(i - 1, i, 7); } ps.remove_at(0); ps.remove_at(2); ps.remove_at(3);",
            235,
        ),
        (
            "for (let int i = 1; i < 7; i++) { ps.insert(0, Point { x: i, y: 7 }); } ps.insert(2, ps.snapshot(5));",
            6_514_321,
        ),
        ("ps.push(1, 7); ps.remove_at(0); ps.insert(0, 2, 7);", 2),
    ] {
        check(&points(&format!("{edits} {digits}")), expected);
    }
    for edit in [
        "insert(3, 1, 7)",
        "insert(-1, 1, 7)",
        "remove_at(2)",
        "remove_at(-1)",
    ] {
        let source = points(&format!(
            "ps.push(1, 7); ps.push(2, 7); ps.{edit}; return 1;"
        ));
        assert_eq!(run(&source), None, "{source}");
    }
    for edit in ["ps.insert(0);", "ps.insert(0, 1);", "ps.remove_at();"] {
        assert!(compile(&points(&format!("{edit} return 0;"))).is_err());
    }
    rejects(
        &points("for (const p of ps) { ps.remove_at(0); } return 0;"),
        "E_BORROW",
    );
    rejects(
        &format!(
            "{POINT}fnc change(InvertedArray<Point> ps): void {{ ps.insert(0, 1, 2); }} pub fnc main(): int {{ return 0; }}"
        ),
        "E_BORROW",
    );
}

/// Seven rows, and the digits of their ids in the order they have after `edits`.
fn rows_by(edits: &str) -> String {
    format!(
        "define inverted class Row as
  pub let int id; pub let String name; pub let double weight; pub let bool gone;
end
fnc broken(Row r): int {{ if (r.id == 5) {{ throw new Error(\"no key\"); }} return r.id; }}
fnc by_id(Row r): int {{ return r.id; }}
pub fnc main(): int {{
  const mut rows = new InvertedArray<Row>();
  rows.sort_by_key(|r| -> r.id);
  rows.push(1, \"\u{10000}\", 0.0, true); rows.push(2, \"\u{e000}\", -0.0, false);
  rows.push(3, \"ab\", 0.0 / 0.0, true); rows.push(4, \"a\", -1.0 / 0.0, true);
  rows.push(5, \"\u{e9}\", 1.0 / 0.0, false); rows.push(6, \"ab\", 0.0 / 0.0, false); rows.push(7, \"\", 0.0, true);
  {edits}
  let int all = 0;
  for (const r of rows) {{ set all <- all * 10 + r.id; }}
  return all;
}}"
    )
}

#[test]
fn rows_are_sorted_by_a_key() {
    for (edits, expected) in [
        ("rows.sort_by_key(|r| -> r.name);", 7_436_521),
        ("rows.sort_by_key(|r| -> r.weight);", 4_217_536),
        ("rows.sort_by_key(|r| -> r.gone);", 2_561_347),
        ("rows.sort_by_key(|r| -> 0 - r.id);", 7_654_321),
        (
            "rows.sort_by_key(|Row r| -> r.gone); rows.sort_by_key(by_id);",
            1_234_567,
        ),
        (
            "const int base = 3; rows.sort_by_key(|r|: int -> { const int far = r.id - base; return far * far; });",
            3_241_567,
        ),
        (
            "try { rows.sort_by_key(|r| -> 0 - broken(r)); } catch (e) { rows.erase_swap(0); }",
            723_456,
        ),
    ] {
        check(&rows_by(edits), expected);
    }
    for (edits, message) in [
        ("rows.sort_by_key(5);", "E_SORT_KEY"),
        ("rows.sort_by_key(|a, b| -> 1);", "E_FUNCTION_TYPE"),
        ("rows.sort_by_key(susp |r| -> r.id);", "E_SORT_KEY"),
        ("const x = rows.sort_by_key(|r| -> r.id);", "E_SORT_KEY"),
        ("rows.sort_by_key(|r| -> new Array<int>());", "E_SORT_KEY"),
        (
            "for (const r of rows) { rows.sort_by_key(|q| -> q.id); }",
            "E_BORROW",
        ),
        (
            "const qs = new InvertedArray<Row>(); qs.sort_by_key(|r| -> r.id);",
            "E_MUTABILITY",
        ),
        (
            "rows.sort_by_key(|r|: int -> { r.id = 4; return 1; });",
            "E_BORROW",
        ),
    ] {
        rejects(&rows_by(edits), message);
    }
}

#[test]
fn rows_with_equal_keys_keep_their_order() {
    let source = points(
        "let int seed = 12345;
         for (let int i = 0; i < 60; i++) {
           set seed <- Integer.rem(seed * 1103515245 + 12345, 2147483648);
           ps.push(Integer.rem(seed, 7), i);
         }
         ps.sort_by_key(|p| -> p.x);
         for (let int i = 1; i < ps.size; i++) {
           if (ps[i - 1].x > ps[i].x || (ps[i - 1].x == ps[i].x && ps[i - 1].y > ps[i].y)) { return 0; }
         }
         return ps.size;",
    );
    check(&source, 60);
}

#[test]
fn columns_that_grow_are_read_where_they_are_now() {
    check(
        &format!(
            "{PARTICLE}
             fnc grow(mut InvertedArray<Particle> ps, int by): int {{
               let int before = ps[0].x;
               ps[0].x = before + 1;
               for (let int i = 0; i < by; i++) {{
                 val x = ps[0].x; val last = ps.size;
                 ps.push(new Particle(x, 1, last));
                 ps[last].step(x);
                 ps[0].x = ps[0].x + 1;
               }}
               return before * 10000 + ps[0].x * 100 + ps.size;
             }}
             pub fnc main(): int {{
               const mut ps = new InvertedArray<Particle>();
               ps.push(new Particle(3, 2, 0));
               ps[0].step(1);
               val int seen = grow(borrow! mut ps, 9);
               let int sum = 0;
               for (const p of ps) {{ set sum <- sum + p.x; }}
               return seen * 1000 + sum + ps[9].id;
             }}"
        ),
        // x: 5, then 6 to 15 in row 0; the rows added are 2 * (6 + .. + 14).
        (5 * 10_000 + 15 * 100 + 10) * 1000 + 15 + 180 + 9,
    );
}

#[test]
fn function_values_and_columns_go_together() {
    // What a lambda captures is read like a field, but of no declared class.
    check(
        &format!(
            "{PARTICLE}
             fnc total(InvertedArray<Particle> ps, (fnc(int) => int) f): int {{
               let int sum = 0;
               for (let int i = 0; i < ps.size; i++) {{ set sum <- sum + f(ps[i].x); }}
               return sum;
             }}
             pub fnc main(): int {{
               const mut ps = new InvertedArray<Particle>();
               for (let int i = 0; i < 4; i++) {{ ps.push(new Particle(i, 1, i)); }}
               val int by = ps[3].x; val bool up = true;
               return total(borrow! ps, |int n| -> up ? n * by : n) * 100
                 + total(borrow! ps, |n| -> n + 1);
             }}"
        ),
        18 * 100 + 10,
    );
}

#[test]
fn a_method_body_decides_whether_a_row_is_written() {
    let source = |main: &str| {
        format!(
            "define inverted class Ball as
               pub let int x;
               pub constructor(int x) {{ self.x = x; }}
               pub twice(): int {{ return self.x * 2; }}
               pub move(int by): void {{ self.x = self.x + by; return; }}
               pub jump(): void {{ self.move(100); return; }}
             end
             impl Ball as pub mtd shrink(mut me)(int by): void {{ me.x = me.x - by; return; }} end
             define class World as
               val mut InvertedArray<Ball> balls;
               pub constructor() {{ self.balls = new InvertedArray<Ball>(); }}
               pub add(int x): void {{ self.balls.push(new Ball(x)); return; }}
               pub tick(): void {{
                 for (borrow! mut b of self.balls) {{ b.jump(); }}
                 self.balls[0].shrink(1);
                 return;
               }}
               pub sum(): int {{
                 let int total = 0;
                 for (const b of self.balls) {{ set total <- total + b.twice(); }}
                 return total;
               }}
             end
             pub fnc main(): int {{ {main} }}"
        )
    };
    check(
        &source("const mut w = new World(); w.add(1); w.add(2); w.tick(); return w.sum();"),
        404,
    );
    rejects(
        &source("const w = new World(); w.tick(); return w.sum();"),
        "E_MUTABILITY",
    );
    rejects(
        &source(
            "const mut bs = new InvertedArray<Ball>(); for (const b of bs) { b.jump(); } return 0;",
        ),
        "E_BORROW",
    );
}

#[test]
fn generic_classes_and_structs() {
    check(
        "define inverted class Pair<T, U> as
           pub let T first;
           pub let U second;
           pub constructor(T first, U second) { self.first = first; self.second = second; }
           pub replace(mut self)(rebind T first): void { self.first = take! first; return; }
           pub unused(T a, T b): T { return a + b; }
         end
         impl Pair<T, U> as pub mtd get(): T { return self.first; } end
         pub fnc main(): int {
           const mut ints = new InvertedArray<Pair<int, bool>>();
           const mut flags = new InvertedArray<Pair<bool, int>>();
           for (let int i = 0; i < 4; i++) {
             ints.push(new Pair<int, bool>(i, i > 1));
             flags.push(new Pair<bool, int>(i == 3, i * 10));
           }
           for (borrow! mut p of ints) { if (p.second) { const int next = p.first + 100; p.replace(next); } }
           let int sum = 0;
           for (const p of ints) { set sum <- sum + p.first; }
           for (const p of flags) { if (p.first) { set sum <- sum + p.second * 1000; } }
           return sum + ints[1].get() * 100000;
         }",
        130_206,
    );
}

#[test]
fn a_struct_has_type_parameters() {
    check(
        "define inverted struct Entry<K, V> implements Show as
           pub let K key;
           pub let V value;
           pub int count;
         end
         define interface Show as show(): int; end
         impl Entry<K, V> as pub mtd show(): int { return self.count; } end
         define struct Two<T> as { pub let T a; pub let T b; }
         pub mtd (self: Two<T>) ready(): bool { return true; }
         fnc made<T>(T key): Entry<T, int> { return Entry<T, int> { key: take! key, value: 4, count: 5 }; }
         fnc rows<K>(InvertedArray<Entry<K, double>> es): int { return es.size; }
         fnc fill<T>(mut InvertedArray<Two<T>> ts, T value, int n): void {
           for (let int i = 0; i < n; i++) { ts.push(copy! value, copy! value); }
           return;
         }
         pub fnc main(): int {
           const mut es = new InvertedArray<Entry<String, double>>();
           es.push(\"b\", 1.5, 1);
           es.push(Entry<String, double> { count: 2, value: 0.5, key: \"a\" });
           for (borrow! mut e of es) { e.value = e.value * 2.0; }
           let int answer = 0;
           if (es[0].key == \"b\" && es[1].value == 1.0) { set answer <- es[1].show(); }
           const two = Two<bool> { a: true, b: false };
           if (two.a && two.ready()) { set answer <- answer + 10 * rows(es); }
           const mut ts = new InvertedArray<Two<int>>();
           fill(borrow! mut ts, 3, 4);
           const entry = made(\"k\");
           return answer + 100 * (entry.value + entry.count) + 1000 * ts.size + 10000 * ts[3].b;
         }",
        34_922,
    );
    for (main, message) in [
        (
            "const p = Two { a: 1, b: 2 };",
            "E_GENERIC: write the type arguments",
        ),
        ("const p = Two<int, int> { a: 1, b: 2 };", "E_GENERIC"),
        ("const p = Two<int> { a: 1, b: true };", "type mismatch"),
        (
            "const p = Two<int> { a: 1 };",
            "field b of Two<int> has no value",
        ),
        ("const p = new Two<int>(1, 2);", "E_STRUCT"),
    ] {
        rejects(
            &format!(
                "define struct Two<T> as pub let T a; pub let T b; end pub fnc main(): int {{ {main} return 0; }}"
            ),
            message,
        );
    }
}

#[test]
fn rows_as_a_default_field_in_a_program_of_several_files() {
    let world = "use namespace world;
define pub inverted class Ball as pub let int x; end
define pub class Table<T> as
  pub let mut InvertedArray<T> rows = new InvertedArray<T>();
  let int kind;
  pub constructor(int kind) { self.kind = kind; }
  pub kind_of(): int { return self.kind; }
end";
    let main = "import class Ball, Table from \"./world.atto\";
pub fnc main(): int {
  const mut t = new Table<Ball>(7); t.rows.push(3); t.rows.push(4);
  return t.kind_of() * 100 + t.rows[0].x * 10 + t.rows[1].x;
}";
    assert_eq!(run_package(main, &[("world.atto", world)]), Some(734));
}

#[test]
fn a_struct_with_type_parameters_is_imported() {
    let shapes = "use namespace shapes;
        define pub inverted struct Duo<A, B> as pub let A a; pub let B b; end";
    let source = "import struct Duo from \"./shapes.atto\";
        pub fnc main(): int {
          const mut ds = new InvertedArray<Duo<int, String>>();
          ds.push(Duo<int, String> { a: 2, b: \"x\" });
          const d = Duo<bool, int> { a: true, b: 4 };
          return ds[0].a * 10 + d.b;
        }";
    assert_eq!(run_package(source, &[("shapes.atto", shapes)]), Some(24));
}

#[test]
fn a_missing_row_fails() {
    for main in [
        "return ps[1].x;",
        "return ps[0 - 1].x;",
        "ps[1].x = 4; return 0;",
        "ps.erase_swap(1); return 0;",
        "ps.set(1, Point { x: 1, y: 2 }); return 0;",
        "val p = ps[1]; return 0;",
        "val p = ps.snapshot(1); return 0;",
        "touch(ps[1]); return 0;",
        // The index sits beside the store, as in a bound row.
        "let int i = 1; touch(ps[i]); return 0;",
        "ps.erase_swap(0); return ps.get(0, x);",
        "val n = 0 - ps.size; val q = InvertedArray<Point>.with_capacity(n); return 0;",
    ] {
        let source = format!(
            "{POINT}fnc touch(Point p): void {{ return; }}
             pub fnc main(): int {{ const mut ps = new InvertedArray<Point>(); ps.push(1, 2); {main} }}"
        );
        assert_eq!(run(&source), None, "{main}");
    }
}

#[test]
fn each_operand_is_evaluated_once_and_in_order() {
    check(
        &format!(
            "define class Log as
               pub let int n = 0;
               pub next(mut self)(int d): int {{ self.n = self.n * 10 + d; return d; }}
             end
             {POINT}
             fnc sum(Point p, int k): int {{ return p.x + p.y + k; }}
             pub fnc main(): int {{
               const mut log = new Log();
               const mut ps = new InvertedArray<Point>();
               ps.push(Point {{ y: log.next(1), x: log.next(2) }});
               ps.push(log.next(3), log.next(4));
               ps[log.next(1)].x = log.next(5);
               val s = sum(ps[log.next(0)], log.next(6));
               return log.n * 100 + s * 10 + ps[1].x;
             }}"
        ),
        // 1 2 3 4 1 5 0 6; s = 2 + 1 + 6
        1_234_150_695,
    );
}

#[test]
fn a_constructor_may_use_the_object_it_builds() {
    check(
        "define inverted class Node as
           pub let int a; pub let int b = 3;
           pub constructor(int a) { self.a = a; self.grow(); }
           grow(mut self)(): void { self.a = self.a * self.b; self.b = 4; return; }
         end
         pub fnc main(): int {
           const mut ns = new InvertedArray<Node>();
           ns.push(new Node(5)); ns.push(new Node(ns[0].a));
           return ns[0].a * 1000 + ns[1].a * 10 + ns[1].b;
         }",
        15_454,
    );
}

#[test]
fn stores_live_in_fields_and_parameters() {
    check(
        &format!(
            "{PARTICLE}
             define class World as
               val mut InvertedArray<Particle> ps = new InvertedArray<Particle>();
               let int time = 0;
               pub add(mut self)(int x, int v): void {{ self.ps.push(new Particle(x, v, self.ps.size)); return; }}
               pub tick(mut self)(int dt): void {{
                 for (borrow! mut p of self.ps) {{ p.step(dt); }}
                 self.time = self.time + dt; return;
               }}
               pub sum(): int {{ return total(self.ps) + self.time; }}
             end
             fnc total(InvertedArray<Particle> ps): int {{
               let int sum = 0; for (const p of ps) {{ set sum <- sum + p.x; }} return sum;
             }}
             fnc fill(mut InvertedArray<Particle> ps): void {{ ps.push(new Particle(4, 0, 0)); return; }}
             pub fnc main(): int {{
               const mut world = new World(); world.add(1, 2); world.add(3, 4); world.tick(10);
               const mut own = new InvertedArray<Particle>(); fill(borrow! own); fill(borrow! own);
               return world.sum() * 100 + total(own);
             }}"
        ),
        7408,
    );
}

#[test]
fn enum_columns_and_interfaces() {
    check(
        "define enum Kind as Idle, Busy end
         define interface Sized as size_of(): int; end
         define inverted class Job implements Sized as
           pub let Kind kind; pub val int cost;
           pub constructor(Kind kind, int cost) { self.kind = kind; self.cost = cost; }
           pub size_of(): int { return self.cost; }
         end
         pub fnc main(): int {
           const mut jobs = new InvertedArray<Job>();
           jobs.push(new Job(Kind.Idle, 4)); jobs.push(new Job(Kind.Busy, 5));
           jobs[0].kind = Kind.Busy;
           let int busy = 0;
           for (const j of jobs) { if (j.kind == Kind.Busy) { set busy <- busy + j.size_of(); } }
           return busy;
         }",
        9,
    );
}

#[test]
fn conformance_programs_give_their_answers() {
    // The fixtures of contracts/dop-inverted-v1, with a public `main` and a
    // binding that may change its referent (local-binding-mutability-v1).
    let row = "define inverted struct Row as let value: int; token: int; end\n";
    let program = |body: &str| {
        format!(
            "{row}pub fnc main(): int {{
               const mut rows = InvertedArray<Row>.with_capacity(3);
               rows.push(7, 70); rows.push(19, 190); rows.erase_swap(0); {body} }}"
        )
    };
    assert_eq!(run(&program("return rows.get(0, token);")), Some(190));
    assert_eq!(
        run(&program("rows.push(42, 420); return rows.get(1, value);")),
        Some(42)
    );
    assert_eq!(run(&program("return rows.get(1, value);")), None);
}

#[test]
fn a_row_never_leaves_its_store() {
    for (declared, main) in [
        (
            "",
            "const mut a = new Array<int>(); val p = ps[0]; ps.push(1, 2); return p.x;",
        ),
        ("", "for (const p of ps) { ps.push(p.x, 2); } return 0;"),
        (
            "",
            "for (borrow! mut p of ps) { ps.erase_swap(0); } return 0;",
        ),
        (
            "fnc keep(Point p): Point { return p; }",
            "val q = keep(ps[0]); return q.x;",
        ),
        (
            "fnc eat(rebind Point p): int { return p.x; }",
            "return eat(ps[0]);",
        ),
        (
            "fnc eat(rebind Point p): int { return p.x; }",
            "return eat(take! ps[0]);",
        ),
        (
            "fnc two(mut Point a, mut Point b): void { return; }",
            "two(borrow! ps[0], borrow! ps[1]); return 0;",
        ),
        (
            "fnc make(): InvertedArray<Point> { return new InvertedArray<Point>(); }",
            "return make()[0].x;",
        ),
        ("", "val p = ps[0]; p.x = 3; return 0;"),
    ] {
        let source = format!(
            "{POINT}{declared}\npub fnc main(): int {{ const mut ps = new InvertedArray<Point>(); ps.push(1, 2); {main} }}"
        );
        assert!(compile(&source).is_err(), "{source}");
    }
    rejects(
        &format!(
            "{POINT}define class Box as val Point p; end
             pub fnc main(): int {{ const mut ps = new InvertedArray<Point>(); ps.push(1, 2);
               val b = new Box(ps[0]); return 0; }}"
        ),
        "E_INVERTED_ESCAPE",
    );
}

/// A `mut` parameter takes a loan or an owned object. Its body decides which
/// calls are possible, and a stored row can only be lent.
#[test]
fn rows_and_parameters_that_accept_ownership() {
    let source = |declared: &str, main: &str| {
        format!(
            "{POINT}{declared}\npub fnc main(): int {{ const mut ps = new InvertedArray<Point>(); ps.push(1, 2); {main} }}"
        )
    };
    let bump = "fnc bump(mut Point p): int { p.x = p.x + 10; return p.x; }
        fnc grow(mut InvertedArray<Point> all): int { all.push(7, 8); return all.size; }";
    check(
        &source(
            bump,
            "val a = bump(borrow! mut ps[0]); val b = bump(Point { x: 3, y: 4 });
             val c = grow(borrow! mut ps);
             return a * 10000 + b * 100 + c * 10 + ps[1].x - ps[0].x + 11;",
        ),
        111_327,
    );
    rejects(
        &source(
            "define class Box as val Point p; end
             fnc keep(mut Point p): Box { return new Box(take! p); }",
            "val b = keep(ps[0]); return b.p.x;",
        ),
        "E_OWNERSHIP",
    );
    rejects(
        &source(
            "fnc swap(rebind Point p): int { return p.x; }",
            "return swap(ps[0]);",
        ),
        "E_INVERTED_ESCAPE",
    );
}

#[test]
fn unsupported_layouts_are_named() {
    let main = "pub fnc main(): int { return 0; }";
    for (declared, message) in [
        ("define inverted actor A as end", "E_INVERTED_ACTOR"),
        ("define inverted enum E as A end", "E_INVERTED_SYNTAX"),
        ("define inverted interface I as end", "E_INVERTED_SYNTAX"),
        (
            "define inverted struct S as let x: int; end
          fnc f(Array<S> xs): void { return; }",
            "E_INVERTED_COLLECTION",
        ),
        (
            "define inverted struct S as xs: Array<int>; end",
            "E_INVERTED_FIELD",
        ),
        (
            "define inverted struct S as x: int; end define inverted struct T as s: S; end",
            "E_INVERTED_FIELD",
        ),
        (
            "define inverted class N as val N next; end",
            "E_INVERTED_FIELD",
        ),
        ("define inverted class N as end", "E_INVERTED_FIELD"),
        (
            "fnc f(InvertedArray<int> xs): void { return; }",
            "E_INVERTED_ELEMENT",
        ),
        (
            "define inverted class N as val int n; me(): N { return self; } end",
            "E_",
        ),
        (
            "define actor A as receive(ActorMail<int> mail): void { return; } end
          impl A as mtd f(): void { return; } end",
            "E_IMPL",
        ),
        ("define class C as val int n; end impl C as end", "E_IMPL"),
    ] {
        rejects(&format!("{declared}\n{main}"), message);
    }
    rejects(
        "define struct S as x: int; end pub fnc main(): int { val s = new S(1); return 0; }",
        "E_STRUCT",
    );
    rejects(
        &points("ps.push(1, 2); ps[ps.size - pick()].x++; return 0; } fnc pick(): int { return 1;"),
        "E_INCREMENT",
    );
}

#[test]
fn only_declared_mutable_and_visible_fields_change() {
    rejects(
        &particles("ps.push(new Particle(1, 2, 3)); ps[0].id = 4; return 0;"),
        "E_IMMUTABLE",
    );
    let private =
        "define inverted class Secret as let int n; pub constructor(int n) { self.n = n; } end\n";
    for main in [
        "return s[0].n;",
        "return s.get(0, n);",
        "s[0].n = 3; return 0;",
    ] {
        rejects(
            &format!(
                "{private}pub fnc main(): int {{ const mut s = new InvertedArray<Secret>(); s.push(new Secret(1)); {main} }}"
            ),
            "private field",
        );
    }
}

#[test]
fn an_actor_keeps_columns_in_its_state() {
    let source = include_str!("fixtures/inverted-v1/actor-state.atto");
    compile(source).unwrap();
    // The state loan ends with the guard, so a row cannot be its result.
    let leaking = source.replace("return total(s.ps);", "return s.ps[0];");
    assert!(compile(&leaking).is_err());
}

#[test]
fn a_row_is_not_borrowed_across_a_suspension() {
    let program = |main: &str| {
        format!(
            "{POINT}susp fnc slow(): int {{ await process.sleep_async(1); return 1; }}
             susp fnc keep(Point p): int {{ await process.sleep_async(1); return p.x; }}
             pub susp fnc main(): int {{
               const mut ps = new InvertedArray<Point>(); ps.push(1, 2); {main} }}"
        )
    };
    for (main, message) in [
        (
            "val p = ps[0]; await process.sleep_async(1); return p.x;",
            "E_BORROW_ACROSS_SUSPENSION",
        ),
        (
            "for (const p of ps) { await process.sleep_async(1); } return 0;",
            "E_BORROW_ACROSS_SUSPENSION",
        ),
        ("ps[0].x = await slow(); return 0;", "E_INVERTED_SUSPEND"),
        ("return await keep(ps[0]);", "E_INVERTED_ESCAPE"),
        (
            "val p = true ? ps[0] : ps[0]; return p.x;",
            "E_INVERTED_CHOICE",
        ),
    ] {
        rejects(&program(main), message);
    }
    compile(&program(
        "val n = await slow(); ps[0].x = n; await process.sleep_async(1); return ps[0].x;",
    ))
    .unwrap();
}

#[test]
fn handles_follow_named_arguments_recursion_and_other_callers() {
    check(
        &format!(
            "{POINT}
             define interface Total as total(int k): int; end
             define class Grid implements Total as
               val mut InvertedArray<Point> ps = new InvertedArray<Point>();
               pub fill(mut self)(int n): void {{ for (let int i = 0; i < n; i++) {{ self.ps.push(i, i * 2); }} return; }}
               pub total(int k): int {{ return down(self.ps, k); }}
             end
             fnc down(InvertedArray<Point> ps, int i): int {{
               if (i < 0) {{ return 0; }}
               return ps[i].y + down(ps, i - 1);
             }}
             fnc climb(Point p, InvertedArray<Point> all, int i): int {{
               if (i == all.size) {{ return p.x; }}
               return all[i].x * p.y + climb(all[i], all, i + 1);
             }}
             fnc mix(int a, Point p, InvertedArray<Point> all, Point q): int {{
               return a * 1000 + p.x * 100 + all[1].y * 10 + q.y;
             }}
             fnc made(int n): InvertedArray<Point> {{
               const mut ps = new InvertedArray<Point>(); ps.push(n, n + 1); return take! ps;
             }}
             fnc first(InvertedArray<Point> ps): int {{ return ps[0].x * 10 + ps[0].y; }}
             pub fnc main(): int {{
               const mut grid = new Grid(); grid.fill(4);
               const mut ps = new InvertedArray<Point>(); ps.push(1, 2); ps.push(3, 4);
               val named = mix(q: ps[1], all: ps, a: 1, p: ps[0]);
               val climbed = climb(ps[0], ps, 0);
               val held = made(5);
               let int again = 0;
               for (let int i = 0; i < 3; i++) {{ val turn = made(i); set again <- again * 10 + turn[0].y; }}
               val any: Total = new Grid();
               return named * 100000000 + grid.total(3) * 1000000 + climbed * 10000 + first(held) * 100 + again + any.total(0 - 1);
             }}"
        ),
        // named 1000 + 100 + 40 + 4; total 0 + 2 + 4 + 6;
        // climbed 1*2 + (3*2 + 3) = 11; held 56; again 123
        114_412_115_723,
    );
}

#[test]
fn index_loops_keep_stores_apart() {
    check(
        &format!(
            "{POINT}
             define class Pair as
               val mut InvertedArray<Point> a = new InvertedArray<Point>();
               val mut InvertedArray<Point> b = new InvertedArray<Point>();
               pub fill(mut self)(int n): void {{
                 for (let int i = 0; i < n; i++) {{ self.a.push(i, 1); self.b.push(i * 10, 2); }}
                 return;
               }}
               pub mix(mut self)(): void {{
                 for (let int i = 0; i < self.a.size; i++) {{
                   self.a[i].x = self.a[i].x + self.b[i].x;
                   self.b[i].y = self.a[i].y + i;
                 }}
                 return;
               }}
               pub sum(): int {{ return cross(b: self.a, a: self.b) * 100 + cross(self.a, self.b); }}
             end
             fnc cross(InvertedArray<Point> a, InvertedArray<Point> b): int {{
               let int sum = 0;
               for (let int i = 0; i < a.size; i++) {{
                 for (let int j = 0; j < b.size; j++) {{ set sum <- sum + a[i].x * b[j].y; }}
               }}
               return sum;
             }}
             pub fnc main(): int {{
               const mut pair = new Pair(); pair.fill(3); pair.mix();
               const mut ps = new InvertedArray<Point>(); ps.push(5, 6);
               // The store grows while the loop runs.
               for (let int i = 0; i < ps.size; i++) {{
                 if (ps.size < 4) {{ ps.push(ps[i].x + 1, i); }}
                 ps[i].y = ps[i].y + ps.size;
               }}
               let int total = 0;
               for (let int turn = 0; turn < 2; turn++) {{
                 const mut fresh = new InvertedArray<Point>(); fresh.push(turn, 7);
                 for (let int i = 0; i < fresh.size; i++) {{ set total <- total * 10 + fresh[i].x + fresh[i].y; }}
               }}
               return pair.sum() * 1000000 + ps[3].x * 10000 + ps[3].y * 100 + total;
             }}"
        ),
        // a = (0,1) (11,1) (22,1); b = (0,1) (10,2) (20,3);
        // cross(b, a) = 30 * 3, cross(a, b) = 33 * 6; ps[3] = (8, 2 + 4)
        9_198_080_678,
    );
}

#[test]
fn sixteen_columns_and_a_suspending_caller() {
    let names: Vec<String> = (0..16).map(|at| format!("f{at}")).collect();
    let fields: String = names
        .iter()
        .map(|name| format!("let {name}: int; "))
        .collect();
    let values: Vec<String> = (0..16).map(|at| at.to_string()).collect();
    let sum: Vec<String> = names.iter().map(|name| format!("w.{name}")).collect();
    let program = |head: &str, pause: &str| {
        format!(
            "define inverted struct Wide as {fields} end
             fnc sum(Wide w): int {{ return {}; }}
             fnc all(InvertedArray<Wide> ws): int {{
               let int total = 0; for (const w of ws) {{ set total <- total + sum(w); }} return total;
             }}
             {head} main(): int {{
               const mut ws = new InvertedArray<Wide>();
               ws.push({v}); ws.push({v}); ws[1].f15 = 100; {pause}
               return all(ws) * 1000 + sum(ws[1]);
             }}",
            sum.join(" + "),
            v = values.join(", ")
        )
    };
    // 0..=15 is 120; the second row has 100 for 15
    check(&program("pub fnc", ""), 325_205);
    compile(&program("pub susp fnc", "await process.sleep_async(1);")).unwrap();
}

#[test]
fn stores_made_in_a_loop_or_a_call_give_back_their_arrays() {
    // Three columns a round; the host allows 64 live arrays.
    check(
        &particles(
            "let int t = 0;
             for (let int i = 0; i < 3000; i++) {
               const mut qs = new InvertedArray<Particle>();
               qs.push(new Particle(1, 1, i));
               qs[0].step(1);
               set t <- t + qs[0].x;
             }
             return t;",
        ),
        6000,
    );
    // The object that leaves holds no array, so the call frees its columns.
    check(
        &format!(
            "{POINT}fnc round(int seed): Point {{
               const mut ps = new InvertedArray<Point>();
               for (let int i = 0; i < 4; i++) {{ ps.push(Point {{ x: i, y: seed }}); }}
               return Point {{ x: ps[3].x, y: ps[3].y }};
             }}
             pub fnc main(): int {{
               let int t = 0;
               for (let int i = 0; i < 1000; i++) {{ const p = round(i); set t <- t + p.x + p.y; }}
               return t;
             }}"
        ),
        502500,
    );
}

const TABLE: &str = "define inverted class Row as
  pub let int id; pub let int weight; pub let String name;
  pub constructor(int id) { self.id = id; self.weight = 1; self.name = \"\"; }
  pub grow(mut self)(int by): void { self.weight = self.weight * by; }
end
define class Cell as pub let mut int x; constructor(int x) { self.x = x; }
  pub add(int by): void { set self.x <- self.x + by; } end
define class Table as
  pub let mut InvertedArray<Row> rows;
  pub let mut Array<Cell> cells;
  pub let mut Cell last;
  pub let mut int k;
  pub let mut String label;
  constructor() {
    self.rows = new InvertedArray<Row>(); self.cells = [new Cell(1), new Cell(2)];
    self.last = new Cell(0); self.k = 3; self.label = \"n\";
  }
  pub total(): int { let int t = 0; for (const r of self.rows) { set t <- t + r.weight; } return t; }
";

fn table(method: &str, main: &str) -> String {
    format!(
        "{TABLE} {method} end
         pub fnc main(): int {{ let mut Table t = new Table();
         for (let int i = 0; i < 4; i++) {{ t.rows.push(new Row(i)); }} {main} }}"
    )
}

#[test]
fn a_writing_loop_over_a_field_leaves_the_other_fields_free() {
    for (method, main, expected) in [
        (
            "pub run(mut self)(): void { for (borrow! mut r of self.rows) { set r.weight <- r.weight * self.k; } }",
            "t.run(); return t.total();",
            12,
        ),
        (
            "pub run(mut self)(): void { for (borrow! mut r of self.rows) { set self.k <- self.k + r.id; r.grow(self.k); } }",
            "t.run(); return t.total() * 100 + t.k;",
            (3 + 4 + 6 + 9) * 100 + 9,
        ),
        (
            "pub run(mut self)(): void { for (borrow! mut c of self.cells) { set c.x <- c.x + self.k + self.last.x; self.last = new Cell(c.x); } }",
            "t.run(); return t.cells[0].x * 100 + t.cells[1].x;",
            // 1 + 3 + 0, then 2 + 3 + 4
            409,
        ),
        (
            "pub run(mut self)(): void { for (borrow! mut c of self.cells) { self.last.add(c.x + self.k); c.add(self.last.x); } }",
            "t.run(); return t.cells[0].x * 100 + t.cells[1].x;",
            // last is 1 + 3, then 4 + 2 + 3
            511,
        ),
        (
            "pub run(mut self)(): void { self.last.x = self.last.x + self.k; for (const c of self.cells) { self.last.add(c.x); } self.cells[0].add(self.last.x); }",
            "t.run(); return t.cells[0].x * 10 + t.last.x;",
            76,
        ),
        (
            "",
            "for (borrow! mut r of t.rows) { set r.name <- t.label; set t.label <- \"four\"; }
             return t.rows[3].name.length * 10 + t.label.length;",
            44,
        ),
    ] {
        check(&table(method, main), expected);
    }
}

#[test]
fn a_writing_loop_over_a_field_keeps_that_field_and_the_whole_object() {
    for body in [
        "set r.weight <- self.rows.size;",
        "self.rows.push(new Row(9));",
        "self.rows = new InvertedArray<Row>();",
        "set r.weight <- self.total();",
        "set r.weight <- read(self);",
        "const old = take! self.rows;",
    ] {
        rejects(
            &format!(
                "fnc read(Table t): int {{ return t.k; }} {}",
                table(
                    &format!(
                        "pub run(mut self)(): void {{ for (borrow! mut r of self.rows) {{ {body} }} }}"
                    ),
                    "t.run(); return 0;",
                )
            ),
            "E_BORROW",
        );
    }
    for body in [
        "self.cells[0].add(1);",
        "self.cells[0].add(c.x);",
        "c.add(c.x);",
        "c.add(self.cells[1].x);",
        "self.last.add(self.last.x);",
        "self.last.add(self.total());",
    ] {
        let method = format!(
            "pub run(mut self)(): void {{ for (borrow! mut c of self.cells) {{ {body} }} }}"
        );
        rejects(&table(&method, "t.run(); return 0;"), "E_BORROW");
    }
    for body in [
        "const all = take! t;",
        "set t <- new Table();",
        "const other = t; set r.weight <- other.k;",
    ] {
        rejects(
            &table(
                "",
                &format!("for (borrow! mut r of t.rows) {{ {body} }} return 0;"),
            ),
            "E_BORROW",
        );
    }
}

/// Text that is stored under a second name of something older stays, and what
/// belongs to the round does not. The host stops a program that reads freed text.
#[test]
fn text_stored_under_a_second_name_stays() {
    check(
        "define inverted class Named as pub let String name; pub let int n; end
         define class Shelf as
           pub let mut InvertedArray<Named> rows = new InvertedArray<Named>();
           pub let String last = \"\";
         end
         fnc put(mut Shelf shelf, int i): void {
           val alias = borrow! mut shelf;
           alias.rows.push(\"row\", i);
           set alias.last <- \"last\";
         }
         fnc junk(int i): int {
           const mut rows = new InvertedArray<Named>();
           rows.push(\"junk\", i); rows.push(\"more\", i);
           return rows.size;
         }
         pub fnc main(): int {
           const mut shelf = new Shelf();
           for (let int i = 0; i < 8; i++) {
             if (i >= 0) { val again = borrow! mut shelf; again.rows.push(\"own\", i); }
             put(borrow! shelf, i);
             if (junk(i) != 2) { return 1; }
           }
           for (let int i = 0; i < 8; i++) {
             if (junk(i) != 2) { return 2; }
             if (shelf.rows[2 * i].name != \"own\") { return 3; }
             if (shelf.rows[2 * i + 1].name != \"row\") { return 4; }
           }
           if (shelf.last != \"last\") { return 5; }
           return 42;
         }",
        42,
    );
}
