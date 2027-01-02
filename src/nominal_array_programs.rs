//! Programs that make far more arrays than one invocation has slots. Each `main`
//! returns 42. Every native backend runs the same list.

/// Each `main` runs far more rounds than there are array slots.
const REUSE: &[(&str, &str)] = &[
    (
        "arrays a function only uses itself",
        "fnc size(int a): int {
  let mut Array<int> out = new Array<int>();
  out.add(a);
  return out.size;
}
pub fnc main(): int {
  let int total = 0;
  for (let int i = 0; i < 20000; set i <- i + 1) do set total <- total + size(i); done
  if total != 20000 do return 2; fi
  return 42;
}",
    ),
    (
        "arrays handed to the caller, then dropped",
        "fnc made(int a): Array<int> {
  let mut Array<int> out = new Array<int>();
  out.add(a);
  return take! out;
}
fnc last(int a): int {
  let bytes = made(a);
  if a < 0 do return -1; fi
  return bytes[0];
}
pub fnc main(): int {
  for (let int i = 0; i < 20000; set i <- i + 1) do
    if last(i) != i do return 2; fi
  done
  return 42;
}",
    ),
    (
        "loop rounds in one function, with continue and break",
        "fnc made(int a): Array<int> {
  let mut Array<int> out = new Array<int>();
  out.add(a);
  return take! out;
}
pub fnc main(): int {
  val keep = made(7);
  let int total = 0;
  for (let int i = 0; i < 20000; set i <- i + 1) do
    val bytes = made(i);
    if i < 10000 do continue; fi
    set total <- total + bytes.size;
  done
  if total != 10000 do return 2; fi
  let int n = 0;
  while true do
    val bytes = made(n);
    set n <- n + bytes.size;
    if n == 20000 do break; fi
  done
  if n != 20000 do return 3; fi
  let int seen = 0;
  while made(seen).size == 1 && seen < 20000 do set seen <- seen + 1; done
  if seen != 20000 || keep[0] != 7 do return 4; fi
  return 42;
}",
    ),
    (
        "an object whose array field a method replaces",
        "define class Text as
  let mut Array<int> bytes = new Array<int>();
  pub size() -> int { return self.bytes.size; }
  pub append(mut self)(int value) -> void {
    let mut Array<int> staged = new Array<int>();
    for (let int i = 0; i < self.bytes.size; set i <- i + 1) do staged.add(self.bytes[i]); done
    staged.add(value);
    set self.bytes <- take! staged;
  }
end
fnc build(int a): int {
  let mut text = new Text();
  text.append(a);
  text.append(a);
  return text.size();
}
pub fnc main(): int {
  for (let int i = 0; i < 10000; set i <- i + 1) do
    if build(i) != 2 do return 2; fi
  done
  return 42;
}",
    ),
];

/// Arrays that are still reachable after a call or a round, next to arrays that
/// are freed. A wrong free makes the later read fail.
const KEPT: &[(&str, &str)] = &[
    (
        "a field set through a borrowed parameter",
        "define class Box as
  pub let mut Array<int> items = new Array<int>();
end
fnc fill(mut Box box, int a): int {
  let mut Array<int> next = new Array<int>();
  next.add(a);
  set box.items <- take! next;
  return 0;
}
fnc through(mut Box box, int a): int { return fill(borrow! mut box, a); }
fnc noise(int a): int { let Array<int> x = [a, a]; return x.size; }
pub fnc main(): int {
  let mut box = new Box();
  if through(borrow! mut box, 40) != 0 || noise(1) != 2 do return 2; fi
  for (let int i = 0; i < 3; set i <- i + 1) do
    val ignored = fill(borrow! mut box, 40 + i);
    if noise(i) != 2 do return 3; fi
  done
  if box.items[0] != 42 do return 4; fi
  return box.items[0];
}",
    ),
    (
        "a field of an older object, set in the loop",
        "define class Box as
  pub let mut Array<int> items = new Array<int>();
end
fnc noise(int a): int { let Array<int> x = [a, a]; return x.size; }
pub fnc main(): int {
  let mut box = new Box();
  for (let int i = 0; i < 43; set i <- i + 1) do
    let mut Array<int> next = new Array<int>();
    next.add(i);
    set box.items <- take! next;
    if noise(i) != 2 do return 2; fi
  done
  return box.items[0];
}",
    ),
    (
        "an object with an array, added to an older array",
        "define class Box as
  pub let mut Array<int> items = new Array<int>();
end
fnc boxed(int a): Box {
  let mut box = new Box();
  box.items.add(a);
  return take! box;
}
fnc noise(int a): int { let Array<int> x = [a, a]; return x.size; }
pub fnc main(): int {
  let mut Array<Box> boxes = new Array<Box>();
  for (let int i = 0; i < 10; set i <- i + 1) do
    let one = boxed(i);
    boxes.add(take! one);
    if noise(i) != 2 do return 2; fi
  done
  let int total = 0;
  for (let int i = 0; i < 10; set i <- i + 1) do set total <- total + boxes[i].items[0]; done
  if total != 45 do return 3; fi
  return 42;
}",
    ),
    (
        "a result that carries the array",
        "fnc found(int a): Option<Array<int>> {
  if a < 0 do return None; fi
  let mut Array<int> out = new Array<int>();
  out.add(a);
  return Some(take! out);
}
fnc noise(int a): int { let Array<int> x = [a, a]; return x.size; }
pub fnc main(): int {
  let int total = 0;
  for (let int i = 0; i < 6000; set i <- i + 1) do
    val one = found(i).unwrap();
    if noise(i) != 2 || one[0] != i do return 2; fi
    set total <- total + one.size;
  done
  if total != 6000 do return 3; fi
  val last = found(42).unwrap();
  if noise(1) != 2 do return 4; fi
  return last[0];
}",
    ),
];

