//! Restricted executable scalar actor profile v1, with in-place hot upgrade.
//!
//! The stage-0 scalar frontend still refuses `define actor` everywhere else.
//! This module admits exactly one closed actor shape, the same Counter shape
//! the Java and .NET hot-upgrade tests use:
//!
//! ```text
//! define actor T as
//!   [init { int seed; ... }]          // required, named i64 inputs
//!   let int f [= <int literal>];          // 1..=3 int fields (let = mut, val = let)
//!   [on_start(): void { [const data = self.take_init();] self.f = <expr>; ... return; }]
//!   receive(ActorMail<int> mail): void {
//!     self.f = <expr>; ...                // applied in order
//!     [self.send(<expr>);]
//!     return;
//!   }
//! end
//! [pub routine main(): void { return; }]
//! ```
//!
//! Each right-hand side is rewritten (`self.f` -> parameter `f`,
//! `mail.value` -> parameter `value`) into an ordinary scalar function
//! `fnc main(<fields>, value:int):int { return <expr>; }` and compiled by the
//! existing frontend and Cranelift JIT, so the scalar profile alone decides
//! which expressions are legal. No new code generation.
//!
//! Hot upgrade replaces the generation between two dispatches; identities and
//! the derived migration rule are those of LLVM AttoActorCodeImageV1.hpp and
//! #2145 (carry same name and type, initialize new fields from constant
//! initializers, refuse removal, rename and retype). Status codes are the
//! shared AttoActorHeapUpgradeStatus 0..6.

use std::collections::VecDeque;
use std::rc::Rc;

use crate::backend::{self, Compiled};
use crate::frontend;

/// Shared cross-backend upgrade status codes; do not renumber.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum UpgradeStatus {
    Ok = 0,
    Busy = 1,
    Retired = 2,
    Identity = 3,
    Shape = 4,
    Declined = 5,
    NoMemory = 6,
}

const MAX_FIELDS: usize = 3;
const MAX_SOURCE: usize = 16384;

#[derive(Clone, Debug, PartialEq, Eq)]
struct FieldDecl {
    name: String,
    mutable: bool,
    constant_init: Option<i64>,
}

struct Assignment {
    field: usize,
    handler: Compiled,
    projections: Vec<usize>,
}

/// One compiled generation of a scalar actor type.
pub struct ActorGenerationV1 {
    actor_type: String,
    inputs: Vec<String>,
    fields: Vec<FieldDecl>,
    start: Vec<Assignment>,
    receive: Vec<Assignment>,
    send: Option<Compiled>,
    image_id: String,
}

impl ActorGenerationV1 {
    /// Parse and compile one actor source in the restricted profile.
    pub fn compile(source: &str) -> Result<Rc<Self>, String> {
        let decl = parse_actor(source)?;
        let params: Vec<String> = decl.fields.iter().map(|f| f.name.clone()).collect();
        let compile_all = |list: Vec<(usize, Vec<Tok>)>| -> Result<Vec<Assignment>, String> {
            list.into_iter()
                .map(|(field, expr)| {
                    let mut projections = Vec::new();
                    for token in &expr {
                        if let Tok::Input(k) = token {
                            if !projections.contains(k) {
                                projections.push(*k);
                            }
                        }
                    }
                    // Keep the existing four-register scalar ABI. Startup
                    // projections are never present in receive handlers.
                    let handler = if projections.is_empty() {
                        compile_handler(&params, &expr)?
                    } else {
                        if projections.len() > 4 {
                            return Err(deny(
                                "at most four distinct startup operands per expression",
                            ));
                        }
                        let names: Vec<_> = projections.iter().map(|i| format!("arg{i}")).collect();
                        compile_scalar(&names, &expr)?
                    };
                    Ok(Assignment {
                        field,
                        handler,
                        projections,
                    })
                })
                .collect()
        };
        Ok(Rc::new(ActorGenerationV1 {
            image_id: crate::sha256::hex_digest(source.as_bytes()),
            start: compile_all(decl.start)?,
            receive: compile_all(decl.receive)?,
            send: decl
                .send
                .map(|e| compile_handler(&params, &e))
                .transpose()?,
            actor_type: decl.actor_type,
            inputs: decl.inputs,
            fields: decl.fields,
        }))
    }

