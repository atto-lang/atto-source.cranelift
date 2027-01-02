//! Arrays of int, bool and plain enum values are read and written through a
//! view of the array, which compiled code loads once. The test host moves the
//! elements on every push and empties an array when it is dropped.
#[path = "support/nominal_guest.rs"]
mod nominal_guest;
use nominal_guest::run;

fn check(source: &str, expected: i64) {
    assert_eq!(run(source), Some(expected), "{source}");
}

#[test]
fn elements_are_read_where_they_are_after_a_push() {
    check(
        "fnc grow(mut Array<int> xs, int by): int {
           let int before = xs[0];
           for (let int i = 0; i < by; i++) { val last = xs[xs.size - 1]; xs.add(last + xs[0]); }
           return before * 100 + xs[xs.size - 1];
         }
         pub fnc main(): int {
           const mut xs = new Array<int>();
           xs.add(1); xs.set(0, 2);
           val seen = grow(borrow! mut xs, 9);
           let int sum = 0;
           for (const x of xs) { set sum <- sum + x; }
           return seen * 1000 + sum;
         }",
        // 2, 4, .. 20
        220 * 1000 + 110,
    );
}

#[test]
fn a_local_of_a_loop_reads_the_array_of_its_round() {
    check(
        "fnc make(int first): Array<int> {
           const mut made = new Array<int>();
           for (let int i = 0; i < 3; i++) { made.add(first + i); }
           return take! made;
         }
         fnc total(Array<int> xs): int {
           let int sum = 0;
           for (let int i = 0; i < xs.size; i++) { set sum <- sum + xs[i]; }
           return sum;
         }
         pub fnc main(): int {
           let int sum = 0;
           for (let int round = 0; round < 30; round++) {
             const mut xs = make(round);
             const Array<int> same = xs;
             if (round > 27) { const inner = make(100); set sum <- sum + inner[round - 28]; }
             set sum <- sum + same[1] + total(same);
           }
           return sum;
         }",
        // 4 * (round + 1) for 30 rounds, then 100 and 101
        4 * 465 + 201,
    );
}

#[test]
fn two_names_and_two_arrays_are_kept_apart() {
    check(
        "fnc copy(Array<int> source, mut Array<int> to): void {
           for (let int i = 0; i < source.size; i++) { to.set(i, source[i] * 2); }
           return;
         }
         fnc later(mut Array<int> to, Array<int> source): int { copy(to: borrow! mut to, source: source); return to[1]; }
         pub fnc main(): int {
           const mut a = new Array<int>(); const mut b = new Array<int>();
           for (let int i = 0; i < 4; i++) { a.add(i + 1); b.add(0); }
           copy(a, borrow! mut b);
           val doubled = b[3];
           copy(b, borrow! mut a);
           return later(borrow! mut b, a) * 1000 + doubled * 100 + a[2];
         }",
        16 * 1000 + 800 + 12,
    );
}

#[test]
fn loops_over_elements_keep_their_edges() {
    check(
        "define enum Color as RED, GREEN end
         fnc evens(Array<int> xs): int {
           let int sum = 0;
           for (const x of xs) { if ((x & 1) == 1) { continue; } if (x > 6) { break; } set sum <- sum + x; }
           return sum;
         }
         pub fnc main(): int {
           const mut xs = new Array<int>();
           for (const x of xs) { return 1; }
           for (let int i = 0; i < 9; i++) { xs.add(i); }
           const mut flags = new Array<bool>(); flags.add(true); flags.add(false); flags.add(true);
           let int both = 0;
           for (const flag of flags) { for (const again of flags) { if (flag && again) { set both <- both + 1; } } }
           const mut colors = new Array<Color>(); colors.add(Color.RED); colors.add(Color.GREEN);
           let int green = 0;
           for (const color of colors) { if (color == Color.GREEN) { set green <- green + 1; } }
           return evens(xs) * 100 + both * 10 + green;
         }",
        1200 + 40 + 1,
    );
}

#[test]
fn temporaries_and_recursion_pass_their_arrays() {
    check(
        "fnc make(int n): Array<int> { const mut made = new Array<int>(); made.add(n); made.add(n + 1); return take! made; }
         fnc sum(Array<int> xs, int at): int { if (at == xs.size) { return 0; } return xs[at] + sum(xs, at + 1); }
         pub fnc main(): int {
           let int all = 0;
           for (let int i = 0; i < 100; i++) { set all <- all + sum(make(i), 0); }
           return all;
         }",
        10_000,
    );
}

#[test]
fn a_missing_element_fails_or_is_none() {
    let source = |read: &str| {
        format!(
            "fnc read(mut Array<int> xs, int at): int {{ {read} }}
             pub fnc main(): int {{ const mut xs = new Array<int>(); xs.add(5); return read(borrow! mut xs, AT); }}"
        )
    };
    let get = source("return xs.get_copy(at).unwrap_or(9) + xs.size;");
    for (at, expected) in [("0", 6), ("1", 10), ("-1", 10)] {
        check(&get.replace("AT", at), expected);
    }
    for body in ["return xs[at];", "xs.set(at, 1); return 0;"] {
        let source = source(body);
        assert_eq!(run(&source.replace("AT", "1")), None);
        assert_eq!(run(&source.replace("AT", "-1")), None);
    }
}