/// The same, with calls and rounds that end in an error or run a cleanup.
const REUSE_AFTER_ERRORS: &[(&str, &str)] = &[
    (
        "a function that throws, caught in a loop",
        "fnc odd(int a): int {
  let Array<int> x = [a, a];
  if Integer.rem(a, 2) == 1 do throw! new Error(\"odd\"); fi
  return x.size;
}
pub fnc main(): int {
  let int caught = 0;
  for (let int i = 0; i < 20000; set i <- i + 1) do
    try { if odd(i) != 2 do return 2; fi } catch (e) { set caught <- caught + 1; }
  done
  if caught != 10000 do return 3; fi
  return 42;
}",
    ),
    (
        "a function that throws, trapped in a loop",
        "fnc odd(int a): int {
  let Array<int> x = [a, a];
  if Integer.rem(a, 2) == 1 do throw! new Error(\"odd\"); fi
  return x.size;
}
pub fnc main(): int {
  let int total = 0;
  for (let int i = 0; i < 20000; set i <- i + 1) do
    val one = trap! odd(i);
    do match one over
      on Ok(v) -> { set total <- total + v; }
      on Err(e) -> { set total <- total + 1; }
    end
  done
  if total != 30000 do return 3; fi
  return 42;
}",
    ),
    (
        "cleanups that make arrays, on every way out of a round",
        "fnc noise(int a): int { let Array<int> x = [a, a]; return x.size; }
fnc count(int a): int {
  let Array<int> x = [a];
  try {
    if Integer.rem(a, 3) == 0 do return x.size; fi
    if Integer.rem(a, 3) == 1 do throw! new Error(\"one\"); fi
  } catch (e) { return noise(a); } finally { val n = noise(a); }
  return 3;
}
pub fnc main(): int {
  let int total = 0;
  let int i = 0;
  loop {
    let Array<int> mine = [i];
    try {
      set i <- i + 1;
      if i == 18001 do break; fi
      if i > 9000 do continue; fi
      set total <- total + count(i) * mine.size;
    } finally { if noise(i) != 2 || mine[0] + 1 != i do return_wrong(); fi }
  }
  if total != 18000 do return 3; fi
  return 42;
}
fnc return_wrong(): void { panic! new Error(\"wrong\"); }",
    ),
];

/// Arrays that leave through a cleanup or after an error was caught.
const KEPT_AFTER_ERRORS: &[(&str, &str)] = &[
    (
        "an array returned while a cleanup makes others",
        "fnc noise(int a): int { let Array<int> x = [a, a]; return x.size; }
fnc made(int a): Array<int> {
  let mut Array<int> out = new Array<int>();
  defer { val n = noise(0 - a); };
  out.add(a);
  return take! out;
}
fnc last(int a): int { val one = made(a); val n = noise(1); return one[0]; }
pub fnc main(): int {
  for (let int i = 0; i < 20000; set i <- i + 1) do
    if last(i) != i do return 2; fi
  done
  val kept = made(42);
  if noise(7) != 2 do return 3; fi
  return kept[0];
}",
    ),
    (
        "an array set in a cleanup, before the error goes on",
        "define class Box as
  pub let mut Array<int> items = new Array<int>();
end
fnc noise(int a): int { let Array<int> x = [a, a]; return x.size; }
fnc fill(mut Box box, int a): int {
  defer {
    let mut Array<int> next = new Array<int>();
    next.add(a);
    set box.items <- take! next;
  };
  throw! new Error(\"after\");
}
pub fnc main(): int {
  let mut box = new Box();
  for (let int i = 0; i < 43; set i <- i + 1) do
    try { val n = fill(borrow! box, i); return 2; } catch (e) { if noise(i) != 2 do return 3; fi }
    if noise(i) != 2 || box.items[0] != i do return 4; fi
  done
  return box.items[0];
}",
    ),
];

/// An array takes the place of another, which is freed while older ones stay. Each
/// reads what it replaces or what is next to it, so a slot used twice shows.
const REPLACED: &[(&str, &str)] = &[
    (
        "a variable that gets a new array in each round",
        "fnc noise(int a): int { let Array<int> x = [a, a]; return x.size; }
pub fnc main(): int {
  let mut Array<int> xs = [0];
  let int total = 0;
  for (let int i = 0; i < 20000; set i <- i + 1) do
    set xs <- [xs[0] + 1, i];
    set total <- total + xs.size + noise(i);
  done
  if total != 80000 || xs[0] != 20000 || xs[1] != 19999 do return 2; fi
  return 42;
}",
    ),
    (
        "two variables and a field, each replaced in turn",
        "fnc noise(int a): int { let Array<int> x = [a, a]; return x.size; }
define class Box as
  pub let mut Array<int> items = new Array<int>();
end
pub fnc main(): int {
  let mut box = new Box();
  let mut Array<int> xs = [0];
  let mut Array<int> ys = [0];
  for (let int i = 0; i < 9000; set i <- i + 1) do
    set xs <- [i, 1];
    set ys <- [xs[0], 2];
    set box.items <- [ys[0], xs[1] + ys[1]];
    if box.items[0] != i || box.items[1] != 3 || xs[0] != i || ys[0] != i do return 2; fi
  done
  if noise(1) != 2 do return 3; fi
  return 42;
}",
    ),
    (
        "a replaced array around loops that free their own",
        "fnc noise(int a): int { let Array<int> x = [a, a]; return x.size; }
pub fnc main(): int {
  let mut Array<int> xs = [0];
  let int total = 0;
  for (let int i = 0; i < 6000; set i <- i + 1) do
    set xs <- [i];
    for (let int j = 0; j < 3; set j <- j + 1) do
      let Array<int> mine = [j, xs[0]];
      if mine[1] != i do return 2; fi
      if j == 1 do continue; fi
      set total <- total + mine.size;
    done
    for (const x of xs) {
      let Array<int> mine = [x];
      if mine[0] != i do return 3; fi
      break;
    }
    let int n = 0;
    loop {
      let Array<int> mine = [n];
      set n <- n + mine.size;
      if n == 3 do break; fi
    }
    if xs[0] != i || noise(i) != 2 do return 4; fi
  done
  if total != 24000 do return 5; fi
  return 42;
}",
    ),
    (
        "an array replaced by a function that is given it",
        "fnc longer(rebind Array<int> old, int a): Array<int> {
  let mut Array<int> out = new Array<int>();
  for (const x of old) { if out.size < 4 do out.add(x + a); fi }
  return take! out;
}
fnc noise(int a): int { let Array<int> x = [a, a]; return x.size; }
pub fnc main(): int {
  let mut Array<int> xs = [0, 7];
  for (let int i = 0; i < 3000; set i <- i + 1) do set xs <- longer(take! xs, 1); done
  if xs[0] != 3000 || xs[1] != 3007 || noise(1) != 2 do return 2; fi
  return 42;
}",
    ),
    (
        "an array replaced in a handler after an error",
        "fnc noise(int a): int { let Array<int> x = [a, a]; return x.size; }
pub fnc main(): int {
  let mut Array<int> xs = [0];
  for (let int i = 0; i < 6000; set i <- i + 1) do
    try {
      set xs <- [i, i];
      if noise(i) == 2 do throw! new Error(\"out\"); fi
      return 3;
    } catch (e) { set xs <- [xs[0], noise(i)]; }
    if xs[0] != i || xs[1] != 2 do return 2; fi
  done
  return 42;
}",
    ),
];

pub(super) fn programs() -> impl Iterator<Item = &'static (&'static str, &'static str)> {
    let plain = REUSE.iter().chain(KEPT);
    let after_errors = REUSE_AFTER_ERRORS.iter().chain(KEPT_AFTER_ERRORS);
    plain.chain(after_errors).chain(REPLACED)
}
