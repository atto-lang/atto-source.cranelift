//! Writes small random programs with actors, for `scripts/check-actor-models.sh`:
//! `cargo run --example random_actor_programs -- DIRECTORY COUNT [SEED]`.
//!
//! Each program has a sender and one or two sinks. Their receives read and write
//! state, wait, send, print, loop, call functions and fail, in any order, so the
//! result often depends on the schedule. They also start tasks, some of them in a
//! `task scope`, and other actors, clean up, catch errors, keep numbers in an Array and look at refused mail.
//! Some sinks take an enum with a String, some actors have hooks, some are started
//! in a loop, some fail until they end, and some are stopped by `main`.

struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
    fn of<'a>(&mut self, all: &[&'a str]) -> &'a str {
        all[self.below(all.len() as u64) as usize]
    }
}

fn read(field: &str) -> String {
    format!("self.handle_state(critical-read |s| -> s.{field})")
}

fn write(field: &str, value: &str) -> String {
    format!("self.handle_state(critical-write |s| -> {{ s.{field} = {value}; }});")
}

/// A number that the code can use. `names` are its locals.
fn number(r: &mut Random, names: &[String]) -> String {
    match r.below(5) {
        0 => r.below(4).to_string(),
        1 | 2 if !names.is_empty() => names[r.below(names.len() as u64) as usize].clone(),
        3 => format!("twice(n, {})", r.below(3)),
        _ => "n".into(),
    }
}

/// A message for a sink.
fn job(r: &mut Random, value: &str, jobs: bool) -> String {
    match jobs {
        false => value.into(),
        true if r.below(4) == 0 => "Job.Skip".into(),
        true => {
            let word = r.of(&["x", "#y", "z z"]);
            format!("Job.Do {{ n: {value}, word: \"{word}\" }}")
        }
    }
}

/// Where statements are written.
struct Place {
    sender: bool,
    jobs: bool,
    /// Tasks and some cleanups cannot use the state.
    state: bool,
    /// Blocks around it.
    depth: u32,
    /// The names that are used up, and how many parts with many schedules may
    /// still come.
    used: u32,
    left: u32,
}

/// A few statements, each on a line of its own.
fn statements(r: &mut Random, at: &mut Place, names: &[String], count: u64) -> String {
    let mut names = names.to_vec();
    let mut out = String::new();
    for _ in 0..count {
        let value = number(r, &names);
        let few = 1 + r.below(3);
        let fresh = |at: &mut Place| {
            at.used += 1;
            format!("v{}", at.used)
        };
        let line = match r.below(if at.sender { 22 } else { 19 }) {
            0 | 1 if at.state => {
                let name = fresh(at);
                let field = read(r.of(&["a", "b"]));
                names.push(name.clone());
                format!("val int {name} = {field};")
            }
            2 if at.state => {
                let (field, other) = (r.of(&["a", "b"]), r.of(&["s.a", "s.b", "0"]));
                write(field, &format!("{other} + {value}"))
            }
            3 => format!("await process.sleep_async({few});"),
            4 if at.state => {
                let compare = r.of(&["<", ">", "eq"]);
                let then = write("a", "s.a * 2 + 1");
                format!("if {value} {compare} {few} {{ {then} }}")
            }
            5 if at.state => {
                let body = write("b", "s.b + i + n");
                format!("for (let int i = 0; i < {few}; set i <- i + 1) {{ {body} }}")
            }
            6 => format!("if n eq {few} do panic! new Error(\"planned\"); fi"),
            7 => format!("if n eq {few} do throw! new Error(\"asked \" + to_string({value})); fi"),
            8 => {
                let name = fresh(at);
                names.push(name.clone());
                format!("val int {name} = Integer.div_trunc(6, {value});")
            }
            9 if at.state => {
                let name = fresh(at);
                names.push(name.clone());
                format!(
                    "self.handle_state(critical-write |s| -> {{ s.seen.add({value}); }});\n    val int {name} = {};",
                    "self.handle_state(critical-read |s| -> { let int sum = 0; for (const x of s.seen) { set sum <- sum * 10 + x; } return sum; })"
                )
            }
            10 if at.depth < 2 => {
                let body = block(r, at, &names);
                let message = "stdio.println(\"caught \" + e.message);";
                format!("try {{\n{body}    }} catch (e) {{ {message} }}")
            }
            11 if at.depth < 2 && at.left > 0 => {
                at.left -= 1;
                let body = block(r, at, &names);
                let waits = match r.below(3) {
                    0 => "await process.sleep_async(1); ",
                    _ => "",
                };
                format!(
                    "try {{\n{body}    }} finally {{ {waits}stdio.println(\"finally \" + to_string({value})); }}"
                )
            }
            12 => format!("defer {{ stdio.println(\"leaves \" + to_string({value})); }};"),
            13 if at.left > 0 => {
                at.left -= 1;
                let (task, name) = (fresh(at), fresh(at));
                let state = std::mem::replace(&mut at.state, false);
                let mut body = block(r, at, &names);
                at.state = state;
                if r.below(3) == 0 {
                    // What it sent counts only after an error, and not after a panic.
                    let send = if at.sender {
                        format!("to.send({}); ", job(r, &value, at.jobs))
                    } else {
                        String::new()
                    };
                    let fails = r.of(&[
                        "throw! new Error(\"lost\")",
                        "panic! new Error(\"planned\")",
                    ]);
                    body += &format!("    {send}if n > {} do {fails}; fi\n", r.below(3));
                }
                let between = block(r, at, &names);
                names.push(name.clone());
                let wait = match r.below(4) {
                    // Nobody waits for it, so an error of it is found at the end.
                    3 => format!("await process.sleep_async(1);\n    val int {name} = {value};"),
                    0 => format!("val int {name} = {value};"),
                    1 => format!(
                        "val got{name} = trap! await {task};\n    let int {name} = 5;\n    if got{name}.is_ok() do set {name} <- got{name}.unwrap(); fi"
                    ),
                    _ => format!("val int {name} = await {task};"),
                };
                format!(
                    "val {task} = task<int> {{\n{body}    return {value};\n    }};\n{between}    {wait}"
                )
            }
            14 if at.left > 0 => {
                at.left -= 1;
                let name = fresh(at);
                names.push(name.clone());
                format!("val int {name} = await slow({value});")
            }
            15 if at.left > 0 => {
                at.left -= 1;
                let name = fresh(at);
                format!("val leaf{name} = await spawn Leaf({value});\n    leaf{name}.send({few});")
            }
            16 => format!("stdio.println(\"at \" + to_string({value}));"),
            17 | 18 if at.left > 0 && at.depth < 2 => scope(r, at, &names),
            19 => {
                let job = job(r, &value, at.jobs);
                format!("if to.send({job}).is_err() do stdio.println(\"refused\"); fi")
            }
            20 | 21 => format!("to.send({});", job(r, &value, at.jobs)),
            _ => continue,
        };
        out += &format!("    {line}\n");
    }
    out
}