const GRID: &str = "define class Grid as
  val int width;
  val mut Array<int> cells;
  let mut Array<int> spare;
  pub constructor(int width, int height) {
    self.width = width; self.cells = new Array<int>(); self.spare = new Array<int>();
    for (let int i = 0; i < width * height; i++) { self.cells.add(i); self.spare.add(0); }
  }
  pub at(int x, int y): int { return self.cells[y * self.width + x]; }
  pub put(mut self)(int x, int y, int to): void { self.cells.set(y * self.width + x, to); return; }
  pub grow(mut self)(): void { self.cells.add(self.cells[self.cells.size - 1] + 1); return; }
  pub sum(): int { let int sum = 0; for (const cell of self.cells) { set sum <- sum + cell; } return sum; }
  pub spares(): int { return self.spare.size; }
end
";

#[test]
fn objects_keep_their_arrays_in_fields() {
    check(
        &format!(
            "{GRID}
             fnc double(mut Grid grid): void {{
               for (let int y = 0; y < 4; y++) {{ for (let int x = 0; x < 5; x++) {{ val old = grid.at(x, y); grid.put(x, y, old * 2); }} }}
               return;
             }}
             pub fnc main(): int {{
               const mut a = new Grid(5, 4); const mut b = new Grid(2, 2);
               double(borrow! mut a);
               for (let int i = 0; i < 9; i++) {{ a.grow(); b.put(i & 1, 1, i); }}
               return a.sum() * 1000 + b.sum() * 10 + a.at(4, 4) + b.spares();
             }}"
        ),
        // 2 * 190 + (39 + .. + 47); 0 + 1 + 8 + 7
        (380 + 387) * 1000 + 160 + 43 + 4,
    );
}

#[test]
fn an_array_that_an_object_replaces_is_read_anew() {
    check(
        "define class Buffers as
           pub let mut Array<int> front;
           pub let mut Array<int> back;
           pub constructor() { self.front = new Array<int>(); self.back = new Array<int>(); self.front.add(1); self.back.add(50); }
           pub swap(mut self)(): void {
             let Array<int> old = take! self.front;
             self.front = new Array<int>();
             self.front.add(old[0] + 1);
             return;
           }
           pub first(): int { return self.front[0]; }
         end
         pub fnc main(): int {
           const mut b = new Buffers();
           let int sum = 0;
           for (let int i = 0; i < 5; i++) { set sum <- sum * 10 + b.first() + b.front[0]; b.swap(); }
           return sum + b.back[0];
         }",
        24_690 + 50,
    );
}

#[test]
fn objects_of_a_loop_and_stores_in_objects() {
    check(
        "define inverted class Ball as
           pub let int x; pub val int v;
           pub constructor(int x, int v) { self.x = x; self.v = v; }
           pub move(mut self)(): void { self.x = self.x + self.v; return; }
         end
         define class World as
           val int id;
           pub val mut InvertedArray<Ball> balls;
           pub constructor(int id, int n) {
             self.id = id; self.balls = new InvertedArray<Ball>();
             for (let int i = 0; i < n; i++) { self.balls.push(new Ball(i, id)); }
           }
           pub tick(mut self)(): void { for (borrow! mut b of self.balls) { b.move(); } return; }
           pub far(int at): int { if (at >= self.balls.size) { return 0; } return self.balls[at].x; }
         end
         pub fnc main(): int {
           let int sum = 0;
           for (let int id = 1; id < 4; id++) {
             const mut world = new World(id, id * 2);
             for (let int t = 0; t < 10; t++) { world.tick(); }
             set sum <- sum * 1000 + world.far(1) * 10 + world.balls.size + world.far(99);
           }
           return sum;
         }",
        // x = 1 + 10 * id
        112_214_316,
    );
}

#[test]
fn a_function_value_gets_only_the_arguments_of_its_type() {
    // Code that calls a value does not know the function, so no view is passed.
    check(
        "fnc total(Array<int> xs): int {
           let int sum = 0;
           for (const x of xs) { set sum <- sum + x; }
           return sum + xs[0];
         }
         fnc twice((fnc(Array<int>) => int) f, Array<int> xs): int { return f(xs) + f(xs); }
         pub fnc main(): int {
           const mut xs = new Array<int>();
           for (let int i = 1; i < 5; i++) { xs.add(i); }
           val int by = xs[1]; val bool up = xs.size > 3;
           val scaled = |Array<int> ys| : int -> {
             let int sum = 0;
             for (let int i = 0; i < ys.size; i++) { set sum <- sum + ys[i] * (up ? by : 1); }
             return sum;
           };
           return twice(total, xs) * 1000 + twice(scaled, xs) * 10 + total(xs) - 11;
         }",
        22 * 1000 + 40 * 10,
    );
}

#[test]
fn a_loop_over_a_field_may_write_the_other_fields() {
    check(
        "define class C as pub let mut int x; constructor(int x) { self.x = x; } end
         define class Bag as
           pub let mut Array<C> items;
           pub let mut Array<int> sizes;
           pub let mut C last;
           pub let mut int total;
           constructor() {
             self.items = [new C(1), new C(2), new C(3)];
             self.sizes = [10, 20];
             self.last = new C(0);
             self.total = 0;
           }
           pub run(mut self)(): void {
             for (const v of self.items) {
               self.last = new C(self.last.x + v.x);
               for (const n of self.sizes) { self.total = self.total + n * v.x; }
             }
             self.items = [new C(1000)];
           }
         end
         pub fnc main(): int {
           let mut Bag b = new Bag();
           b.run();
           for (const v of b.items) { b.total = b.total + v.x; }
           return b.total * 10 + b.last.x;
         }",
        // 30 * 6 and 1000, then 1 + 2 + 3
        1180 * 10 + 6,
    );
}
