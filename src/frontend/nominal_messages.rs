//! Who sends which message to whom, for an operator who deploys a new version
//! of some actor types (`atto deploy plan`). Two versions of a program that
//! send each other changed messages have to be switched in the right order.
//!
//! Tab-separated lines. `-` stands for the code outside the general actors.
//!
//!   takes   ACTOR  TYPE          one for each message type
//!   sends   FROM   ACTOR  TYPE   a send in code that FROM can reach
//!   starts  FROM   ACTOR         a spawn or reservation in that code
//!
//! Types are written as in the mail contract that the runtime compares. A line
//! too many only makes the order stricter. One too few could let a message
//! arrive that its receiver cannot read, so in doubt there is a line.
use super::*;
use std::collections::BTreeSet;
use std::fmt::Write;

#[derive(Default)]
struct Reached {
    functions: BTreeSet<usize>,
    tasks: BTreeSet<usize>,
}

pub(crate) fn actor_messages(program: &Program) -> String {
    let body = |function: &Function| purity::mailed(&function.body);
    let functions: Vec<_> = program.functions.iter().map(body).collect();
    let tasks: Vec<_> = program.tasks.iter().map(|t| body(&t.function)).collect();
    let reach = |roots: Reached| {
        let mut found = Reached::default();
        let mut open: Vec<_> = roots.functions.into_iter().map(|f| (false, f)).collect();
        open.extend(roots.tasks.into_iter().map(|t| (true, t)));
        while let Some((task, index)) = open.pop() {
            let (seen, all) = if task {
                (&mut found.tasks, &tasks)
            } else {
                (&mut found.functions, &functions)
            };
            if seen.insert(index) {
                let does = &all[index];
                open.extend(does.calls.iter().map(|f| (false, *f)));
                open.extend(does.tasks.iter().map(|t| (true, *t)));
            }
        }
        found
    };

    let actors = &program.mail_actors;
    let takes: Vec<_> = actors.iter().map(|a| types(&a.contract.messages)).collect();
    let own: Vec<Reached> = actors
        .iter()
        .map(|actor| {
            let hooks = [Some(actor.start), Some(actor.receive), actor.tear_down];
            reach(Reached {
                tasks: hooks.into_iter().flatten().collect(),
                ..Reached::default()
            })
        })
        .collect();
    // All that no actor reaches runs outside them, if it runs at all.
    let nobody = |all: usize, of: fn(&Reached) -> &BTreeSet<usize>| -> BTreeSet<usize> {
        let outside = |index: &usize| !own.iter().any(|reached| of(reached).contains(index));
        (0..all).filter(outside).collect()
    };
    let mut roots = Reached {
        functions: nobody(functions.len(), |r| &r.functions),
        tasks: nobody(tasks.len(), |r| &r.tasks),
    };
    roots.functions.insert(program.entry);
    roots.functions.extend(&program.serve_callbacks);
    let outside = reach(roots);

    let mut lines = BTreeSet::new();
    let mut add = |from: &str, reached: &Reached, lists: &[&str]| {
        let bodies = reached.functions.iter().map(|f| &functions[*f]);
        for does in bodies.chain(reached.tasks.iter().map(|t| &tasks[*t])) {
            for (actor, message) in &does.sends {
                let message = takes[*actor][*message];
                lines.insert(format!("sends\t{from}\t{}\t{message}", actors[*actor].name));
            }
            for actor in &does.starts {
                lines.insert(format!("starts\t{from}\t{}", actors[*actor].name));
            }
            // The targets of a broadcast are values. They can be any actors that
            // take the message of a list that the sender keeps.
            for list in lists.iter().filter(|_| does.broadcasts) {
                for (to, _) in actors.iter().zip(&takes).filter(|(_, t)| t.contains(list)) {
                    lines.insert(format!("sends\t{from}\t{}\t{list}", to.name));
                }
            }
        }
    };
    add("-", &outside, &[]);
    for (actor, reached) in actors.iter().zip(&own) {
        add(&actor.name, reached, &lists(&actor.contract.state));
    }

    let mut text = String::new();
    for (actor, messages) in actors.iter().zip(&takes) {
        for message in messages {
            let _ = writeln!(text, "takes\t{}\t{message}", actor.name);
        }
    }
    lines.iter().for_each(|line| {
        let _ = writeln!(text, "{line}");
    });
    text
}

/// How much of `text` is before the comma or the bracket that ends its first type.
fn first(text: &str) -> usize {
    let mut depth = 0usize;
    for (at, c) in text.char_indices() {
        match c {
            '{' | '<' | '[' => depth += 1,
            '}' | '>' | ']' if depth == 0 => return at,
            '}' | '>' | ']' => depth -= 1,
            ',' if depth == 0 => return at,
            _ => {}
        }
    }
    text.len()
}
/// The message types in a contract, which has commas between them.
fn types(mut contract: &str) -> Vec<&str> {
    let mut found = Vec::new();
    while !contract.is_empty() {
        let (one, rest) = contract.split_at(first(contract));
        found.push(one);
        contract = rest.strip_prefix(',').unwrap_or_default();
    }
    found
}
/// The message type of every target list in the state.
fn lists(state: &str) -> Vec<&str> {
    let after = state.split_inclusive("ActorTargets<").map(str::len);
    let mut at = 0;
    let mut found = Vec::new();
    for length in after {
        at += length;
        if state[..at].ends_with("ActorTargets<") {
            found.push(&state[at..at + first(&state[at..])]);
        }
    }
    found
}

#[cfg(test)]
#[path = "nominal_messages_test.rs"]
mod tests;