/// A `task scope` with one or two tasks. One of them can fail while the code of the
/// scope waits, runs, has ended or has left.
fn scope(r: &mut Random, at: &mut Place, names: &[String]) -> String {
    at.left -= 1;
    at.depth += 1;
    let mut body = String::new();
    for _ in 0..1 + r.below(2) {
        at.used += 1;
        let (task, value, few) = (at.used, number(r, names), r.below(3));
        let waits = r.of(&[
            "",
            "await process.sleep_async(1);",
            "await process.sleep_async(2);",
        ]);
        let fails = r.of(&[
            "throw! new Error(\"lost\")",
            "panic! new Error(\"planned\")",
            "return 7",
        ]);
        let cleans = r.of(&["", "defer { stdio.println(\"task leaves\"); };"]);
        body += &format!(
            "    val t{task} = task<int> {{ {cleans} {waits} if n > {few} do {fails}; fi return {value}; }};\n"
        );
        body += &match r.below(5) {
            0 => format!("    stdio.println(\"got \" + to_string(await t{task}));\n"),
            1 => format!(
                "    try {{ val int got{task} = await t{task}; stdio.println(\"got \" + to_string(got{task})); }} catch (e) {{ stdio.println(\"inside \" + e.message); }}\n"
            ),
            2 => format!("    t{task}.cancel_task();\n"),
            _ => String::new(),
        };
    }
    let count = r.below(3);
    body += &statements(r, at, names, count);
    if at.state && r.below(5) == 0 {
        body += &format!("    if n eq {} do return; fi\n", r.below(4));
    }
    at.depth -= 1;
    let scope = format!("task scope {{\n{body}    }}");
    match r.below(3) {
        0 => scope,
        _ => format!("try {{ {scope} }} catch (e) {{ stdio.println(\"scope \" + e.message); }}"),
    }
}

fn block(r: &mut Random, at: &mut Place, names: &[String]) -> String {
    at.depth += 1;
    let count = 1 + r.below(2);
    let out = statements(r, at, names, count);
    at.depth -= 1;
    out
}

/// Functions and an actor that the others use.
const SHARED: &str = r#"fnc twice(int x, int y): int {
  if y eq 0 do return x; fi
  return x * 2 + y;
}
susp fnc slow(int x): int {
  val later = task<int> { await process.sleep_async(1); return x + 1; };
  if x eq 2 do throw! new Error("too slow"); fi
  await process.sleep_async(1);
  return await later;
}
define actor Leaf as
  state { let int id = 0; }
  init(int id): void using state.write { self.handle_state(critical-write |s| -> { s.id = id; }); }
  receive(ActorMail<int> mail): void using state.read {
    val int id = self.handle_state(critical-read |s| -> s.id);
    stdio.println("leaf " + to_string(id) + ": " + to_string(Integer.div_trunc(4, mail.value - id)));
  }
  tear_down(): void { stdio.println("leaf ends"); }
