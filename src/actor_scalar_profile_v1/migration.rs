//! `upgrade from (...)` and `downgrade to (...)` blocks (atto-spec
//! proposals/actor-upgrade-from-syntax-v1.md). A block builds one version's
//! state from another's. Each assignment becomes a scalar function over the
//! fields being read, compiled like any handler of this profile.

use super::{
    ActorGenerationV1, Cursor, FieldDecl, Handler, MAX_FIELDS, MigrationDecl, Tok, deny,
    run_handler,
};

/// How a block gives one field its value. Indexes are into the fields read.
pub(super) enum BlockStep<Code> {
    Carry(usize),
    Initialize(i64),
    Compute(Code),
}

pub(super) struct Block<Code> {
    pub reverse: bool,
    /// Field names of the other version, in source order.
    pub header: Vec<String>,
    /// One per field being built: this actor's fields, or `header` in reverse.
    pub steps: Vec<BlockStep<Code>>,
}

impl<Code> Block<Code> {
    /// Turn the code of every computed step into another form.
    pub fn try_map<To>(
        self,
        mut f: impl FnMut(usize, Code) -> Result<To, String>,
    ) -> Result<Block<To>, String> {
        let steps = self
            .steps
            .into_iter()
            .enumerate()
            .map(|(at, step)| {
                Ok(match step {
                    BlockStep::Carry(from) => BlockStep::Carry(from),
                    BlockStep::Initialize(word) => BlockStep::Initialize(word),
                    BlockStep::Compute(code) => BlockStep::Compute(f(at, code)?),
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Block {
            reverse: self.reverse,
            header: self.header,
            steps,
        })
    }

    pub fn keyword(&self) -> &'static str {
        if self.reverse { "downgrade" } else { "upgrade" }
    }
}

const IMPURE: &str = "E_UPGRADE_MIGRATE_IMPURE: a migration block may only use constants, \
     arithmetic and the fields it is given, not calls or the new state";

/// Position in `fields` of every header name, if they name the same fields.
fn positions(header: &[String], fields: &[FieldDecl]) -> Option<Vec<usize>> {
    if header.len() != fields.len() {
        return None;
    }
    header
        .iter()
        .map(|name| fields.iter().position(|f| f.name == *name))
        .collect()
}

/// Does this version say how to build its state from `older`?
pub(super) fn upgrades_from(blocks: &[MigrationDecl], older: &[FieldDecl]) -> bool {
    blocks
        .iter()
        .any(|b| !b.reverse && positions(&b.header, older).is_some())
}

/// A block matched to the two versions of one upgrade.
pub(super) struct Matched<'a> {
    block: &'a Block<Handler>,
    /// Where each field being read is in the running version ...
    input: Vec<usize>,
    /// ... and where each field being built goes in the candidate.
    output: Vec<usize>,
}

/// The target's `upgrade from` block, or else the source's `downgrade to`.
pub(super) fn find<'a>(
    from: &'a ActorGenerationV1,
    to: &'a ActorGenerationV1,
) -> Option<Matched<'a>> {
    let own = |fields: &[FieldDecl]| (0..fields.len()).collect();
    to.migrations
        .iter()
        .filter(|b| !b.reverse)
        .find_map(|block| {
            Some(Matched {
                block,
                input: positions(&block.header, &from.fields)?,
                output: own(&to.fields),
            })
        })
        .or_else(|| {
            from.migrations
                .iter()
                .filter(|b| b.reverse)
                .find_map(|block| {
                    Some(Matched {
                        block,
                        input: own(&from.fields),
                        output: positions(&block.header, &to.fields)?,
                    })
                })
        })
}

