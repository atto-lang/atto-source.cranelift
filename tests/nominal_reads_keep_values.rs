//! What a program made before it waits for a line is still there afterwards.
#![cfg(all(unix, target_pointer_width = "64"))]
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output, Stdio},
};

const BOX: &str = "
define class Box as
  let mut Array<int> items;
  constructor(rebind Array<int> items) { self.items = take! items; }
  pub size(): int { return self.items.size; }
  pub note(int item): void { self.items.add(item); }
  // One longer, up to ten.
  pub more(): Box {
    let mut Array<int> out = new Array<int>();
    for (let int i = 0; i < self.items.size; set i <- i + 1) { out.add(self.items.get(i)); }
    if self.items.size < 10 do out.add(self.items.size); fi
    return new Box(take! out);
  }
end
fnc start(): Box {
  let mut Array<int> out = new Array<int>();
  out.add(1);
  return new Box(take! out);
}
";
/// The lines of `main` between two reads, and what it prints.
const BETWEEN: [(&str, &str, &str, &str); 3] = [
    (
        "text",
        "val String kept = \"a\" + to_string(7);",
        "kept",
        "a7",
    ),
    (
        "array",
        "let mut Array<int> kept = new Array<int>(); kept.add(5); kept.add(6);",
        "to_string(kept.size + kept.get(1))",
        "8",
    ),
    (
        "object",
        "val Box kept = start().more();",
        "to_string(kept.size())",
        "2",
    ),
];
/// Reads to the end of the input and counts. The second part runs for each line.
const LOOP: &str = "pub susp fnc main(): int {
  BEFORE
  let int count = 0;
  loop {
    val next = readch stdio.in;
    if next.is_err() do return 2; fi
    val line = next.unwrap();
    if line.is_none() do break; fi
    set count <- count + 1;
    EACH
  }
  stdio.println(AFTER);
  return 42;
}
";

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn ok(out: &Output) {
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
}
/// What the program prints for this input. It has to end with 42.
fn run(dir: &Dir, builder: &str, name: &str, source: &str, input: &str) -> String {
    let at = dir.0.join(name);
    fs::create_dir(&at).unwrap();
    let (file, object) = (at.join("p.atto"), at.join("p.o"));
    fs::write(&file, format!("{BOX}{source}")).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_orescranelift"))
        .arg("emit-hosted-nominal-object-v1")
        .arg(&file)
        .output()
        .unwrap();
    ok(&out);
    fs::write(&object, out.stdout).unwrap();
    ok(&Command::new("bash")
        .arg(builder)
        .args([&object, &at])
        .env("ATTO_RUNTIME_OBJECTS", dir.0.join("runtime"))
        .output()
        .unwrap());
    let mut child = Command::new(at.join("native-cli"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A program that ends early closes its input; its status says so below.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let out = child.wait_with_output().unwrap();
    let error = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(42), "{name}: {error}");
    String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
}

#[test]
#[ignore = "needs ATTO_NATIVE_BUILDER, the runtime linker of atto-source.llvm"]
fn values_outlive_the_next_read() {
    let builder = std::env::var("ATTO_NATIVE_BUILDER")
        .expect("ATTO_NATIVE_BUILDER: path of atto-source.llvm/scripts/build-native-source-cli.sh");
    let path = std::env::temp_dir().join(format!("atto-reads-{}", std::process::id()));
    fs::create_dir(&path).expect("exclusive test directory");
    let dir = Dir(path.canonicalize().unwrap());
    for (name, made, shown, expected) in BETWEEN {
        let source = format!(
            "pub susp fnc main(): int {{
  val one = readch stdio.in;
  {made}
  val two = readch stdio.in;
  stdio.println({shown});
  return 42;
}}\n"
        );
        assert_eq!(
            run(&dir, &builder, name, &source, "x\ny\n"),
            expected,
            "{name}"
        );
    }
    // More lines than a table has places, so what a round made has to be freed.
    let long: String = (0..70_000).map(|at| format!("line {at}\n")).collect();
    for (name, before, each, after, expected) in [
        (
            "counts",
            "",
            "val String more = line.unwrap() + \"!\";",
            "to_string(count)",
            "70000",
        ),
        (
            "keeps-text",
            "let String last = \"none\";",
            "set last <- line.unwrap() + \"!\";",
            "last + to_string(count)",
            "line 69999!70000",
        ),
        (
            "makes-arrays",
            "",
            "val parts = line.unwrap().split_literal(\" \"); set count <- count + parts.size - 2;",
            "to_string(count)",
            "70000",
        ),
        (
            "fills-an-array",
            "let mut Array<int> sizes = new Array<int>();",
            "val parts = line.unwrap().split_literal(\" \"); sizes.add(parts.get(1).length);",
            "to_string(sizes.size + sizes.get(69999))",
            "70005",
        ),
        (
            "fills-an-object",
            "let mut Box kept = start();",
            "val String more = line.unwrap() + \"!\"; kept.note(more.length);",
            "to_string(kept.size())",
            "70001",
        ),
    ] {
        let source = LOOP
            .replace("BEFORE", before)
            .replace("EACH", each)
            .replace("AFTER", after);
        assert_eq!(
            run(&dir, &builder, name, &source, &long),
            expected,
            "{name}"
        );
    }
    let source = LOOP
        .replace("BEFORE", "let Box kept = start();")
        .replace("EACH", "set kept <- kept.more();")
        .replace("AFTER", "to_string(kept.size() + count)");
    assert_eq!(
        run(&dir, &builder, "keeps-object", &source, "1\n2\n3\n"),
        "7"
    );
    // The same with a select, and in a loop inside another one.
    for (name, wait) in [
        (
            "selects",
            "val bool more = await select<bool> over when readch stdio.in: next -> next.unwrap().is_some() end",
        ),
        (
            "inner-loop",
            "val next = readch stdio.in; val bool more = next.unwrap().is_some()",
        ),
    ] {
        let source = format!(
            "pub susp fnc main(): int {{
  let int count = 0;
  for (let int part = 0; part < 1; set part <- part + 1) {{
    loop {{
      {wait};
      if !more do break; fi
      set count <- count + 1;
    }}
  }}
  stdio.println(to_string(count));
  return 42;
}}\n"
        );
        assert_eq!(run(&dir, &builder, name, &source, &long), "70000", "{name}");
    }
    // A loop over a channel frees its rounds, but not what came before it.
    let source = "pub susp fnc main(): int {
  val first = readch stdio.in;
  val String kept = \"first \" + first.unwrap().unwrap();
  val Channel<int> numbers = Channel<int>.bounded(4);
  writech numbers, 1;
  writech numbers, 3;
  let int total = 0;
  loop {
    val int next = readch numbers;
    set total <- total + next;
    if next == 3 do break; fi
  }
  val second = readch stdio.in;
  stdio.println(kept + to_string(total) + second.unwrap().unwrap());
  return 42;
}\n";
    assert_eq!(
        run(&dir, &builder, "channel-loop", source, "x\ny\n"),
        "first x4y"
    );
}

