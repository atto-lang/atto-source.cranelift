//! Who sends which message to whom, for an operator who deploys a new version
//! of some actor types (`atto deploy plan`). Two versions of a program that
//! send each other changed messages have to be switched in the right order.
//!
//! Tab-separated lines. `-` stands for the code outside the general actors.
//!
//!   takes   ACTOR  TYPE          one for each message type
//!   sends   FROM   ACTOR  TYPE   a send in code that FROM can reach
//!   starts  FROM   ACTOR         a spawn or reservation in that code
//!   outside ACTOR  OPERATION     the first thing in its `receive` that reaches
//!                                outside the actor, or `-`. Sends and output do
//!                                not count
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

/// What each function and task does, and which others it calls.
struct Bodies {
    functions: Vec<purity::Mailed>,
    tasks: Vec<purity::Mailed>,
}
impl Bodies {
    fn of(program: &Program) -> Self {
        let body = |function: &Function| purity::mailed(&function.body);
        Self {
            functions: program.functions.iter().map(body).collect(),
            tasks: program.tasks.iter().map(|t| body(&t.function)).collect(),
        }
    }
    fn reach(&self, roots: Reached) -> Reached {
        let mut found = Reached::default();
        let mut open: Vec<_> = roots.functions.into_iter().map(|f| (false, f)).collect();
        open.extend(roots.tasks.into_iter().map(|t| (true, t)));
        while let Some((task, index)) = open.pop() {
            let (seen, all) = if task {
                (&mut found.tasks, &self.tasks)
            } else {
                (&mut found.functions, &self.functions)
            };
            if seen.insert(index) {
                let does = &all[index];
                open.extend(does.calls.iter().map(|f| (false, *f)));
                open.extend(does.tasks.iter().map(|t| (true, *t)));
            }
        }
        found
    }
    fn all<'a>(&'a self, reached: &'a Reached) -> impl Iterator<Item = &'a purity::Mailed> {
        let functions = reached.functions.iter().map(|f| &self.functions[*f]);
        functions.chain(reached.tasks.iter().map(|t| &self.tasks[*t]))
    }
    /// A receive without any of these can run on a copy of the actor and leave no
    /// trace: the copy drops what it sends and prints.
    fn outside(&self, receive: usize) -> Option<&'static str> {
        let reached = self.reach(Reached {
            tasks: [receive].into(),
            ..Reached::default()
        });
        self.all(&reached).find_map(|does| does.outside)
    }
}

/// The `outside` of each general actor, empty for `-`.
pub(crate) fn actor_outside(program: &Program) -> Vec<&'static str> {
    let bodies = Bodies::of(program);
    let receives = program.mail_actors.iter().map(|actor| actor.receive);
    receives
        .map(|receive| bodies.outside(receive).unwrap_or_default())
        .collect()
}

pub(crate) fn actor_messages(program: &Program) -> String {
    let bodies = Bodies::of(program);
    let actors = &program.mail_actors;
    let takes: Vec<_> = actors.iter().map(|a| types(&a.contract.messages)).collect();
    let own: Vec<Reached> = actors
        .iter()
        .map(|actor| {
            let hooks = [Some(actor.start), Some(actor.receive), actor.tear_down];
            bodies.reach(Reached {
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
        functions: nobody(bodies.functions.len(), |r| &r.functions),
        tasks: nobody(bodies.tasks.len(), |r| &r.tasks),
    };
    roots.functions.insert(program.entry);
    roots.functions.extend(&program.serve_callbacks);
    let outside = bodies.reach(roots);

    let mut lines = BTreeSet::new();
    let mut add = |from: &str, reached: &Reached, lists: &[&str]| {
        for does in bodies.all(reached) {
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
    for actor in actors {
        let operation = bodies.outside(actor.receive).unwrap_or("-");
        let _ = writeln!(text, "outside\t{}\t{operation}", actor.name);
    }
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