impl Matched<'_> {
    /// The candidate's words, or `None` if checked arithmetic failed.
    pub fn run(&self, old: impl Fn(usize) -> Option<i64>) -> Option<[i64; MAX_FIELDS]> {
        let mut read = [0; MAX_FIELDS];
        for (word, at) in read.iter_mut().zip(&self.input) {
            *word = old(*at)?;
        }
        let read = &read[..self.input.len()];
        let mut built = [0; MAX_FIELDS];
        for (step, at) in self.block.steps.iter().zip(&self.output) {
            built[*at] = match step {
                BlockStep::Carry(from) => read[*from],
                BlockStep::Initialize(word) => *word,
                BlockStep::Compute(code) => run_handler(code, read, 0).ok()?,
            };
        }
        Some(built)
    }
}

pub(super) fn at_block(c: &Cursor) -> bool {
    let next = |at: usize| match c.toks.get(c.at + at) {
        Some(Tok::Word(w)) => w.as_str(),
        _ => "",
    };
    matches!(
        (next(0), next(1)),
        ("upgrade", "from") | ("downgrade", "to")
    )
}

/// Parse one block. `literals` holds the literal each field of this actor
/// starts from, if `on_start` does not replace it.
pub(super) fn parse(
    c: &mut Cursor,
    fields: &[FieldDecl],
    literals: &[Option<i64>],
    earlier: &[MigrationDecl],
) -> Result<MigrationDecl, String> {
    let reverse = c.word("downgrade");
    c.at += if reverse { 1 } else { 2 };
    let title = if reverse {
        "downgrade to"
    } else {
        "upgrade from"
    };
    let mut header: Vec<String> = Vec::new();
    c.expect_punct(b'(')?;
    loop {
        if !c.word("int") {
            return Err(deny(&format!(
                "{title}: native actor fields are int-only; write 'int name'"
            )));
        }
        let name = c.ident()?;
        if name == "value" || name == "main" {
            return Err(deny("field name collides with a handler parameter"));
        }
        if header.contains(&name) {
            return Err(deny(&format!("{title}: duplicate field '{name}'")));
        }
        header.push(name);
        if !c.punct(b',') {
            break;
        }
    }
    c.expect_punct(b')')?;
    if header.len() > MAX_FIELDS {
        return Err(deny("an actor needs 1..=3 int fields"));
    }
    if positions(&header, fields).is_some() {
        return Err(deny(&format!(
            "{title}: these are the actor's own fields, so there is nothing to migrate"
        )));
    }
    if earlier.iter().any(|b| {
        b.reverse == reverse
            && b.header.len() == header.len()
            && b.header.iter().all(|name| header.contains(name))
    }) {
        return Err(deny(&format!("{title}: two blocks name the same fields")));
    }
    let own: Vec<String> = fields.iter().map(|f| f.name.clone()).collect();
    let (source, target) = if reverse {
        (&own, &header)
    } else {
        (&header, &own)
    };

    c.expect_word("as")?;
    c.expect_punct(b'|')?;
    let from = c.ident()?;
    c.expect_punct(b',')?;
    let to = c.ident()?;
    c.expect_punct(b'|')?;
    if from == to
        || [&from, &to]
            .iter()
            .any(|b| source.contains(b) || target.contains(b))
    {
        return Err(deny(&format!(
            "{title}: the two binders need names of their own"
        )));
    }
    for p in *b"->{" {
        c.expect_punct(p)?;
    }
    let unknown = |name: &str| deny(&format!("unknown actor field '{name}'"));
    let mut written: Vec<Option<Vec<Tok>>> = vec![None; target.len()];
    let mut read: Vec<String> = Vec::new();
    let mut dropped: Vec<String> = Vec::new();
    while !c.punct(b'}') {
        if c.word("drop") {
            c.expect_punct(b'!')?;
            if !c.word(&from) {
                return Err(deny(&format!("{title}: drop! takes a field of '{from}'")));
            }
            c.expect_punct(b'.')?;
            let name = c.ident()?;
            if !source.contains(&name) {
                return Err(unknown(&name));
            }
            if dropped.contains(&name) {
                return Err(deny(&format!("field '{name}' is dropped twice")));
            }
            dropped.push(name);
            c.expect_punct(b';')?;
        } else if c.word(&to) {
            c.expect_punct(b'.')?;
            let name = c.ident()?;
            let at = target
                .iter()
                .position(|t| *t == name)
                .ok_or_else(|| unknown(&name))?;
            if written[at].is_some() {
                return Err(format!(
                    "E_UPGRADE_STATE_DUPLICATED: field '{name}' is assigned twice"
                ));
            }
            c.expect_punct(b'=')?;
            let raw = c.expr_until_semicolon()?;
            written[at] = Some(expression(&raw, &from, source, &dropped, &mut read)?);
        } else {
            return Err(format!(
                "E_UPGRADE_MIGRATE_IMPURE: a migration block may only assign fields of '{to}' \
                 and drop! fields of '{from}'"
            ));
        }
    }
    // Nothing disappears unless the source says so.
    for name in source {
        let carried = target
            .iter()
            .position(|t| t == name)
            .is_some_and(|at| written[at].is_none());
        if !carried && !read.contains(name) && !dropped.contains(name) {
            return Err(format!(
                "E_UPGRADE_FIELD_UNDISPOSED: {title}: field '{name}' is neither read nor \
                 carried; use it or write 'drop! {from}.{name};'"
            ));
        }
    }
    let steps = written
        .into_iter()
        .enumerate()
        .map(|(at, expr)| {
            let name = &target[at];
            let carried = source.iter().position(|s| s == name && !dropped.contains(s));
            let literal = if reverse { None } else { literals[at] };
            match (expr, carried, literal) {
                (Some(expr), ..) => Ok(BlockStep::Compute(expr)),
                (None, Some(from), _) => Ok(BlockStep::Carry(from)),
                (None, None, Some(word)) => Ok(BlockStep::Initialize(word)),
                (None, None, None) => Err(format!(
                    "E_UPGRADE_FIELD_UNSOURCED: {title}: field '{name}' is neither assigned nor carried"
                )),
            }
        })
        .collect::<Result<_, _>>()?;
    Ok(Block {
        reverse,
        header,
        steps,
    })
}