const NUM: &str = "
define class Num as
  pub let int n;
  let int steps;
  pub constructor(int n) { self.n = n; self.steps = 0; }
  pub more(): Num { return new Num(self.n + 1); }
  pub step(): void { self.steps = self.steps + 1; }
  pub sum(): int { return self.n + self.steps; }
end
define class Word as
  pub let String text;
  pub let int at;
  pub let String last;
  pub constructor(String text, int at, String last) {
    self.text = text; self.at = at; self.last = last;
  }
  pub more(): Word {
    return new Word(\"w\" + to_string(self.at + 1), self.at + 1, self.text + \"!\");
  }
  pub shown(): String { return self.text + \" \" + to_string(self.at) + \" \" + self.last; }
end
";
/// Each loop runs more rounds than a table has places. The parts are what comes
/// before it, one round, what the program prints afterwards, and the result.
const KEPT: [(&str, &str, &str, &str, &str); 10] = [
    (
        "numbers",
        "let Num a = new Num(0);",
        "set a <- a.more();",
        "to_string(a.n)",
        "70000",
    ),
    (
        "text",
        "let Word a = new Word(\"w0\", 0, \"none\");",
        "set a <- a.more();",
        "a.shown()",
        "w70000 70000 w69999!",
    ),
    (
        "with-text",
        "let Word a = new Word(\"w0\", 0, \"none\"); let String s = \"\";",
        "set a <- a.more(); set s <- a.text + \"?\";",
        "a.shown() + \" \" + s",
        "w70000 70000 w69999! w70000?",
    ),
    (
        "two",
        "let Num a = new Num(0); let Word b = new Word(\"w0\", 0, \"none\");",
        "set a <- a.more(); set b <- b.more();",
        "to_string(a.n) + \" \" + b.shown()",
        "70000 w70000 70000 w69999!",
    ),
    // The object of round 60,000 has to survive the rounds after it.
    (
        "sometimes",
        "let Word a = new Word(\"w0\", 0, \"none\"); let int size = 0;",
        "val b = a.more(); set size <- size + b.text.length; if i == 60000 do set a <- a.more(); fi",
        "a.shown() + \" \" + to_string(size)",
        "w1 1 w0! 140000",
    ),
    (
        "changed",
        "let mut Num a = new Num(0);",
        "set a <- a.more(); a.step(); a.step();",
        "to_string(a.sum())",
        "70002",
    ),
    (
        "changed-later",
        "let mut Num a = new Num(0);",
        "if i == 5 do set a <- a.more(); fi val b = a.more(); if b.n > 0 do a.step(); fi",
        "to_string(a.sum())",
        "69996",
    ),
    (
        "inner-loop",
        "let Word a = new Word(\"w0\", 0, \"none\");",
        "if i < 10 do for (let int j = 0; j < 7000; set j <- j + 1) { set a <- a.more(); } fi",
        "a.shown()",
        "w70000 70000 w69999!",
    ),
    // Nothing to free: the round only chooses an object that was there.
    (
        "chooses",
        "let Num a = new Num(1); let Num b = new Num(2);",
        "if i > 5 do set a <- b; fi",
        "to_string(a.n + b.n)",
        "4",
    ),
    (
        "leaves-early",
        "let Word a = new Word(\"w0\", 0, \"none\");",
        "set a <- a.more(); if i == 69000 do break; fi",
        "a.shown()",
        "w69001 69001 w69000!",
    ),
];
#[test]
#[ignore = "needs ATTO_NATIVE_BUILDER, the runtime linker of atto-source.llvm"]
fn loops_free_the_objects_they_replace() {
    let builder = std::env::var("ATTO_NATIVE_BUILDER")
        .expect("ATTO_NATIVE_BUILDER: path of atto-source.llvm/scripts/build-native-source-cli.sh");
    let path = std::env::temp_dir().join(format!("atto-objects-{}", std::process::id()));
    fs::create_dir(&path).expect("exclusive test directory");
    let dir = Dir(path.canonicalize().unwrap());
    for (name, before, each, shown, expected) in KEPT {
        in_both(&dir, &builder, NUM, name, (before, each, shown), expected);
    }
}
/// Runs 70,000 rounds in a function that waits and in one that does not.
fn in_both(
    dir: &Dir,
    builder: &str,
    classes: &str,
    name: &str,
    (before, each, shown): (&str, &str, &str),
    expected: &str,
) {
    let code = format!(
        "{before}
  for (let int i = 0; i < 70000; set i <- i + 1) {{ {each} }}"
    );
    let waits = format!(
        "{classes}pub susp fnc main(): int {{
  {code}
  stdio.println({shown});
  return 42;
}}\n"
    );
    let plain = format!(
        "{classes}fnc work(): String {{
  {code}
  return {shown};
}}
pub susp fnc main(): int {{ stdio.println(work()); return 42; }}\n"
    );
    for (kind, source) in [("waits", waits), ("plain", plain)] {
        let name = format!("{name}-{kind}");
        assert_eq!(run(dir, builder, &name, &source, ""), expected, "{name}");
    }
}
/// Two variables with one object still share it after the round.
#[test]
#[ignore = "needs ATTO_NATIVE_BUILDER, the runtime linker of atto-source.llvm"]
fn variables_still_share_an_object() {
    let builder = std::env::var("ATTO_NATIVE_BUILDER")
        .expect("ATTO_NATIVE_BUILDER: path of atto-source.llvm/scripts/build-native-source-cli.sh");
    let path = std::env::temp_dir().join(format!("atto-shared-{}", std::process::id()));
    fs::create_dir(&path).expect("exclusive test directory");
    let dir = Dir(path.canonicalize().unwrap());
    for (name, each, expected) in [
        ("lent", "set a <- a.more(); set b <- a;", "70000 70000"),
        (
            "handed-over",
            "set a <- a.more(); set b <- take! a; set a <- b.more();",
            "140000 139999",
        ),
    ] {
        let source = format!(
            "{NUM}pub susp fnc main(): int {{
  let Num a = new Num(0);
  let Num b = new Num(0);
  for (let int i = 0; i < 70000; set i <- i + 1) {{ {each} }}
  stdio.println(to_string(a.sum()) + \" \" + to_string(b.sum()));
  return 42;
}}\n"
        );
        assert_eq!(run(&dir, &builder, name, &source, ""), expected, "{name}");
    }
}

