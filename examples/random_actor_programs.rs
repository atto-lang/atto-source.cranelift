//! Writes small random programs with actors, for `scripts/check-actor-models.sh`:
//! `cargo run --example random_actor_programs -- DIRECTORY COUNT [SEED]`.
//!
//! Each program has a sender and one or two sinks. Their receives read and write
//! state, wait, send, print, loop, call functions and fail, in any order, so the
//! result often depends on the schedule. Some sinks take an enum with a String,
//! some actors have a stop hook, and some are stopped by `main`.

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

/// A number that the receive can use. `locals` are `v0`, `v1`, ...
fn number(r: &mut Random, locals: usize) -> String {
    match r.below(5) {
        0 => r.below(4).to_string(),
        1 | 2 if locals > 0 => format!("v{}", r.below(locals as u64)),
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

fn statements(r: &mut Random, sender: bool, jobs: bool) -> String {
    let mut out = String::new();
    let mut locals = 0;
    for _ in 0..2 + r.below(5) {
        let value = number(r, locals);
        let few = 1 + r.below(3);
        let line = match r.below(if sender { 9 } else { 7 }) {
            0 | 1 => {
                locals += 1;
                let field = read(r.of(&["a", "b"]));
                format!("val int v{} = {field};", locals - 1)
            }
            2 => {
                let (field, other) = (r.of(&["a", "b"]), r.of(&["s.a", "s.b", "0"]));
                write(field, &format!("{other} + {value}"))
            }
            3 => format!("await process.sleep_async({few});"),
            4 => {
                let compare = r.of(&["<", ">", "eq"]);
                let then = write("a", "s.a * 2 + 1");
                format!("if {value} {compare} {few} {{ {then} }}")
            }
            5 => {
                let body = write("b", "s.b + i + n");
                format!("for (let int i = 0; i < {few}; set i <- i + 1) {{ {body} }}")
            }
            6 => format!("if n eq {few} do panic! new Error(\"planned\"); fi"),
            _ => format!("to.send({});", job(r, &value, jobs)),
        };
        out += &format!("    {line}\n");
    }
    out
}

fn actor(r: &mut Random, name: &str, sender: bool, jobs: bool) -> String {
    let form = r.of(&["serial actor", "actor"]);
    let first = r.below(3);
    let peer = if sender {
        " let ActorRef<Sink> to;"
    } else {
        ""
    };
    let mut out = format!(
        "define {form} {name} as\n  state {{ let int a = {first}; let int b = 0;{peer} }}\n"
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
    out += &statements(r, sender, jobs);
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
    let mut out = String::from(
        "fnc twice(int x, int y): int {\n  if y eq 0 do return x; fi\n  return x * 2 + y;\n}\n",
    );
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
    for _ in 0..if two { 1 } else { 2 } {
        out += &format!("  sender.send({});\n", r.below(4));
    }
    if r.below(2) == 0 {
        let value = r.below(4).to_string();
        out += &format!("  sink.send({});\n", job(r, &value, jobs));
    }
    out += match r.below(4) {
        0 => "  stop! sender;\n  await sender.get_done();\n  stdio.println(\"sender done\");\n",
        // The sender may still be sending to it.
        1 => {
            "  await process.sleep_async(2);\n  stop! sink;\n  sender.send(0);\n  await sink.get_done();\n  stdio.println(\"sink done\");\n"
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
