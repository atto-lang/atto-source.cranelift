//! Event-sourced actors for the rest of a program.
//!
//! `define durable actor X implements EventSourced<...>` is compiled by itself. A file
//! that imports it gets a class with the same name instead, which names one actor, and
//! makes commands for it and questions for its state (atto-spec
//! architecture/actor-transactions-v1.md). The library file `std.distributed.transaction`
//! sends them.
use crate::event_sourced_reader::event_sourced::{self, Actor, Case, Scalar, Shape, Type};

/// The first line of the source that [`callable`] returns.
const MARK: &str = "// The callers' side of an event-sourced actor.\n";

/// True if `source` comes from [`callable`]. Then the actor itself is in the file.
#[allow(dead_code)] // For compilers that also run the actor.
pub(crate) fn is_callable(source: &str) -> bool {
    source.starts_with(MARK)
}

/// What a file with an event-sourced actor offers to the files that import it. None for
/// any other file. `words` are the words of `source` without comments and quoted text.
pub(crate) fn callable(source: &str, words: &[&str]) -> Result<Option<String>, String> {
    let Some(at) = words
        .windows(4)
        .position(|found| matches!(found, ["actor", _, "implements", "EventSourced"]))
    else {
        return Ok(None);
    };
    let actor = event_sourced::compile(source)?;
    // `define pub durable actor X`, and `pub define` or `define pub enum C`.
    let public = words[..at].ends_with(&["pub", "durable"]);
    Ok(Some(class(&actor, public, words)?))
}

fn class(actor: &Actor, public: bool, words: &[&str]) -> Result<String, String> {
    let name = &actor.name;
    let command = &actor.types[actor.command];
    if actor.effects.is_some() {
        return Err(format!(
            "E_EVENT_SOURCED_CALL: {name} publishes messages, and only a host program can send those so far"
        ));
    }
    let visible = if public { "pub " } else { "" };
    let mut commands = String::new();
    let (takes, arms) = match &command.shape {
        Shape::Scalar(kind) => (
            type_name(*kind).to_owned(),
            made("", &[("atto_command", *kind)]),
        ),
        Shape::Record(_) => {
            return Err(format!(
                "E_EVENT_SOURCED_CALL: {name} takes the record {}; a program can send only commands of an enum, int, bool or string",
                command.name
            ));
        }
        Shape::Enum(cases) => {
            if public && !shown(words, "enum", &command.name) {
                return Err(format!(
                    "E_EVENT_SOURCED_CALL: {name} is public, so its commands must be too: define pub enum {}",
                    command.name
                ));
            }
            commands = format!("define {visible}enum {} {{", command.name);
            let mut arms = "    do match atto_command over\n".to_owned();
            for (position, case) in cases.iter().enumerate() {
                let fields: Vec<_> = case.fields.iter().map(|(n, k)| (n.as_str(), *k)).collect();
                let join = |show: &dyn Fn(&(&str, Scalar)) -> String| {
                    let shown: Vec<_> = fields.iter().map(show).collect();
                    if shown.is_empty() {
                        String::new()
                    } else {
                        format!(" {{ {} }}", shown.join(", "))
                    }
                };
                commands += &format!(
                    "{} {}{}",
                    if position == 0 { "" } else { "," },
                    case.name,
                    join(&|(name, kind)| format!("{name}: {}", type_name(*kind)))
                );
                let number = (position + 1).to_string();
                arms += &format!(
                    "      on {}.{}{} -> {{ {} }}\n",
                    command.name,
                    case.name,
                    join(&|(name, _)| (*name).to_owned()),
                    made(&format!("{}:{number}", number.len()), &fields)
                );
            }
            commands += " }\n";
            (command.name.clone(), arms + "    end\n")
        }
    };
    let (space, stored) = (&actor.namespace, actor.stored_type());
    let to = format!("{}:{space}{}:{stored}", space.len(), stored.len());
    let (type_of_state, state) = state(actor, public, words, &to);
    Ok(format!(
        "{MARK}use namespace {space};
import module transaction as atto_transaction from std.distributed.transaction;
{commands}{type_of_state}define {visible}class {name} as
  val String atto_key;
  pub static fnc ref_for(String key): {name} {{ return new {name}(key); }}
  pub fnc command({takes} atto_command): atto_transaction.ActorCommand {{
    const atto_to = \"{to}\" + atto_transaction.item(self.atto_key);
{arms}  }}
{state}end
"
    ))
}