const BOXES: &str = "
define class Limbs as
  let Array<int> items;
  pub let int n;
  constructor(rebind Array<int> items, int n) { self.items = take! items; self.n = n; }
  pub sum(): int {
    let int t = 0;
    for (let int i = 0; i < self.items.size; set i <- i + 1) { set t <- t + self.items.get(i); }
    return t + self.n;
  }
  pub more(): Limbs {
    let mut Array<int> out = new Array<int>();
    for (let int i = 0; i < self.items.size; set i <- i + 1) { out.add(self.items.get(i)); }
    if self.items.size < 9 do out.add(self.items.size); fi
    return new Limbs(take! out, self.n + 1);
  }
end
define class Tag as
  let Array<int> left;
  pub let String name;
  let Array<double> right;
  constructor(rebind Array<int> left, String name, rebind Array<double> right) {
    self.left = take! left; self.name = name; self.right = take! right;
  }
  pub next(int n): Tag { return new Tag([n, n + 1], \"t\" + to_string(n), [0.5, 1.5, 2.5]); }
  pub shown(): String {
    return self.name + \" \" + to_string(self.left.get(0) + self.left.get(1)) + \" \"
      + to_string(self.right.get(2)) + \" \" + to_string(self.right.size);
  }
end
fnc first_limbs(): Limbs { let mut Array<int> out = new Array<int>(); out.add(1); return new Limbs(take! out, 0); }
fnc grown(Limbs old, int times): Limbs {
  let Limbs a = old.more();
  for (let int i = 1; i < times; set i <- i + 1) { set a <- a.more(); }
  return a;
}
fnc tag(): Tag { return new Tag([0, 1], \"none\", [0.5]); }
";
/// Loops that replace an object with arrays of its own.
const WITH_ARRAYS: [(&str, &str, &str, &str, &str); 12] = [
    (
        "box",
        "let Limbs a = first_limbs();",
        "set a <- a.more();",
        "to_string(a.sum())",
        "70037",
    ),
    (
        "tag",
        "let Tag a = tag();",
        "set a <- a.next(i);",
        "a.shown()",
        "t69999 139999 2.5 3",
    ),
    (
        "two",
        "let Limbs a = first_limbs(); let Tag b = tag();",
        "set a <- a.more(); set b <- b.next(i);",
        "to_string(a.sum()) + \" \" + b.shown()",
        "70037 t69999 139999 2.5 3",
    ),
    // The arrays of round 30,000 have to survive the rounds after it.
    (
        "sometimes",
        "let Limbs a = first_limbs(); let int t = 0;",
        "val b = a.more(); set t <- t + b.n; if i == 30000 do set a <- a.more(); fi",
        "to_string(a.sum()) + \" \" + to_string(t)",
        "3 109999",
    ),
    (
        "shared",
        "let Limbs a = first_limbs(); let Limbs b = first_limbs();",
        "set a <- a.more(); set b <- a;",
        "to_string(a.sum()) + \" \" + to_string(b.sum())",
        "70037 70037",
    ),
    (
        "leaves-early",
        "let Limbs a = first_limbs();",
        "set a <- a.more(); val c = a.more(); if c.n == 60001 do break; fi",
        "to_string(a.sum())",
        "60037",
    ),
    (
        "inner-loop",
        "let Limbs a = first_limbs(); let int t = 0;",
        "let Limbs c = first_limbs(); for (let int j = 0; j < 4; set j <- j + 1) { set c <- c.more(); set a <- a.more(); } set t <- t + c.n;",
        "to_string(a.sum()) + \" \" + to_string(t)",
        "280037 280000",
    ),
    // The loop in the function needs no new slots in each round of this one.
    (
        "loop-in-function",
        "let Limbs a = first_limbs();",
        "set a <- grown(a, 3);",
        "to_string(a.sum())",
        "210037",
    ),
    (
        "older-arrays",
        "let Array<int> old = [7, 8]; let Limbs a = first_limbs(); let Limbs z = first_limbs().more();",
        "set a <- a.more();",
        "to_string(a.sum() + old.get(1)) + \" \" + to_string(z.more().sum())",
        "70045 6",
    ),
    (
        "chooses",
        "let Limbs a = first_limbs(); let Limbs b = first_limbs().more();",
        "val Array<int> x = [i]; if x.get(0) == 9 do set a <- b; fi",
        "to_string(a.sum() + b.sum())",
        "6",
    ),
    (
        "no-object",
        "let int t = 0;",
        "val Array<int> x = \"ab\".codepoints(); set t <- t + x.size;",
        "to_string(t)",
        "140000",
    ),
    (
        "continues",
        "let Limbs a = first_limbs();",
        "if i == 5 do set a <- a.more(); continue; fi set a <- a.more();",
        "to_string(a.sum())",
        "70037",
    ),
];
#[test]
#[ignore = "needs ATTO_NATIVE_BUILDER, the runtime linker of atto-source.llvm"]
fn loops_free_the_arrays_of_objects_they_replace() {
    let builder = std::env::var("ATTO_NATIVE_BUILDER")
        .expect("ATTO_NATIVE_BUILDER: path of atto-source.llvm/scripts/build-native-source-cli.sh");
    let path = std::env::temp_dir().join(format!("atto-arrays-{}", std::process::id()));
    fs::create_dir(&path).expect("exclusive test directory");
    let dir = Dir(path.canonicalize().unwrap());
    for (name, before, each, shown, expected) in WITH_ARRAYS {
        in_both(&dir, &builder, BOXES, name, (before, each, shown), expected);
    }
}
/// A round that waits, returns or throws may leave without freeing its arrays.
#[test]
#[ignore = "needs ATTO_NATIVE_BUILDER, the runtime linker of atto-source.llvm"]
fn loops_that_end_in_another_way_keep_their_arrays() {
    let builder = std::env::var("ATTO_NATIVE_BUILDER")
        .expect("ATTO_NATIVE_BUILDER: path of atto-source.llvm/scripts/build-native-source-cli.sh");
    let path = std::env::temp_dir().join(format!("atto-ends-{}", std::process::id()));
    fs::create_dir(&path).expect("exclusive test directory");
    let dir = Dir(path.canonicalize().unwrap());
    for (name, program, expected) in [
        (
            "helper",
            "susp fnc work(): int {
  let Limbs a = first_limbs();
  for (let int i = 0; i < 70000; set i <- i + 1) { set a <- a.more(); }
  stdio.println(to_string(a.sum()));
  return a.n;
}
pub susp fnc main(): int { val int x = await work(); return x - 69958; }",
            "70037",
        ),
        (
            "returns",
            "susp fnc find(int n): int {
  let Limbs a = first_limbs();
  for (let int i = 0; i < 20; set i <- i + 1) { set a <- a.more(); if a.n == n do return a.n; fi }
  stdio.println(\"no\");
  return 0;
}
pub susp fnc main(): int {
  let int t = 0;
  for (let int i = 0; i < 300; set i <- i + 1) { val int x = await find(8); set t <- t + x; }
  stdio.println(to_string(t));
  return 42;
}",
            "2400",
        ),
        (
            "throws",
            "fnc bad(int i): int { if i == 2 do throw new Error(\"x\"); fi return i; }
pub susp fnc main(): int {
  let int t = 0;
  for (let int j = 0; j < 500; set j <- j + 1) {
    try {
      let Limbs a = first_limbs();
      for (let int i = 0; i < 9; set i <- i + 1) { set a <- a.more(); val int b = bad(i); }
    } catch (Error e) { set t <- t + 4; }
  }
  stdio.println(to_string(t));
  return 42;
}",
            "2000",
        ),
        (
            "throws-early",
            "fnc bad(int i): int { if i >= 0 do throw new Error(\"x\"); fi return i; }
pub susp fnc main(): int {
  let int t = 0;
  for (let int j = 0; j < 9000; set j <- j + 1) {
    try {
      for (let int i = 0; i < 9; set i <- i + 1) {
        val int b = bad(i);
        val Array<int> x = [b];
        set t <- t + x.size;
      }
    } catch (Error e) { set t <- t + 2; }
  }
  stdio.println(to_string(t));
  return 42;
}",
            "18000",
        ),
        (
            "prints",
            "pub susp fnc main(): int {
  let Limbs a = first_limbs();
  for (let int i = 0; i < 300; set i <- i + 1) { set a <- a.more(); stdio.print(\"\"); }
  stdio.println(to_string(a.sum()));
  return 42;
}",
            "337",
        ),
    ] {
        let source = format!("{BOXES}{program}\n");
        assert_eq!(run(&dir, &builder, name, &source, ""), expected, "{name}");
    }
}
