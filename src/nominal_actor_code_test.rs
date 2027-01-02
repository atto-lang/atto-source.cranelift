//! Which edits of a program change the digest of which actor type. The same file
//! is in atto-source.cranelift and atto-source.llvm.
use super::actor_code;
use std::collections::BTreeMap;

const PROGRAM: &str = r#"fnc rate(): int { return 3; }
fnc price(int n): int { return n * rate(); }
fnc label(int n): string { return "item " + to_string(n); }
fnc unused(int n): int { return n + 1; }
define actor Stock as
  state { let int left = 9; }
  receive(ActorMail<int> mail): void using state.write {
    val int rest = self.handle_state(critical-write |s| -> { set s.left <- s.left - mail.value; return s.left; });
    stdio.println(label(rest));
  }
end
define actor Cart as
  state { let int total = 0; }
  receive(ActorMail<int> mail): void using state.write {
    val int sum = self.handle_state(critical-write |s| -> { set s.total <- s.total + price(mail.value); return s.total; });
    stdio.println(label(sum));
    val stock = spawn Stock();
    stock.send(mail.value);
  }
end
define actor Log as
  receive(ActorMail<int> mail): void { stdio.println("log " + to_string(mail.value)); }
end
pub susp fnc main(): int {
  val cart = spawn Cart();
  cart.send(2);
  val log = spawn Log();
  log.send(1);
  return 0;
}
"#;
const EXTRA: &str = "define actor Extra as
  receive(ActorMail<int> mail): void { stdio.println(\"extra\"); }
end
";

fn digests(what: &str, source: &str) -> BTreeMap<String, String> {
    let program = crate::nominal_frontend::parse(source, &[])
        .unwrap_or_else(|error| panic!("{what}: {error}"));
    let code = actor_code(&program).unwrap_or_else(|error| panic!("{what}: {error}"));
    code.lines()
        .map(|line| {
            let (name, digest) = line.rsplit_once('\t').unwrap();
            assert_eq!(digest.len(), 64, "{what}: {line}");
            (name.trim_start_matches("actor\t").into(), digest.into())
        })
        .collect()
}

/// The names whose digest differs, or that only one of both has.
fn changed(what: &str, old: &str, new: &str) -> String {
    let (old, new) = (digests(what, old), digests(what, new));
    let names = old
        .keys()
        .chain(new.keys().filter(|name| !old.contains_key(*name)));
    let differ = names.filter(|name| old.get(*name) != new.get(*name));
    differ.cloned().collect::<Vec<_>>().join(" ")
}

fn edit(edits: &[(&str, &str)]) -> String {
    edits.iter().fold(PROGRAM.to_string(), |text, (from, to)| {
        assert!(text.contains(from), "the program has no {from}");
        text.replace(from, to)
    })
}

#[test]
fn an_edit_changes_every_type_that_can_reach_it_and_no_other() {
    let after = format!("{EXTRA}pub susp");
    let message = [
        (
            "receive(ActorMail<int> mail): void { stdio.println(\"log \" + to_string(mail.value)); }",
            "receive(ActorMail<string> mail): void { stdio.println(\"log \" + mail.value); }",
        ),
        ("log.send(1)", "log.send(\"1\")"),
    ];
    /// What is edited, the replacements, and the types whose digest changes.
    type Case<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str);
    let cases: &[Case] = &[
        ("nothing", &[], ""),
        (
            "a comment",
            &[("define actor Cart", "// new\n\ndefine actor Cart")],
            "",
        ),
        ("an unused function", &[("n + 1;", "n + 2;")], ""),
        ("the name of a function", &[("label(", "title(")], ""),
        ("the name of a local", &[("rest", "other")], ""),
        ("text in one type", &[("\"log \"", "\"LOG \"")], "Log"),
        (
            "a function of one type",
            &[("n * rate()", "n * rate() + 1")],
            "Cart",
        ),
        (
            "a function under that",
            &[("return 3;", "return 4;")],
            "Cart",
        ),
        (
            "a shared function",
            &[("\"item \"", "\"thing \"")],
            "Cart Stock",
        ),
        (
            "a new state field",
            &[(
                "let int left = 9;",
                "let int left = 9;\n  let int more = 0;",
            )],
            "Stock",
        ),
        (
            "the first value of a state field",
            &[("left = 9", "left = 8")],
            "Stock",
        ),
        ("the message type", &message, "Log main"),
        ("main", &[("cart.send(2)", "cart.send(3)")], "main"),
        ("a new type at the end", &[("pub susp", &after)], "Extra"),
    ];
    let wrong: Vec<_> = cases
        .iter()
        .filter_map(|(what, edits, expected)| {
            let found = changed(what, PROGRAM, &edit(edits));
            (found != *expected).then(|| format!("{what}: {found:?}, not {expected:?}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A larger `main` needs more room for itself and leaves the types as they are.
#[test]
fn a_larger_main_changes_no_type() {
    let lines = |count: usize, line: &dyn Fn(usize) -> String| -> String {
        let more: String = (0..count).map(line).collect();
        let end = PROGRAM.rfind("  return 0;").unwrap();
        format!("{}{more}{}", &PROGRAM[..end], &PROGRAM[end..])
    };
    let helper = lines(1, &|_| "  log.send(helper(4));\n".into()).replace(
        "pub susp",
        "fnc helper(int n): int { return n * 7; }\npub susp",
    );
    let first = lines(1, &|_| "  log.send(zero(4));\n".into());
    let cases = [
        ("sends", lines(10, &|n| format!("  cart.send({n});\n"))),
        (
            "locals",
            lines(40, &|n| {
                format!("  val int v{n} = {n} + 1;\n  log.send(v{n});\n")
            }),
        ),
        (
            "text",
            lines(30, &|n| {
                format!("  stdio.println(\"line {n} \" + to_string({n}));\n")
            }),
        ),
        (
            "actors",
            lines(12, &|n| {
                format!("  val more{n} = spawn Cart();\n  more{n}.send({n});\n")
            }),
        ),
        ("a function at the end", helper),
        (
            "a function at the start",
            format!("fnc zero(int n): int {{ return n * 7; }}\n{first}"),
        ),
    ];
    let found = cases.map(|(what, source)| (what, changed(what, PROGRAM, &source)));
    assert!(found.iter().all(|(_, names)| names == "main"), "{found:#?}");
}

/// A call names a type by its position. When another type stands there, the code
/// that starts it does something else, also if it looks the same.
#[test]
fn a_position_stands_for_the_type_that_is_there() {
    let start = PROGRAM.find("define actor Stock").unwrap();
    let (middle, end) = (
        PROGRAM.find("define actor Cart").unwrap(),
        PROGRAM.find("define actor Log").unwrap(),
    );
    let main = PROGRAM.find("pub susp").unwrap();
    let (stock, cart, log) = (
        &PROGRAM[start..middle],
        &PROGRAM[middle..end],
        &PROGRAM[end..main],
    );
    let swapped = format!(
        "{}{log}{cart}{stock}{}",
        &PROGRAM[..start],
        &PROGRAM[main..]
    );
    assert_eq!(changed("swapped", PROGRAM, &swapped), "Cart main");
    // Now Cart starts a Log, from the same position as the Stock before.
    let other = swapped.replace("spawn Stock()", "spawn Log()");
    assert!(changed("another type", PROGRAM, &other).contains("Cart"));
}

/// A send also passes a number, but that is the message and not the type.
#[test]
fn the_name_of_a_type_counts_only_for_code_that_starts_it() {
    let first = edit(&[("define actor Stock", &format!("{EXTRA}define actor Stock"))]);
    let renamed = first.replace("Extra", "Other");
    assert_eq!(changed("renamed", &first, &renamed), "Extra Other");
}

#[test]
fn a_program_without_general_actors_has_no_digests() {
    let program = crate::nominal_frontend::parse("pub susp fnc main(): int { return 0; }\n", &[]);
    assert!(actor_code(&program.unwrap()).is_err());
}