    pub fn actor_type(&self) -> &str {
        &self.actor_type
    }

    pub fn image_id(&self) -> &str {
        &self.image_id
    }

    /// LLVM-identical `state_schema_canonical`.
    pub fn state_canonical(&self) -> String {
        let mut s = format!("atto.actor.state.v1|{}|", self.actor_type);
        for (i, f) in self.fields.iter().enumerate() {
            s.push_str(&format!(
                "{i}:{}:int:{}|",
                f.name,
                if f.mutable { "mut" } else { "let" }
            ));
        }
        s
    }

    /// LLVM-identical `protocol_canonical` for receive(ActorMail<int>) -> void.
    pub fn protocol_canonical(&self) -> String {
        format!(
            "atto.actor.protocol.v1|{}|on_message(int)->void",
            self.actor_type
        )
    }

    /// LLVM-identical `supervisor_protocol_canonical`.
    pub fn control_canonical(&self) -> String {
        format!(
            "atto.actor.control.v1|parent=runtime-root|child={}|emits=ready,stopped,panic|accepts=init,stop|restart=new-incarnation",
            self.actor_type
        )
    }

    pub fn state_schema_id(&self) -> u64 {
        fnv1a64(&self.state_canonical())
    }
    pub fn protocol_id(&self) -> u64 {
        fnv1a64(&self.protocol_canonical())
    }
    pub fn control_id(&self) -> u64 {
        fnv1a64(&self.control_canonical())
    }

    fn apply(&self, list: &[Assignment], state: &mut [i64], value: i64) -> Result<(), String> {
        for a in list {
            let next = run_handler(&a.handler, state, value)?;
            state[a.field] = next;
        }
        Ok(())
    }
}