/// Resolve `old.field` and refuse everything that is not plain arithmetic. No
/// call can be checked for effects here, so none is allowed.
fn expression(
    raw: &[Tok],
    from: &str,
    source: &[String],
    dropped: &[String],
    read: &mut Vec<String>,
) -> Result<Vec<Tok>, String> {
    let mut out = Vec::with_capacity(raw.len());
    let mut at = 0;
    while at < raw.len() {
        let member = match (raw.get(at + 1), raw.get(at + 2)) {
            (Some(Tok::Punct(b'.')), Some(Tok::Word(name))) => Some(name),
            _ => None,
        };
        match (&raw[at], member) {
            (Tok::Word(w), Some(name)) if w == from => {
                if !source.contains(name) {
                    return Err(deny(&format!("unknown actor field '{name}'")));
                }
                if dropped.contains(name) {
                    return Err(format!(
                        "E_UPGRADE_STATE_DUPLICATED: field '{name}' is read after drop!"
                    ));
                }
                read.push(name.clone());
                out.push(Tok::Field(name.clone()));
                at += 3;
                continue;
            }
            // The scalar frontend knows only pure operations under `Integer`.
            (Tok::Word(w), Some(_)) if w == "Integer" => {
                out.extend_from_slice(&raw[at..at + 3]);
                at += 3;
                continue;
            }
            (Tok::Word(w), None)
                if matches!(
                    w.as_str(),
                    "if" | "unless"
                        | "then"
                        | "elif"
                        | "else"
                        | "fi"
                        | "eq"
                        | "neq"
                        | "true"
                        | "false"
                ) => {}
            (Tok::Number(_) | Tok::Punct(_), _) => {}
            (Tok::Field(_), _) => return Err(deny("actor state guard may not use self")),
            _ => return Err(IMPURE.to_owned()),
        }
        out.push(raw[at].clone());
        at += 1;
    }
    Ok(out)
}