/// The type of the state for the importers, and the method that asks for it. Both are empty
/// if the actor is public and its state is not.
fn state(actor: &Actor, public: bool, words: &[&str], to: &str) -> (String, String) {
    let Type { name, shape } = &actor.types[actor.state];
    let visible = if public { "pub " } else { "" };
    let (kind, text, made) = match shape {
        Shape::Scalar(kind) => {
            let made = format!("return {};", read("atto_text", *kind));
            ("", String::new(), made)
        }
        // A class, because programs have no records. Nobody can change its fields.
        Shape::Record(record) => {
            let mut text = format!("define {visible}class {name} as\n");
            for (field, kind) in &record.fields {
                text += &format!("  pub val {} {field};\n", type_name(*kind));
            }
            let fields: Vec<_> = read_all(record, 0)
                .into_iter()
                .map(|(_, value)| value)
                .collect();
            let made = format!(
                "const atto_parts = atto_transaction.items(atto_text);\n  return new {name}({});",
                fields.join(", ")
            );
            ("record", text + "end\n", made)
        }
        Shape::Enum(cases) => {
            let (mut shown, mut made) = (Vec::new(), String::new());
            made += "const atto_parts = atto_transaction.items(atto_text);\n";
            for (position, case) in cases.iter().enumerate() {
                let fields: Vec<_> = case
                    .fields
                    .iter()
                    .map(|(field, kind)| format!("{field}: {}", type_name(*kind)))
                    .collect();
                let values: Vec<_> = read_all(case, 1)
                    .into_iter()
                    .map(|(field, value)| format!("{field}: {value}"))
                    .collect();
                shown.push(format!("{}{}", case.name, braces(&fields)));
                let value = format!("{name}.{}{}", case.name, braces(&values));
                // The runtime gives no other number.
                made += &if position + 1 == cases.len() {
                    format!("  return {value};")
                } else {
                    format!(
                        "  if atto_parts.get(0) == \"{}\" do return {value}; fi\n",
                        position + 1
                    )
                };
            }
            let text = format!("define {visible}enum {name} {{ {} }}\n", shown.join(", "));
            ("enum", text, made)
        }
    };
    if public && !kind.is_empty() && !shown(words, kind, name) {
        return Default::default();
    }
    let name = match shape {
        Shape::Scalar(kind) => type_name(*kind),
        _ => name,
    };
    (
        format!("{text}fnc atto_state(String atto_text): {name} {{\n  {made}\n}}\n"),
        format!(
            "  pub fnc state(): atto_transaction.ActorState<{name}> {{
    return new atto_transaction.ActorState<{name}>(\"{to}\" + atto_transaction.item(self.atto_key), atto_state);
  }}\n"
        ),
    )
}

/// True if the file has `define pub KIND NAME` or `pub define KIND NAME`.
fn shown(words: &[&str], kind: &str, name: &str) -> bool {
    words.windows(4).any(|found| {
        found[2..] == [kind, name] && matches!(found[..2], ["define", "pub"] | ["pub", "define"])
    })
}

fn braces(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        _ => format!(" {{ {} }}", parts.join(", ")),
    }
}

/// Each field and its value, from the texts `atto_parts` after the first `skip`.
fn read_all(case: &Case, skip: usize) -> Vec<(&str, String)> {
    let fields = case.fields.iter().enumerate();
    fields
        .map(|(at, (name, kind))| {
            (
                name.as_str(),
                read(&format!("atto_parts.get({})", at + skip), *kind),
            )
        })
        .collect()
}

fn read(text: &str, kind: Scalar) -> String {
    match kind {
        Scalar::Int => format!("atto_transaction.number({text})"),
        Scalar::Bool => format!("{text} == \"true\""),
        Scalar::Text => text.to_owned(),
    }
}

fn type_name(kind: Scalar) -> &'static str {
    match kind {
        Scalar::Int => "int",
        Scalar::Bool => "bool",
        Scalar::Text => "String",
    }
}

/// Returns the command as text: the actor, the number of the case, and its fields in
/// stored order, each with its length.
fn made(number: &str, fields: &[(&str, Scalar)]) -> String {
    let mut text = format!("atto_to + \"{number}\"");
    for (name, kind) in fields {
        text += &match kind {
            Scalar::Text => format!(" + atto_transaction.item({name})"),
            _ => format!(" + atto_transaction.item(to_string({name}))"),
        };
    }
    format!("return new atto_transaction.ActorCommand({text});")
}