/// FNV-1a-64 (offset 0xcbf29ce484222325, prime 0x100000001b3) over UTF-8.
pub fn fnv1a64(canonical: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in canonical.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Result of a committed upgrade.
#[derive(Debug, PartialEq, Eq)]
pub struct UpgradeReceipt {
    pub migrated: bool,
    pub retired_image_id: String,
}

/// One live actor incarnation: identity is this value; state, mailbox and
/// outputs survive an upgrade, only the generation changes.
pub struct ScalarActorV1 {
    generation: Rc<ActorGenerationV1>,
    state: Vec<i64>,
    mailbox: VecDeque<i64>,
    outputs: VecDeque<i64>,
    retired: bool,
}

impl ScalarActorV1 {
    /// Spawn and run construction: constant initializers, then on_start.
    pub fn spawn(generation: Rc<ActorGenerationV1>) -> Result<Self, String> {
        Self::spawn_with_init(generation, &[])
    }

    /// Validate and copy named values before any handler runs. Nothing in
    /// the live actor retains this input or borrows the caller's storage.
    pub fn spawn_with_init(
        generation: Rc<ActorGenerationV1>,
        args: &[(&str, i64)],
    ) -> Result<Self, String> {
        let values = Self::capture(&generation, args)?;
        Self::initialize(generation, &values)
    }

    fn capture(generation: &ActorGenerationV1, args: &[(&str, i64)]) -> Result<Vec<i64>, String> {
        let mut values = vec![None; generation.inputs.len()];
        for &(name, value) in args {
            let slot = generation
                .inputs
                .iter()
                .position(|n| n == name)
                .ok_or_else(|| deny("E_INIT_UNKNOWN"))?;
            if values[slot].replace(value).is_some() {
                return Err(deny("E_SPAWN_OPTION_DUPLICATE"));
            }
        }
        let values = values
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| deny("E_INIT_MISSING"))?;
        Ok(values)
    }

    fn initialize(generation: Rc<ActorGenerationV1>, values: &[i64]) -> Result<Self, String> {
        // A fresh incarnation must initialize every field; an upgrade-only
        // candidate may leave carried fields to its predecessor.
        for (i, f) in generation.fields.iter().enumerate() {
            if f.constant_init.is_none() && !generation.start.iter().any(|a| a.field == i) {
                return Err(deny(&format!("field {} is never initialized", f.name)));
            }
        }
        let mut state: Vec<i64> = generation
            .fields
            .iter()
            .map(|f| f.constant_init.unwrap_or(0))
            .collect();
        for assignment in &generation.start {
            let result = if assignment.projections.is_empty() {
                run_handler(&assignment.handler, &state, 0)?
            } else {
                let args: Vec<_> = assignment.projections.iter().map(|&k| values[k]).collect();
                assignment.handler.run(&args)?
            };
            state[assignment.field] = result;
        }
        Ok(ScalarActorV1 {
            generation,
            state,
            mailbox: VecDeque::new(),
            outputs: VecDeque::new(),
            retired: false,
        })
    }

    pub fn generation(&self) -> &Rc<ActorGenerationV1> {
        &self.generation
    }

    pub fn send(&mut self, value: i64) -> Result<(), String> {
        if self.retired {
            return Err("actor retired".into());
        }
        self.mailbox.push_back(value);
        Ok(())
    }

    pub fn pending(&self) -> usize {
        self.mailbox.len()
    }

    /// Run one queued message to completion on the current generation.
    pub fn dispatch_next(&mut self) -> Result<bool, String> {
        let Some(value) = self.mailbox.pop_front() else {
            return Ok(false);
        };
        let generation = Rc::clone(&self.generation);
        let mut next = self.state.clone();
        generation.apply(&generation.receive, &mut next, value)?;
        if let Some(send) = &generation.send {
            self.outputs.push_back(run_handler(send, &next, value)?);
        }
        self.state = next;
        Ok(true)
    }

    pub fn take_output(&mut self) -> Option<i64> {
        self.outputs.pop_front()
    }

    pub fn retire(&mut self) {
        self.retired = true;
    }

    /// In-place upgrade between two dispatches (the only time `&mut self` is
    /// available, so no turn can be in flight). Nothing changes unless Ok.
    pub fn upgrade(
        &mut self,
        candidate: Rc<ActorGenerationV1>,
    ) -> Result<UpgradeReceipt, (UpgradeStatus, String)> {
        let refuse = |s: UpgradeStatus, why: &str| Err((s, why.to_owned()));
        if self.retired {
            return refuse(UpgradeStatus::Retired, "actor retired");
        }
        let current = Rc::clone(&self.generation);
        if candidate.inputs != current.inputs {
            return refuse(UpgradeStatus::Identity, "startup schema changed");
        }
        if candidate.actor_type != current.actor_type {
            return refuse(UpgradeStatus::Identity, "actor type changed");
        }
        if candidate.image_id == current.image_id {
            return refuse(UpgradeStatus::Identity, "candidate is the installed image");
        }
        if candidate.protocol_canonical() != current.protocol_canonical() {
            return refuse(UpgradeStatus::Identity, "DATA protocol changed");
        }
        if candidate.control_canonical() != current.control_canonical() {
            return refuse(UpgradeStatus::Identity, "CONTROL contract changed");
        }
        let migrated = candidate.state_canonical() != current.state_canonical();
        let next_state = if migrated {
            migrate(&current.fields, &self.state, &candidate.fields)?
        } else {
            self.state.clone()
        };
        self.state = next_state;
        self.generation = candidate;
        Ok(UpgradeReceipt {
            migrated,
            retired_image_id: current.image_id.clone(),
        })
    }
}

/// Host-owned, serial supervision. A failed turn returns its original error.
/// On replacement, restore committed scalar values into freshly initialized
/// storage. Mailboxes, output queues and staged writes belong to the old turn.
pub struct SupervisedScalarV1 {
    child: Option<ScalarActorV1>,
    snapshot: Box<[i64]>,
    remaining: u8,
}

