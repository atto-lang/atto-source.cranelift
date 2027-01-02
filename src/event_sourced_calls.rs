//! Event-sourced actors for the rest of a program.
//!
//! `define durable actor X implements EventSourced<...>` is compiled by itself. A file
//! that imports it gets a class with the same name instead, which names one actor and
//! makes commands for it (atto-spec architecture/actor-transactions-v1.md). The library
//! file `std.distributed.transaction` sends them.
use crate::event_sourced_reader::event_sourced::{self, Actor, Scalar, Shape};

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
            let shown = words.windows(4).any(|found| {
                found[2..] == ["enum", &command.name]
                    && matches!(found[..2], ["define", "pub"] | ["pub", "define"])
            });
            if public && !shown {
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
    Ok(format!(
        "{MARK}use namespace {space};
import module transaction as atto_transaction from std.distributed.transaction;
{commands}define {visible}class {name} as
  val String atto_key;
  pub static fnc ref_for(String key): {name} {{ return new {name}(key); }}
  pub fnc command({takes} atto_command): atto_transaction.ActorCommand {{
    const atto_to = \"{}:{space}{}:{stored}\" + atto_transaction.item(self.atto_key);
{arms}  }}
end
",
        space.len(),
        stored.len(),
    ))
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