end
"#;

fn actor(r: &mut Random, name: &str, sender: bool, jobs: bool) -> String {
    let form = r.of(&["serial actor", "actor"]);
    let first = r.below(3);
    let peer = if sender {
        " let ActorRef<Sink> to;"
    } else {
        ""
    };
    let mut out = format!(
        "define {form} {name} as\n  state {{ let int a = {first}; let int b = 0; let Array<int> seen = new Array<int>();{peer} }}\n"
    );
    if sender {
        let keep = write("to", "sink");
        out += &format!("  init(ActorRef<Sink> sink): void using state.write {{ {keep} }}\n");
    }
    let takes = if jobs && !sender { "Job" } else { "int" };
    out += &format!(
        "  susp receive(ActorMail<{takes}> mail): void using state.read, state.write {{\n"
    );
    out += match takes {
        "int" => "    val int n = mail.value;\n",
        _ => {
            "    val got = mail.value;
    val int n = match got over on Job.Skip -> 0, on Job.Do { n } -> n end;
    stdio.println(match got over on Job.Skip -> \"skip\", on Job.Do { word } -> word end);
"
        }
    };
    if sender {
        out += &format!("    val to = {};\n", read("to"));
    }
    let mut place = Place {
        sender,
        jobs,
        state: true,
        depth: 0,
        used: 0,
        left: 2,
    };
    let count = 2 + r.below(4);
    out += &statements(r, &mut place, &[], count);
    let (a, b) = (read("a"), read("b"));
    out += &format!("    val int a = {a};\n    val int b = {b};\n");
    out += &format!(
        "    stdio.println(\"{name} \" + to_string(n) + \": \" + to_string(a) + \" \" + to_string(b));\n  }}\n"
    );
    if r.below(2) == 0 {
        out += &format!(
            "  tear_down(): void using state.read {{ val int a = {a}; stdio.println(\"{name} ends with \" + to_string(a)); }}\n"
        );
    }
    out + "end\n"
}

fn program(r: &mut Random) -> String {
    let (jobs, two) = (r.below(2) == 0, r.below(3) == 0);
    let mut out = String::from(SHARED);
    if jobs {
        out += "define enum Job { Skip, Do { n: int, word: String } }\n";
    }
    out += &actor(r, "Sink", false, jobs);
    out += &actor(r, "Sender", true, jobs);
    out += "pub susp fnc main(): int {\n  val sink = await spawn Sink();\n";
    if two {
        out += "  val other = await spawn Sink();\n  val second = await spawn Sender(other);\n";
        out += &format!("  second.send({});\n", r.below(4));
    }
    out += "  val sender = await spawn Sender(sink);\n";
    match r.below(4) {
        // Two of them, or one that gets the same message until it has had enough.
        0 if !two => {
            let job = job(r, "i", jobs);
            out += &format!(
                "  for (let int i = 0; i < 2; i++) {{ val one = await spawn Sink(); one.send({job}); }}\n"
            );
        }
        1 if !two => {
            out += &format!(
                "  for (let int i = 0; i < 5; i++) {{ sender.send({}); }}\n",
                r.below(4)
            );
        }
        _ => {
            for _ in 0..if two { 1 } else { 2 } {
                out += &format!("  sender.send({});\n", r.below(4));
            }
        }
    }
    if r.below(2) == 0 {
        let value = r.below(4).to_string();
        out += &format!("  sink.send({});\n", job(r, &value, jobs));
    }
    out += match r.below(4) {
        0 => {
            "  stop! sender;\n  try { await sender.get_done(); } catch (e) { stdio.println(e.message); }\n  stdio.println(\"sender done\");\n"
        }
        // The sender may still be sending to it.
        1 => {
            "  await process.sleep_async(2);\n  stop! sink;\n  sender.send(0);\n  try { await sink.get_done(); } catch (e) { stdio.println(e.message); }\n  stdio.println(\"sink done\");\n"
        }
        _ => "",
    };
    out + "  return 0;\n}\n"
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(directory), Some(Ok(count))) = (args.first(), args.get(1).map(|n| n.parse::<u64>()))
    else {
        eprintln!("usage: random_actor_programs DIRECTORY COUNT [SEED]");
        std::process::exit(2);
    };
    let seed: u64 = args.get(2).and_then(|n| n.parse().ok()).unwrap_or(1);
    for index in 0..count {
        // Mixed, so that neighbouring programs are unlike.
        let mut r = Random((seed * 1_000_003 + index + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let path = format!("{directory}/random-{seed}-{index}.atto");
        std::fs::write(&path, program(&mut r)).expect("write a program");
    }
}