impl SupervisedScalarV1 {
    pub fn start(code: Rc<ActorGenerationV1>, args: &[(&str, i64)], limit: u8) -> Result<Self, String> {
        if !(1..=128).contains(&limit) || code.inputs.is_empty() {
            return Err(deny("E_INIT_SUPERVISOR"));
        }
        let snapshot = ScalarActorV1::capture(&code, args)?.into_boxed_slice();
        let child = ScalarActorV1::initialize(code, &snapshot)?;
        Ok(Self { child: Some(child), snapshot, remaining: limit })
    }

    pub fn retained_bytes(&self) -> usize {
        std::mem::size_of_val(&*self.snapshot)
    }

    pub fn deliver(&mut self, value: i64) -> Result<Option<i64>, String> {
        let mut child = self.child.take().ok_or("actor retired")?;
        child.send(value)?;
        match child.dispatch_next() {
            Ok(_) => {
                let result = child.take_output();
                self.child = Some(child);
                Ok(result)
            }
            Err(error) => {
                child.retire();
                if self.remaining > 0 && error == "i64 arithmetic overflow" {
                    self.remaining -= 1;
                    let next = ScalarActorV1::initialize(child.generation.clone(), &self.snapshot);
                    if self.remaining == 0 || next.is_err() {
                        self.snapshot = Box::default();
                    }
                    // dispatch_next publishes its staged fields only after
                    // the handler and output both succeed. The retired worker
                    // therefore still holds exactly its last committed state.
                    let mut next = next?;
                    next.state.copy_from_slice(&child.state);
                    self.child = Some(next);
                } else {
                    self.snapshot = Box::default();
                }
                Err(error)
            }
        }
    }
}

/// Derived migration: carry same name (all fields are int), initialize a new
/// field from its constant initializer, refuse an implicit removal. Removal is
/// reported before a missing initializer, so a rename names its removed field.
fn migrate(
    old: &[FieldDecl],
    values: &[i64],
    new: &[FieldDecl],
) -> Result<Vec<i64>, (UpgradeStatus, String)> {
    for o in old {
        if !new.iter().any(|n| n.name == o.name) {
            return Err((
                UpgradeStatus::Shape,
                format!("removed field {} needs an explicit drop", o.name),
            ));
        }
    }
    new.iter()
        .map(|n| match old.iter().position(|o| o.name == n.name) {
            Some(i) => Ok(values[i]),
            None => n.constant_init.ok_or_else(|| {
                (
                    UpgradeStatus::Shape,
                    format!(
                        "new field {} has no compile-time constant initializer",
                        n.name
                    ),
                )
            }),
        })
        .collect()
}

fn run_handler(handler: &Compiled, state: &[i64], value: i64) -> Result<i64, String> {
    let mut args = state.to_vec();
    args.push(value);
    handler.run(&args)
}

fn compile_handler(params: &[String], expr: &[Tok]) -> Result<Compiled, String> {
    let mut names = params.to_vec();
    names.push("value".into());
    compile_scalar(&names, expr)
}

fn compile_scalar(params: &[String], expr: &[Tok]) -> Result<Compiled, String> {
    let signature = params
        .iter()
        .map(|name| format!("{name}:int"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut text = format!("fnc main({signature}):int{{return ");
    for t in expr {
        match t {
            Tok::Input(i) => text.push_str(&format!("arg{i}")),
            Tok::Field(f) => text.push_str(f),
            Tok::MailValue => text.push_str("value"),
            Tok::Word(w) | Tok::Number(w) => text.push_str(w),
            Tok::Punct(c) => text.push(*c as char),
        }
        text.push(' ');
    }
    text.push_str(";}");
    backend::compile(&frontend::parse(&text)?)
}

// ---- restricted lexer and parser ----

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Input(usize),
    Word(String),
    Number(String),
    Punct(u8),
    /// `self.<field>`, resolved later against the declared fields.
    Field(String),
    /// `mail.value`
    MailValue,
}

fn deny(why: &str) -> String {
    format!("E_CRANELIFT_ACTOR_PROFILE_V1: {why}")
}

fn lex(source: &str) -> Result<Vec<Tok>, String> {
    if source.len() > MAX_SOURCE
        || source
            .bytes()
            .any(|b| b >= 127 || (b < 32 && !b"\t\r\n".contains(&b)))
    {
        return Err(deny("source must be bounded printable ASCII"));
    }
    if source.contains("//") || source.contains("/*") || source.contains('"') {
        return Err(deny("comments and strings are outside the profile"));
    }
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
        } else if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push(Tok::Word(source[start..i].to_owned()));
        } else if b.is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            out.push(Tok::Number(source[start..i].to_owned()));
        } else {
            out.push(Tok::Punct(b));
            i += 1;
        }
    }
    // Fold `self . f` and `mail . value` into single tokens.
    let mut folded = Vec::with_capacity(out.len());
    let mut k = 0;
    while k < out.len() {
        if let (Some(Tok::Word(a)), Some(Tok::Punct(b'.')), Some(Tok::Word(c))) =
            (out.get(k), out.get(k + 1), out.get(k + 2))
        {
            if a == "self" {
                folded.push(Tok::Field(c.clone()));
                k += 3;
                continue;
            }
            if a == "mail" && c == "value" {
                folded.push(Tok::MailValue);
                k += 3;
                continue;
            }
        }
        folded.push(out[k].clone());
        k += 1;
    }
    Ok(folded)
}

struct ActorDecl {
    actor_type: String,
    inputs: Vec<String>,
    fields: Vec<FieldDecl>,
    start: Vec<(usize, Vec<Tok>)>,
    receive: Vec<(usize, Vec<Tok>)>,
    send: Option<Vec<Tok>>,
}

struct Cursor {
    toks: Vec<Tok>,
    at: usize,
}

impl Cursor {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at)
    }
    fn word(&mut self, w: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Word(x)) if x == w) {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn punct(&mut self, c: u8) -> bool {
        if self.peek() == Some(&Tok::Punct(c)) {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn expect_word(&mut self, w: &str) -> Result<(), String> {
        if self.word(w) {
            Ok(())
        } else {
            Err(deny(&format!("expected `{w}`")))
        }
    }
    fn expect_punct(&mut self, c: u8) -> Result<(), String> {
        if self.punct(c) {
            Ok(())
        } else {
            Err(deny(&format!("expected `{}`", c as char)))
        }
    }
    fn ident(&mut self) -> Result<String, String> {
        match self.peek() {
            Some(Tok::Word(w)) if !is_keyword(w) => {
                let w = w.clone();
                self.at += 1;
                Ok(w)
            }
            _ => Err(deny("expected an identifier")),
        }
    }
    /// Tokens up to (not including) the next top-level `;`.
    fn expr_until_semicolon(&mut self) -> Result<Vec<Tok>, String> {
        let start = self.at;
        let mut depth = 0i32;
        while let Some(t) = self.peek() {
            match t {
                Tok::Punct(b'(') => depth += 1,
                Tok::Punct(b')') => depth -= 1,
                Tok::Punct(b';') if depth == 0 => break,
                Tok::Punct(b'{' | b'}') => {
                    return Err(deny("blocks are outside the expression profile"));
                }
                _ => {}
            }
            self.at += 1;
        }
        if depth != 0 || self.at == start || self.peek().is_none() {
            return Err(deny("malformed expression"));
        }
        let expr = self.toks[start..self.at].to_vec();
        self.at += 1; // `;`
        Ok(expr)
    }
}

fn is_keyword(w: &str) -> bool {
    matches!(
        w,
        "define"
            | "actor"
            | "as"
            | "end"
            | "let"
            | "val"
            | "int"
            | "receive"
            | "on_start"
            | "return"
            | "self"
            | "mail"
            | "void"
    )
}

fn parse_actor(source: &str) -> Result<ActorDecl, String> {
    let mut c = Cursor {
        toks: lex(source)?,
        at: 0,
    };
    c.expect_word("define")?;
    c.expect_word("actor")?;
    let actor_type = c.ident()?;
    c.expect_word("as")?;
    let mut inputs = Vec::new();
    if c.word("init") {
        c.expect_punct(b'{')?;
        while !c.punct(b'}') {
            if !c.word("int") {
                return Err(deny("E_INIT_TYPE"));
            }
            let key = c.ident()?;
            if inputs.contains(&key) {
                return Err(deny("E_INIT_DUPLICATE"));
            }
            if inputs.len() == 256 {
                return Err(deny("E_INIT_SCHEMA"));
            }
            inputs.push(key);
            c.expect_punct(b';')?;
        }
        if inputs.is_empty() {
            return Err(deny("E_INIT_SCHEMA"));
        }
    }
    let mut fields: Vec<FieldDecl> = Vec::new();
    loop {
        let mutable = if c.word("let") {
            true
        } else if c.word("val") {
            false
        } else {
            break;
        };
        c.expect_word("int")?;
        let name = c.ident()?;
        if name == "value" || name == "main" {
            return Err(deny("field name collides with a handler parameter"));
        }
        if fields.iter().any(|f| f.name == name) {
            return Err(deny("duplicate field"));
        }
        let constant_init = if c.punct(b'=') {
            Some(int_literal(&mut c)?)
        } else {
            None
        };
        c.expect_punct(b';')?;
        fields.push(FieldDecl {
            name,
            mutable,
            constant_init,
        });
    }
    if fields.is_empty() || fields.len() > MAX_FIELDS {
        return Err(deny("an actor needs 1..=3 int fields"));
    }
    let resolve = |name: &str| fields.iter().position(|f| f.name == name);
    let mut start = Vec::new();
    if !inputs.is_empty() && !matches!(c.peek(),Some(Tok::Word(w)) if w=="on_start") {
        return Err(deny("E_INIT_TAKE"));
    }
    if c.word("on_start") {
        for p in *b"():" {
            c.expect_punct(p)?;
        }
        c.expect_word("void")?;
        c.expect_punct(b'{')?;
        if !inputs.is_empty() {
            if !(c.word("const") || c.word("val")) {
                return Err(deny("E_INIT_TAKE"));
            }
            let binding = c.ident()?;
            c.expect_punct(b'=')?;
            if !matches!(c.peek(),Some(Tok::Field(name)) if name=="take_init") {
                return Err(deny("E_INIT_TAKE"));
            }
            c.at += 1;
            for ch in *b"();" {
                if !c.punct(ch) {
                    return Err(deny("E_INIT_TAKE"));
                }
            }
            // Resolve projections only within this startup block. A bare
            // identifier cannot name a generated scalar parameter.
            let mut i = c.at;
            while let Some(t) = c.toks.get(i) {
                if t == &Tok::Punct(b'}') {
                    break;
                }
                if let Tok::Word(w) = t {
                    if w == &binding {
                        let Some([Tok::Punct(b'.'), Tok::Word(k)]) = c.toks.get(i + 1..i + 3)
                        else {
                            return Err(deny("E_INIT_TAKE"));
                        };
                        let slot = inputs
                            .iter()
                            .position(|n| n == k)
                            .ok_or_else(|| deny("E_INIT_UNKNOWN"))?;
                        c.toks.splice(i..i + 3, [Tok::Input(slot)]);
                    } else if w != "return" {
                        return Err(deny("E_INIT_TAKE"));
                    }
                }
                i += 1;
            }
        }
        while let Some(Tok::Field(_)) = c.peek() {
            start.push(assignment(&mut c, &fields, &resolve, false)?);
        }
        c.expect_word("return")?;
        c.expect_punct(b';')?;
        c.expect_punct(b'}')?;
    }
    c.expect_word("receive")?;
    c.expect_punct(b'(')?;
    c.expect_word("ActorMail")?;
    c.expect_punct(b'<')?;
    c.expect_word("int")?;
    c.expect_punct(b'>')?;
    c.expect_word("mail")?;
    for p in *b"):" {
        c.expect_punct(p)?;
    }
    c.expect_word("void")?;
    c.expect_punct(b'{')?;
    let mut receive = Vec::new();
    let mut send = None;
    loop {
        match c.peek() {
            Some(Tok::Field(f))
                if f == "send" && c.toks.get(c.at + 1) == Some(&Tok::Punct(b'(')) =>
            {
                c.at += 1;
                let expr = c.expr_until_semicolon()?;
                check_expr(&expr, &fields, true)?;
                send = Some(expr);
                break;
            }
            Some(Tok::Field(_)) => receive.push(assignment(&mut c, &fields, &resolve, true)?),
            _ => break,
        }
    }
    c.expect_word("return")?;
    c.expect_punct(b';')?;
    c.expect_punct(b'}')?;
    c.expect_word("end")?;
    if c.word("pub") {
        c.expect_word("routine")?;
        c.expect_word("main")?;
        for p in *b"():" {
            c.expect_punct(p)?;
        }
        c.expect_word("void")?;
        for p in *b"{" {
            c.expect_punct(p)?;
        }
        c.expect_word("return")?;
        c.expect_punct(b';')?;
        c.expect_punct(b'}')?;
    }
    if c.peek().is_some() {
        return Err(deny("trailing source after the actor declaration"));
    }
    for (i, f) in fields.iter().enumerate() {
        if !f.mutable && receive.iter().any(|(k, _)| *k == i) {
            return Err(deny(&format!(
                "val field {} cannot be reassigned in receive",
                f.name
            )));
        }
    }
    Ok(ActorDecl {
        inputs,
        actor_type,
        fields,
        start,
        receive,
        send,
    })
}

fn assignment(
    c: &mut Cursor,
    fields: &[FieldDecl],
    resolve: &dyn Fn(&str) -> Option<usize>,
    allow_mail: bool,
) -> Result<(usize, Vec<Tok>), String> {
    let Some(Tok::Field(name)) = c.peek().cloned() else {
        return Err(deny("expected self.<field>"));
    };
    c.at += 1;
    let field = resolve(&name).ok_or_else(|| deny(&format!("unknown field {name}")))?;
    c.expect_punct(b'=')?;
    let expr = c.expr_until_semicolon()?;
    if expr.iter().any(|t| matches!(t, Tok::Input(_)))
        && expr
            .iter()
            .any(|t| matches!(t, Tok::Word(_) | Tok::Field(_) | Tok::MailValue))
    {
        return Err(deny(
            "startup inputs cannot be mixed with actor state in this ABI",
        ));
    }
    check_expr(&expr, fields, allow_mail)?;
    Ok((field, expr))
}

fn check_expr(expr: &[Tok], fields: &[FieldDecl], allow_mail: bool) -> Result<(), String> {
    for t in expr {
        match t {
            Tok::Field(f) if !fields.iter().any(|d| &d.name == f) => {
                return Err(deny(&format!("unknown field {f}")));
            }
            Tok::MailValue if !allow_mail => return Err(deny("mail.value outside receive")),
            Tok::Word(w) if w == "self" || w == "mail" || w == "value" => {
                return Err(deny("bare self/mail/value is outside the profile"));
            }
            _ => {}
        }
    }
    Ok(())
}

fn int_literal(c: &mut Cursor) -> Result<i64, String> {
    let negative = c.punct(b'-');
    match c.peek().cloned() {
        Some(Tok::Number(n)) => {
            c.at += 1;
            let v: i64 = n
                .parse()
                .map_err(|_| deny("integer literal out of range"))?;
            Ok(if negative { -v } else { v })
        }
        _ => Err(deny(
            "field initializer must be a compile-time integer literal",
        )),
    }
}
