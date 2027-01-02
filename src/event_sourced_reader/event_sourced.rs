//! Event-sourced durable actors: reading, checking and the stored type text.
//!
//! One file holds a namespace, records, enums and one
//! `define durable actor Name implements EventSourced<State, Command, Event>`. The
//! actor can also implement `Publishes<State, Event, Effect>` to send messages after
//! an event is stored. The language is the one that atto-source.java accepts for this form: `const`,
//! `if`, `match`, `return`, record and enum values, field reads, checked `int`
//! arithmetic, comparisons and boolean operators. It has no calls, so none of
//! the methods can do anything besides returning a value. Everything else is refused.
//!
//! The type text is stored with the data. See "Event-sourced actor storage v2" in
//! atto-spec before changing anything that [`Type::text`] returns.

use super::diag::Pos;
use super::lexer::{self, Tok, Token};
use std::collections::HashMap;

const MAX_SOURCE: usize = 65_536;
const MAX_NAME: usize = 48;
const MAX_NAMESPACE: usize = 128;
const MAX_FIELDS: usize = 64;
const MAX_CASES: usize = 256;
/// Events or effects in one list.
pub const MAX_ITEMS: usize = 256;
const MAX_NESTING: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scalar {
    Int,
    Bool,
    Text,
}

impl Scalar {
    fn named(word: &str) -> Option<Self> {
        Some(match word {
            "int" => Self::Int,
            "bool" => Self::Bool,
            "string" => Self::Text,
            _ => return None,
        })
    }
    fn text(self) -> &'static str {
        match self {
            Self::Int => "int",
            Self::Bool => "bool",
            Self::Text => "string",
        }
    }
}

/// An enum case, or the only "case" of a record. Fields are in stored order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Case {
    pub name: String,
    pub fields: Vec<(String, Scalar)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shape {
    Scalar(Scalar),
    Record(Case),
    Enum(Vec<Case>),
}

#[derive(Clone, Debug)]
pub struct Type {
    pub name: String,
    pub shape: Shape,
}

impl Type {
    fn scalar(kind: Scalar) -> Self {
        Self { name: kind.text().into(), shape: Shape::Scalar(kind) }
    }
    pub fn cases(&self) -> &[Case] {
        match &self.shape {
            Shape::Scalar(_) => &[],
            Shape::Record(one) => std::slice::from_ref(one),
            Shape::Enum(cases) => cases,
        }
    }
    /// The stored form of the type. It must never change.
    pub fn text(&self) -> String {
        let fields = |one: &Case| {
            one.fields.iter().map(|(name, kind)| format!("{name}:{}", kind.text())).collect::<Vec<_>>().join(",")
        };
        match &self.shape {
            Shape::Scalar(kind) => kind.text().into(),
            Shape::Record(one) => format!("record\n{}\n", fields(one)),
            Shape::Enum(cases) => cases.iter().fold("enum\n".to_owned(), |text, one| {
                text + &format!("{}{{{}}}\n", one.name, fields(one))
            }),
        }
    }
}

/// Index into [`Actor::types`]. The first three are `int`, `bool` and `string`.
pub type TypeId = usize;
const INT: TypeId = 0;
const BOOL: TypeId = 1;
const TEXT: TypeId = 2;
fn scalar_id(kind: Scalar) -> TypeId {
    kind as usize
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Clone, Debug)]
pub enum Expr {
    Int(i64),
    Bool(bool),
    Text(String),
    Local(usize),
    /// Field number in the record's sorted fields.
    Field(Box<Expr>, usize),
    /// Case number and its values in sorted field order.
    Make(TypeId, usize, Vec<Expr>),
    Negate(Box<Expr>),
    Not(Box<Expr>),
    /// The type is that of the operands.
    Binary(Op, TypeId, Box<Expr>, Box<Expr>),
}

#[derive(Clone, Debug)]
pub struct Arm {
    /// None is the default arm.
    pub case: Option<usize>,
    /// Field number and the local that it is bound to.
    pub binds: Vec<(usize, usize)>,
    pub body: Vec<Stmt>,
}

#[derive(Clone, Debug)]
pub enum Stmt {
    Const(usize, Expr),
    If(Vec<(Expr, Vec<Stmt>)>, Vec<Stmt>),
    /// Covers every case, and each case once.
    Match(Expr, TypeId, Vec<Arm>),
    Return(Expr),
    /// The events of `decide`, or the effects of `effects`.
    List(Vec<Expr>),
    Refuse(Expr),
}

#[derive(Debug)]
pub struct Actor {
    pub namespace: String,
    pub name: String,
    pub field: String,
    pub types: Vec<Type>,
    pub state: TypeId,
    pub command: TypeId,
    pub event: TypeId,
    pub initial: Expr,
    /// Locals 0 and 1 are the state and the command. Every path returns.
    pub decide: Vec<Stmt>,
    /// Locals 0 and 1 are the state and the event. Every path returns.
    pub apply_event: Vec<Stmt>,
    /// The effect type and the body of `effects`. Locals 0 and 1 are the state after
    /// the event, and the event.
    pub effects: Option<(TypeId, Vec<Stmt>)>,
}

impl Actor {
    /// Names the actor and its state field, so another actor cannot read the stream.
    pub fn stored_type(&self) -> String {
        format!("{}.{}", self.name, self.field)
    }

    /// Everything that replay depends on: the state and event types, the initial state
    /// and `apply_event`. Names of locals and source layout are left out.
    pub fn replay_text(&self) -> String {
        let mut out = format!("{}\n{}\n", self.types[self.state].text(), self.types[self.event].text());
        self.write(&mut out, &self.initial);
        out.push('\n');
        self.write_all(&mut out, &self.apply_event);
        out
    }

    fn write_all(&self, out: &mut String, body: &[Stmt]) {
        for stmt in body {
            match stmt {
                Stmt::Const(local, value) => {
                    out.push_str(&format!("(const {local} "));
                    self.write(out, value);
                }
                Stmt::If(branches, otherwise) => {
                    out.push_str("(if");
                    for (condition, body) in branches {
                        out.push_str(" (");
                        self.write(out, condition);
                        out.push(' ');
                        self.write_all(out, body);
                        out.push(')');
                    }
                    out.push_str(" else ");
                    self.write_all(out, otherwise);
                }
                Stmt::Match(subject, ty, arms) => {
                    out.push_str("(match ");
                    self.write(out, subject);
                    for arm in arms {
                        let case = arm.case.map(|case| &self.types[*ty].cases()[case]);
                        out.push_str(&format!(" ({}", case.map_or("_", |case| case.name.as_str())));
                        for (field, local) in &arm.binds {
                            out.push_str(&format!(" {}={local}", case.unwrap().fields[*field].0));
                        }
                        out.push(' ');
                        self.write_all(out, &arm.body);
                        out.push(')');
                    }
                }
                Stmt::Return(value) | Stmt::Refuse(value) => {
                    out.push_str("(return ");
                    self.write(out, value);
                }
                Stmt::List(values) => {
                    out.push_str("(list");
                    for value in values {
                        out.push(' ');
                        self.write(out, value);
                    }
                }
            }
            out.push(')');
        }
    }

    fn write(&self, out: &mut String, value: &Expr) {
        match value {
            Expr::Int(number) => out.push_str(&number.to_string()),
            Expr::Bool(flag) => out.push_str(&flag.to_string()),
            Expr::Text(text) => {
                out.push('"');
                for byte in text.bytes() {
                    out.push_str(&format!("{byte:02x}"));
                }
                out.push('"');
            }
            Expr::Local(local) => out.push_str(&format!("v{local}")),
            Expr::Field(of, field) => {
                out.push_str(&format!("(field {field} "));
                self.write(out, of);
                out.push(')');
            }
            Expr::Make(ty, case, values) => {
                out.push_str(&format!("(new {}", self.types[*ty].cases()[*case].name));
                for value in values {
                    out.push(' ');
                    self.write(out, value);
                }
                out.push(')');
            }
            Expr::Negate(of) | Expr::Not(of) => {
                out.push_str(if matches!(value, Expr::Not(_)) { "(not " } else { "(negate " });
                self.write(out, of);
                out.push(')');
            }
            Expr::Binary(op, _, left, right) => {
                out.push_str(&format!("({op:?} "));
                self.write(out, left);
                out.push(' ');
                self.write(out, right);
                out.push(')');
            }
        }
    }
}

/// Reads and checks one file. Errors start with `E_EVENT_SOURCED_ACTOR`,
/// `E_CONST_OVERFLOW` or the lexer's own code.
pub fn compile(source: &str) -> Result<Actor, String> {
    if source.len() > MAX_SOURCE {
        return Err("E_EVENT_SOURCED_ACTOR: the file is larger than 64 KiB".into());
    }
    let mut tokens = lexer::lex(source).map_err(|error| error.to_string())?;
    unicode_escapes(source, &mut tokens)?;
    if tokens.last().is_none_or(|token| token.tok != Tok::Eof) {
        let pos = tokens.last().map_or(Pos { line: 1, col: 1 }, |token| token.pos);
        tokens.push(Token { tok: Tok::Eof, pos });
    }
    let mut reader = Reader {
        tokens,
        at: 0,
        types: [Scalar::Int, Scalar::Bool, Scalar::Text].map(Type::scalar).into(),
        locals: Vec::new(),
        scope: HashMap::new(),
        nesting: 0,
    };
    reader.file()
}

/// Stored order: by the text `name:type`, so `line1` comes before `line`.
fn sort_fields(fields: &mut [(String, Scalar)]) {
    fields.sort_by_key(|(name, kind)| format!("{name}:{}", kind.text()));
}

fn refuse(pos: Pos, why: impl std::fmt::Display) -> String {
    format!("E_EVENT_SOURCED_ACTOR: {}:{}: {why}", pos.line, pos.col)
}

/// The shared lexer reads `\u00eb` as the text `u00eb`, but Java reads a character.
/// Stored text must not depend on the compiler, so strings with `\u` are read again.
fn unicode_escapes(source: &str, tokens: &mut [Token]) -> Result<(), String> {
    if !source.contains("\\u") {
        return Ok(());
    }
    let chars: Vec<char> = source.chars().collect();
    let (mut line, mut col, mut previous_cr, mut at) = (1, 1, false, 0);
    for token in tokens {
        let Tok::Str(text) = &mut token.tok else { continue };
        while (line, col) < (token.pos.line, token.pos.col) {
            lexer::advance_source_position(chars[at], &mut previous_cr, &mut line, &mut col);
            at += 1;
        }
        let quote = chars[at];
        let mut units: Vec<u16> = Vec::new();
        let mut next = at + 1;
        while chars[next] != quote {
            let mut c = chars[next];
            if c == '\\' {
                next += 1;
                c = match chars[next] {
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    'u' => {
                        let digits: String = chars.iter().skip(next + 1).take(4).collect();
                        if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
                            return Err(refuse(token.pos, "write a Unicode escape as \\u and four hex digits"));
                        }
                        units.push(u16::from_str_radix(&digits, 16).unwrap());
                        next += 5;
                        continue;
                    }
                    other => other,
                };
            }
            units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
            next += 1;
        }
        *text = String::from_utf16(&units)
            .map_err(|_| refuse(token.pos, "the string contains half of a surrogate pair"))?;
    }
    Ok(())
}

/// A checked expression with its type and, for an int, its value if it is known here.
struct Checked {
    expr: Expr,
    ty: TypeId,
    constant: Option<i64>,
}

struct Local {
    ty: TypeId,
    constant: Option<i64>,
    /// A record that got another name or went into a list can no longer be used. Enums are copied.
    moved: bool,
}

/// What a `return` in the current function gives back.
#[derive(Clone, Copy, PartialEq)]
enum Returns {
    Value(TypeId),
    Decision(TypeId),
    List(TypeId),
}

struct Reader {
    tokens: Vec<Token>,
    at: usize,
    types: Vec<Type>,
    locals: Vec<Local>,
    scope: HashMap<String, usize>,
    nesting: usize,
}

impl Reader {
    fn peek(&self, ahead: usize) -> &Tok {
        &self.tokens[(self.at + ahead).min(self.tokens.len() - 1)].tok
    }
    fn pos(&self) -> Pos {
        self.tokens[self.at].pos
    }
    fn fail<T>(&self, why: impl std::fmt::Display) -> Result<T, String> {
        Err(refuse(self.pos(), why))
    }
    fn skip(&mut self) {
        if self.at + 1 < self.tokens.len() {
            self.at += 1;
        }
    }
    fn eat(&mut self, tok: &Tok) -> bool {
        let found = self.peek(0) == tok;
        if found {
            self.skip();
        }
        found
    }
    fn need(&mut self, tok: Tok, what: &str) -> Result<(), String> {
        if self.eat(&tok) { Ok(()) } else { self.fail(format_args!("expected {what}")) }
    }
    fn is_word(&self, ahead: usize, word: &str) -> bool {
        matches!(self.peek(ahead), Tok::Ident(found) if found == word)
    }
    fn eat_word(&mut self, word: &str) -> bool {
        let found = self.is_word(0, word);
        if found {
            self.skip();
        }
        found
    }
    fn words(&mut self, words: &[&str]) -> Result<(), String> {
        for word in words {
            if !self.eat_word(word) {
                return self.fail(format_args!("expected '{word}'"));
            }
        }
        Ok(())
    }
    /// A name that can be stored in type text or declared.
    fn name(&mut self) -> Result<String, String> {
        const RESERVED: &[&str] = &[
            "as", "const", "default", "define", "do", "elif", "else", "end", "enum", "eq", "false", "if", "let", "match",
            "neq", "on", "over", "pub", "pure", "record", "return", "state", "true", "val",
        ];
        let name = match self.peek(0) {
            Tok::Ident(name) => name.clone(),
            _ => return self.fail("expected a name"),
        };
        let plain = !name.starts_with(|c: char| c.is_ascii_digit())
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if !plain || name.len() > MAX_NAME {
            return self.fail(format_args!("a name has at most {MAX_NAME} ASCII letters, digits and underscores"));
        }
        if RESERVED.contains(&name.as_str()) {
            return self.fail(format_args!("'{name}' is a keyword"));
        }
        self.skip();
        Ok(name)
    }
    fn type_id(&mut self) -> Result<TypeId, String> {
        let pos = self.pos();
        let name = self.name()?;
        self.types.iter().position(|ty| ty.name == name).ok_or_else(|| {
            refuse(pos, format_args!("unknown type '{name}'; define it as a record or enum above the actor"))
        })
    }

    /// `use namespace demo.bank;`
    fn namespace(&mut self) -> Result<String, String> {
        let pos = self.pos();
        // Not taken from the folder, because moving the file would then lose the data.
        if !(self.eat_word("use") && self.eat_word("namespace")) {
            return Err(refuse(pos, "start the file with its namespace, such as 'use namespace demo.bank;'. It is stored with every actor"));
        }
        let mut namespace = self.name()?;
        if ["atto", "core", "alloc", "std"].contains(&namespace.as_str()) {
            return Err(refuse(pos, format_args!("the namespace {namespace} is reserved")));
        }
        while self.eat(&Tok::Dot) {
            namespace = format!("{namespace}.{}", self.name()?);
        }
        if namespace.len() > MAX_NAMESPACE {
            return Err(refuse(pos, format_args!("a namespace has at most {MAX_NAMESPACE} bytes")));
        }
        self.need(Tok::Semi, "';'")?;
        Ok(namespace)
    }

    fn file(&mut self) -> Result<Actor, String> {
        let namespace = self.namespace()?;
        loop {
            let early_pub = self.eat_word("pub");
            self.words(&["define"])?;
            let public = early_pub || self.eat_word("pub");
            if self.eat_word("record") {
                self.record()?;
            } else if self.eat_word("enum") {
                self.enumeration()?;
            } else if !(early_pub && public) && self.is_word(0, "durable") {
                let actor = self.actor(namespace)?;
                if *self.peek(0) != Tok::Eof {
                    return self.fail("expected nothing after the actor");
                }
                return Ok(actor);
            } else {
                return self.fail("only records, enums and one durable actor can be defined in this file");
            }
        }
    }

    fn declare(&mut self, pos: Pos, name: String, shape: Shape) -> Result<(), String> {
        if self.types.iter().any(|ty| ty.name == name) {
            return Err(refuse(pos, format_args!("the type {name} is defined twice")));
        }
        self.types.push(Type { name, shape });
        Ok(())
    }

    fn field_type(&mut self) -> Result<Scalar, String> {
        let kind = match self.peek(0) {
            Tok::Ident(word) => Scalar::named(word),
            _ => None,
        };
        match kind {
            Some(kind) => {
                self.skip();
                Ok(kind)
            }
            None => self.fail("a field can only be an int, bool or string"),
        }
    }

    fn add_field(&self, pos: Pos, fields: &mut Vec<(String, Scalar)>, name: String, kind: Scalar) -> Result<(), String> {
        if fields.iter().any(|(other, _)| *other == name) {
            return Err(refuse(pos, format_args!("the field {name} is defined twice")));
        }
        if fields.len() == MAX_FIELDS {
            return Err(refuse(pos, format_args!("more than {MAX_FIELDS} fields")));
        }
        fields.push((name, kind));
        Ok(())
    }

    fn record(&mut self) -> Result<(), String> {
        let pos = self.pos();
        let name = self.name()?;
        self.words(&["as"])?;
        let mut fields = Vec::new();
        while !self.eat_word("end") {
            let pos = self.pos();
            // `int balance;` or `balance: int;`
            let (field, kind) = if *self.peek(1) == Tok::Colon {
                let field = self.name()?;
                self.skip();
                (field, self.field_type()?)
            } else {
                let kind = self.field_type()?;
                (self.name()?, kind)
            };
            self.add_field(pos, &mut fields, field, kind)?;
            if !self.eat(&Tok::Semi) && !self.eat(&Tok::Comma) && !self.is_word(0, "end") {
                return self.fail("expected ';' after the field");
            }
        }
        if fields.is_empty() {
            return Err(refuse(pos, "a record needs a field"));
        }
        sort_fields(&mut fields);
        self.declare(pos, name, Shape::Record(Case { name: String::new(), fields }))
    }

    fn enumeration(&mut self) -> Result<(), String> {
        let pos = self.pos();
        let name = self.name()?;
        self.need(Tok::LBrace, "'{'")?;
        let mut cases: Vec<Case> = Vec::new();
        while !self.eat(&Tok::RBrace) {
            let pos = self.pos();
            let case = self.name()?;
            let mut fields = Vec::new();
            if self.eat(&Tok::LBrace) {
                loop {
                    let pos = self.pos();
                    let field = self.name()?;
                    self.need(Tok::Colon, "':'")?;
                    let kind = self.field_type()?;
                    self.add_field(pos, &mut fields, field, kind)?;
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.need(Tok::RBrace, "'}'")?;
                sort_fields(&mut fields);
            }
            if cases.iter().any(|other| other.name == case) {
                return Err(refuse(pos, format_args!("the case {case} is defined twice")));
            }
            if cases.len() == MAX_CASES {
                return Err(refuse(pos, format_args!("more than {MAX_CASES} cases")));
            }
            cases.push(Case { name: case, fields });
            if !self.eat(&Tok::Comma) && *self.peek(0) != Tok::RBrace {
                return self.fail("expected ',' after the case");
            }
        }
        if cases.is_empty() {
            return Err(refuse(pos, "an enum needs a case"));
        }
        self.declare(pos, name, Shape::Enum(cases))
    }

    fn actor(&mut self, namespace: String) -> Result<Actor, String> {
        self.words(&["durable", "actor"])?;
        let name = self.name()?;
        self.words(&["implements", "EventSourced"])?;
        self.need(Tok::Lt, "'<'")?;
        let state = self.type_id()?;
        self.need(Tok::Comma, "','")?;
        let command = self.type_id()?;
        self.need(Tok::Comma, "','")?;
        let event = self.type_id()?;
        self.need(Tok::Gt, "'>'")?;
        let effect = if self.eat(&Tok::Comma) {
            self.words(&["Publishes"])?;
            self.need(Tok::Lt, "'<'")?;
            for wanted in [state, event] {
                let pos = self.pos();
                if self.type_id()? != wanted {
                    return Err(refuse(pos, format_args!("expected {}, as in EventSourced", self.types[wanted].name)));
                }
                self.need(Tok::Comma, "','")?;
            }
            let effect = self.type_id()?;
            self.need(Tok::Gt, "'>'")?;
            Some(effect)
        } else {
            None
        };
        self.words(&["as", "state"])?;
        self.need(Tok::LBrace, "'{'")?;
        self.words(&["let"])?;
        let pos = self.pos();
        if self.type_id()? != state {
            return Err(refuse(pos, format_args!("the state must be a {}", self.types[state].name)));
        }
        let field = self.name()?;
        if !self.eat(&Tok::Assign) {
            self.need(Tok::Colon, "'='")?;
        }
        let initial = self.value(state)?.expr;
        self.need(Tok::Semi, "';'")?;
        self.need(Tok::RBrace, "'}'; an event-sourced actor has one state field")?;
        let (mut decide, mut apply_event, mut effects) = (None, None, None);
        while !self.eat_word("end") {
            self.eat_word("pure");
            let pos = self.pos();
            let (slot, second, returns) = if self.eat_word("decide") {
                (&mut decide, command, Returns::Decision(event))
            } else if self.eat_word("apply_event") {
                (&mut apply_event, event, Returns::Value(state))
            } else if self.eat_word("effects") {
                let Some(effect) = effect else {
                    return Err(refuse(pos, format_args!("effects needs 'Publishes<{}, {}, Effect>' after EventSourced", self.types[state].name, self.types[event].name)));
                };
                (&mut effects, event, Returns::List(effect))
            } else {
                return self.fail("expected decide, apply_event, effects or 'end'");
            };
            if slot.is_some() {
                return Err(refuse(pos, "the method is defined twice"));
            }
            *slot = Some(self.method([state, second], returns)?);
        }
        if effect.is_some() && effects.is_none() {
            return self.fail("an actor that implements Publishes must define effects");
        }
        match (decide, apply_event) {
            (Some(decide), Some(apply_event)) => Ok(Actor {
                namespace, name, field, types: self.types.clone(), state, command, event, initial, decide, apply_event,
                effects: effect.zip(effects),
            }),
            _ => self.fail("the actor must define both decide and apply_event"),
        }
    }

    fn method(&mut self, parameters: [TypeId; 2], returns: Returns) -> Result<Vec<Stmt>, String> {
        self.locals.clear();
        self.scope.clear();
        self.need(Tok::LParen, "'('")?;
        for (i, wanted) in parameters.into_iter().enumerate() {
            if i > 0 {
                self.need(Tok::Comma, "','")?;
            }
            // `Account account` or `account: Account`
            let pos = self.pos();
            let (found, name) = if *self.peek(1) == Tok::Colon {
                let name = self.name()?;
                self.skip();
                (self.type_id()?, name)
            } else {
                (self.type_id()?, self.name()?)
            };
            if found != wanted {
                return Err(refuse(pos, format_args!("this parameter must be a {}", self.types[wanted].name)));
            }
            self.bind(pos, name, found, None)?;
        }
        self.need(Tok::RParen, "')'")?;
        if !self.eat(&Tok::Colon) {
            self.need(Tok::Arrow, "':'")?;
        }
        let pos = self.pos();
        let found = match returns {
            Returns::Value(_) => self.type_id()?,
            Returns::List(_) => {
                self.words(&["Array"])?;
                self.need(Tok::Lt, "'<'")?;
                let item = self.type_id()?;
                self.need(Tok::Gt, "'>'")?;
                item
            }
            Returns::Decision(_) => {
                self.words(&["Result"])?;
                self.need(Tok::Lt, "'<'")?;
                self.words(&["Array"])?;
                self.need(Tok::Lt, "'<'")?;
                let event = self.type_id()?;
                self.need(Tok::Gt, "'>'")?;
                self.need(Tok::Comma, "','")?;
                self.words(&["string"])?;
                self.need(Tok::Gt, "'>'")?;
                event
            }
        };
        let (Returns::Value(wanted) | Returns::Decision(wanted) | Returns::List(wanted)) = returns;
        if found != wanted {
            return Err(refuse(pos, format_args!("expected the type {}", self.types[wanted].name)));
        }
        let pos = self.pos();
        let (body, returned) = self.block(returns)?;
        if !returned {
            return Err(refuse(pos, "every path must return a value"));
        }
        Ok(body)
    }

    fn bind(&mut self, pos: Pos, name: String, ty: TypeId, constant: Option<i64>) -> Result<usize, String> {
        if self.scope.contains_key(&name) || self.types.iter().any(|other| other.name == name) {
            return Err(refuse(pos, format_args!("'{name}' hides another name")));
        }
        self.scope.insert(name, self.locals.len());
        self.locals.push(Local { ty, constant, moved: false });
        Ok(self.locals.len() - 1)
    }

    /// The value goes to a new name or into a list.
    fn give_away(&mut self, value: &Checked) {
        if let (Expr::Local(from), Shape::Record(_)) = (&value.expr, &self.types[value.ty].shape) {
            self.locals[*from].moved = true;
        }
    }

    fn moves(&self) -> Vec<bool> {
        self.locals.iter().map(|local| local.moved).collect()
    }

    /// Goes back to the moves before a branch. Returns the moves that the branch made,
    /// or none if it returned, because then no later code sees them.
    fn leave_branch(&mut self, before: &[bool], returned: bool) -> Vec<usize> {
        let mut made = Vec::new();
        for (i, was) in before.iter().enumerate() {
            if self.locals[i].moved && !was && !returned {
                made.push(i);
            }
            self.locals[i].moved = *was;
        }
        made
    }

    fn mark_moved(&mut self, moved: Vec<usize>) {
        for i in moved {
            self.locals[i].moved = true;
        }
    }

    fn deeper(&mut self) -> Result<(), String> {
        self.nesting += 1;
        if self.nesting > MAX_NESTING { self.fail("nested too deeply") } else { Ok(()) }
    }

    /// Reads `{ ... }`. The flag says whether it always returns.
    fn block(&mut self, returns: Returns) -> Result<(Vec<Stmt>, bool), String> {
        self.deeper()?;
        self.need(Tok::LBrace, "'{'")?;
        let outer = self.scope.clone();
        let (mut body, mut returned) = (Vec::new(), false);
        while !self.eat(&Tok::RBrace) {
            if returned {
                return self.fail("code after a return can never run");
            }
            returned = self.statement(returns, &mut body)?;
        }
        self.scope = outer;
        self.nesting -= 1;
        Ok((body, returned))
    }

    fn statement(&mut self, returns: Returns, body: &mut Vec<Stmt>) -> Result<bool, String> {
        if self.eat_word("return") || self.eat(&Tok::Caret) {
            if self.eat_word("match") {
                let (found, returned) = self.match_arms(returns, true)?;
                body.push(found);
                self.end_statement()?;
                return Ok(returned);
            }
            body.push(self.returned(returns)?);
            self.end_statement()?;
            return Ok(true);
        }
        if self.eat_word("const") {
            // `const int x = 1;`, `const x: int = 1;` or `const x = 1;`
            let pos;
            let (declared, name) = if matches!(self.peek(1), Tok::Ident(_)) {
                let ty = self.type_id()?;
                pos = self.pos();
                (Some(ty), self.name()?)
            } else {
                pos = self.pos();
                let name = self.name()?;
                (if self.eat(&Tok::Colon) { Some(self.type_id()?) } else { None }, name)
            };
            self.need(Tok::Assign, "'='")?;
            let value = match declared {
                Some(ty) => self.value(ty)?,
                None => {
                    let pos = self.pos();
                    let value = self.expression(None)?;
                    if matches!(self.types[value.ty].shape, Shape::Record(_)) && matches!(value.expr, Expr::Make(..)) {
                        return Err(refuse(pos, "declare the type of a local record"));
                    }
                    value
                }
            };
            self.need(Tok::Semi, "';'")?;
            self.give_away(&value);
            let local = self.bind(pos, name, value.ty, value.constant)?;
            body.push(Stmt::Const(local, value.expr));
            return Ok(false);
        }
        if self.eat_word("if") {
            let (mut branches, mut all) = (Vec::new(), true);
            let (before, mut moved) = (self.moves(), Vec::new());
            loop {
                let condition = self.value(BOOL)?.expr;
                let (then, returned) = self.block(returns)?;
                moved.extend(self.leave_branch(&before, returned));
                branches.push((condition, then));
                all &= returned;
                if self.eat_word("elif") || self.is_word(0, "else") && self.is_word(1, "if") && { self.skip(); self.skip(); true } {
                    continue;
                }
                break;
            }
            let otherwise = if self.eat_word("else") {
                let (otherwise, returned) = self.block(returns)?;
                moved.extend(self.leave_branch(&before, returned));
                all &= returned;
                otherwise
            } else {
                all = false;
                Vec::new()
            };
            self.mark_moved(moved);
            body.push(Stmt::If(branches, otherwise));
            return Ok(all);
        }
        if self.eat_word("do") {
            self.words(&["match"])?;
            let (found, returned) = self.match_arms(returns, false)?;
            body.push(found);
            return Ok(returned);
        }
        self.fail("only const, if, do match and return are supported here")
    }

    fn end_statement(&mut self) -> Result<(), String> {
        if self.eat(&Tok::Semi) || *self.peek(0) == Tok::RBrace { Ok(()) } else { self.fail("expected ';'") }
    }

    /// What follows `return`, or the arrow of a value match.
    fn returned(&mut self, returns: Returns) -> Result<Stmt, String> {
        let event = match returns {
            Returns::Value(ty) => return Ok(Stmt::Return(self.value(ty)?.expr)),
            Returns::List(item) => return self.list(item),
            Returns::Decision(event) => event,
        };
        if self.eat_word("Err") {
            self.need(Tok::LParen, "'('")?;
            let reason = self.value(TEXT)?.expr;
            self.need(Tok::RParen, "')'")?;
            return Ok(Stmt::Refuse(reason));
        }
        if !self.eat_word("Ok") {
            return self.fail("return Ok([event, ...]) or Err(reason)");
        }
        self.need(Tok::LParen, "'('")?;
        let events = self.list(event)?;
        self.need(Tok::RParen, "')'")?;
        Ok(events)
    }

    /// `[value, ...]`
    fn list(&mut self, item: TypeId) -> Result<Stmt, String> {
        self.need(Tok::LBracket, "'['")?;
        let mut items = Vec::new();
        if !self.eat(&Tok::RBracket) {
            loop {
                if items.len() == MAX_ITEMS {
                    return self.fail(format_args!("more than {MAX_ITEMS} values"));
                }
                let value = self.value(item)?;
                self.give_away(&value);
                items.push(value.expr);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            self.need(Tok::RBracket, "']'")?;
        }
        Ok(Stmt::List(items))
    }

    /// Every case must be covered once, so a case added later cannot be forgotten.
    fn match_arms(&mut self, returns: Returns, value: bool) -> Result<(Stmt, bool), String> {
        let pos = self.pos();
        let subject = self.expression(None)?;
        let ty = subject.ty;
        if !matches!(self.types[ty].shape, Shape::Enum(_)) || !matches!(subject.expr, Expr::Local(_)) {
            return Err(refuse(pos, "match needs a parameter or local that holds an enum"));
        }
        self.words(&["over"])?;
        let count = self.types[ty].cases().len();
        let (mut arms, mut all): (Vec<Arm>, bool) = (Vec::new(), true);
        let (before, mut moved) = (self.moves(), Vec::new());
        while !self.eat_word("end") {
            let pos = self.pos();
            if arms.len() == count || arms.last().is_some_and(|arm| arm.case.is_none()) {
                return self.fail("this arm can never run");
            }
            let outer = self.scope.clone();
            let mut arm = Arm { case: None, binds: Vec::new(), body: Vec::new() };
            if !self.eat_word("default") {
                self.words(&["on"])?;
                if !self.eat_word("_") {
                    self.pattern(ty, &mut arm)?;
                }
            }
            if arm.case.is_some() && arms.iter().any(|other| other.case == arm.case) {
                return Err(refuse(pos, "this case is already covered"));
            }
            self.need(Tok::Arrow, "'->'")?;
            let mut returned = true;
            if *self.peek(0) == Tok::LBrace && (!value || !matches!(self.peek(2), Tok::Colon)) {
                let (body, always) = self.block(returns)?;
                returned = always;
                if value && (!returned || body[..body.len() - 1].iter().any(|stmt| !matches!(stmt, Stmt::Const(..)))) {
                    return Err(refuse(pos, "an arm of 'return match' holds consts and then one return"));
                }
                all &= returned;
                arm.body = body;
            } else if value {
                arm.body.push(self.returned(returns)?);
                if !self.eat(&Tok::Semi) && !self.eat(&Tok::Comma) && !self.is_word(0, "end") {
                    return self.fail("expected ';' after the arm");
                }
            } else {
                return self.fail("expected '{'");
            }
            self.scope = outer;
            moved.extend(self.leave_branch(&before, returned));
            arms.push(arm);
        }
        self.mark_moved(moved);
        if arms.len() != count && arms.last().is_none_or(|arm| arm.case.is_some()) {
            return Err(refuse(pos, "match must cover every case"));
        }
        Ok((Stmt::Match(subject.expr, ty, arms), all))
    }

    /// `Type.Case` or `Type.Case { field, other }`
    fn pattern(&mut self, ty: TypeId, arm: &mut Arm) -> Result<(), String> {
        let pos = self.pos();
        if self.type_id()? != ty {
            return Err(refuse(pos, format_args!("expected a case of {}", self.types[ty].name)));
        }
        self.need(Tok::Dot, "'.'")?;
        let case = self.case_name(ty)?;
        arm.case = Some(case);
        let fields = self.types[ty].cases()[case].fields.clone();
        if fields.is_empty() {
            return Ok(());
        }
        self.need(Tok::LBrace, "'{' and the fields of the case")?;
        loop {
            let pos = self.pos();
            let name = self.name()?;
            let Some(field) = fields.iter().position(|(other, _)| *other == name) else {
                return Err(refuse(pos, format_args!("the case has no field {name}")));
            };
            let local = self.bind(pos, name, scalar_id(fields[field].1), None)?;
            arm.binds.push((field, local));
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.need(Tok::RBrace, "'}'")
    }

    fn case_name(&mut self, ty: TypeId) -> Result<usize, String> {
        let pos = self.pos();
        let name = self.name()?;
        self.types[ty].cases().iter().position(|case| case.name == name).ok_or_else(|| {
            refuse(pos, format_args!("{} has no case {name}", self.types[ty].name))
        })
    }

    fn value(&mut self, wanted: TypeId) -> Result<Checked, String> {
        let pos = self.pos();
        let value = self.expression(Some(wanted))?;
        if value.ty != wanted {
            return Err(refuse(pos, format_args!("expected {}, found {}", self.types[wanted].name, self.types[value.ty].name)));
        }
        Ok(value)
    }

    fn expression(&mut self, wanted: Option<TypeId>) -> Result<Checked, String> {
        self.deeper()?;
        let value = self.binary(0, wanted)?;
        self.nesting -= 1;
        Ok(value)
    }

    /// The operator at this precedence, and how many tokens it has.
    fn operator(&self, level: usize) -> Option<(Op, usize)> {
        let twice = |tok: &Tok| {
            let (a, b) = (self.tokens[self.at].pos, self.tokens[(self.at + 1).min(self.tokens.len() - 1)].pos);
            self.peek(0) == tok && self.peek(1) == tok && a.line == b.line && a.col + 1 == b.col
        };
        let op = match (level, self.peek(0)) {
            (0, Tok::Pipe) if twice(&Tok::Pipe) => return Some((Op::Or, 2)),
            (1, Tok::Amp) if twice(&Tok::Amp) => return Some((Op::And, 2)),
            (2, Tok::EqEq) => Op::Eq,
            (2, Tok::NotEq) => Op::Ne,
            (2, Tok::Ident(word)) if word == "eq" => Op::Eq,
            (2, Tok::Ident(word)) if word == "neq" => Op::Ne,
            (3, Tok::Lt) => Op::Lt,
            (3, Tok::Le) => Op::Le,
            (3, Tok::Gt) => Op::Gt,
            (3, Tok::Ge) => Op::Ge,
            (4, Tok::Plus) => Op::Add,
            (4, Tok::Minus) => Op::Sub,
            (5, Tok::Star) => Op::Mul,
            _ => return None,
        };
        Some((op, 1))
    }

    fn binary(&mut self, level: usize, wanted: Option<TypeId>) -> Result<Checked, String> {
        if level == 6 {
            return self.unary(wanted);
        }
        let mut left = self.binary(level + 1, wanted)?;
        while let Some((op, length)) = self.operator(level) {
            let pos = self.pos();
            (0..length).for_each(|_| self.skip());
            let right = self.binary(level + 1, None)?;
            let (operands, result) = match op {
                Op::Add | Op::Sub | Op::Mul => (INT, INT),
                Op::Lt | Op::Le | Op::Gt | Op::Ge => (INT, BOOL),
                Op::And | Op::Or => (BOOL, BOOL),
                Op::Eq | Op::Ne => (left.ty, BOOL),
            };
            if !matches!(self.types[operands].shape, Shape::Scalar(_)) {
                return Err(refuse(pos, "compare fields, not whole records or enums"));
            }
            if left.ty != operands || right.ty != operands {
                return Err(refuse(pos, format_args!("this operator needs two {} values", self.types[operands].name)));
            }
            let constant = match (op, left.constant, right.constant) {
                (Op::Add, Some(a), Some(b)) => Some(known(pos, a.checked_add(b))?),
                (Op::Sub, Some(a), Some(b)) => Some(known(pos, a.checked_sub(b))?),
                (Op::Mul, Some(a), Some(b)) => Some(known(pos, a.checked_mul(b))?),
                _ => None,
            };
            left = Checked { expr: Expr::Binary(op, operands, left.expr.into(), right.expr.into()), ty: result, constant };
        }
        Ok(left)
    }

    fn unary(&mut self, wanted: Option<TypeId>) -> Result<Checked, String> {
        let pos = self.pos();
        if self.eat(&Tok::Minus) {
            // The smallest int can only be written directly after its minus sign.
            if self.eat(&Tok::Int(None)) {
                return Ok(Checked { expr: Expr::Int(i64::MIN), ty: INT, constant: Some(i64::MIN) });
            }
            self.deeper()?;
            let of = self.unary(None)?;
            self.nesting -= 1;
            if of.ty != INT {
                return Err(refuse(pos, "'-' needs an int"));
            }
            let constant = of.constant.map(|of| known(pos, of.checked_neg())).transpose()?;
            return Ok(Checked { expr: Expr::Negate(of.expr.into()), ty: INT, constant });
        }
        if self.eat(&Tok::Bang) {
            self.deeper()?;
            let of = self.unary(None)?;
            self.nesting -= 1;
            if of.ty != BOOL {
                return Err(refuse(pos, "'!' needs a bool"));
            }
            return Ok(Checked { expr: Expr::Not(of.expr.into()), ty: BOOL, constant: None });
        }
        let mut value = self.primary(wanted)?;
        while self.eat(&Tok::Dot) {
            let pos = self.pos();
            let name = self.name()?;
            if matches!(value.expr, Expr::Make(..)) {
                return Err(refuse(pos, "give the record a name before reading its fields"));
            }
            let field = match &self.types[value.ty].shape {
                Shape::Record(one) => one.fields.iter().position(|(other, _)| *other == name).map(|i| (i, one.fields[i].1)),
                _ => None,
            };
            let Some((field, kind)) = field else {
                return Err(refuse(pos, format_args!("{} has no field {name}", self.types[value.ty].name)));
            };
            value = Checked { expr: Expr::Field(value.expr.into(), field), ty: scalar_id(kind), constant: None };
        }
        Ok(value)
    }

    fn primary(&mut self, wanted: Option<TypeId>) -> Result<Checked, String> {
        let pos = self.pos();
        let plain = |expr, ty| Ok(Checked { expr, ty, constant: None });
        match self.peek(0).clone() {
            Tok::Int(Some(number)) => {
                self.skip();
                let number = known(pos, i64::try_from(number).ok())?;
                Ok(Checked { expr: Expr::Int(number), ty: INT, constant: Some(number) })
            }
            Tok::Int(None) => self.fail("the number does not fit in an int"),
            Tok::Str(text) => {
                self.skip();
                plain(Expr::Text(text), TEXT)
            }
            Tok::LParen => {
                self.skip();
                let value = self.expression(wanted)?;
                self.need(Tok::RParen, "')'")?;
                Ok(value)
            }
            // A record without its type's name, where the type is known.
            Tok::LBrace => match wanted {
                Some(ty) if matches!(self.types[ty].shape, Shape::Record(_)) => self.make(ty, 0),
                _ => self.fail("declare the type of a record"),
            },
            Tok::Ident(word) if word == "true" || word == "false" => {
                self.skip();
                plain(Expr::Bool(word == "true"), BOOL)
            }
            Tok::Ident(word) => {
                if let Some(&local) = self.scope.get(&word) {
                    self.skip();
                    let Local { ty, constant, moved } = self.locals[local];
                    if moved {
                        return Err(refuse(pos, format_args!("E_MOVED: '{word}' was moved")));
                    }
                    return Ok(Checked { expr: Expr::Local(local), ty, constant });
                }
                let Some(ty) = self.types.iter().position(|ty| ty.name == word) else {
                    return self.fail(format_args!("unknown name '{word}'"));
                };
                self.skip();
                match &self.types[ty].shape {
                    Shape::Scalar(_) => Err(refuse(pos, "a type is not a value")),
                    Shape::Record(_) => self.make(ty, 0),
                    Shape::Enum(_) => {
                        self.need(Tok::Dot, "'.' and a case")?;
                        let case = self.case_name(ty)?;
                        if self.types[ty].cases()[case].fields.is_empty() {
                            return plain(Expr::Make(ty, case, Vec::new()), ty);
                        }
                        self.need(Tok::LParen, "the fields of the case as ({ field: value })")?;
                        let value = self.make(ty, case)?;
                        self.need(Tok::RParen, "')'")?;
                        Ok(value)
                    }
                }
            }
            _ => self.fail("expected a value"),
        }
    }

    /// `{ field: value, ... }` with every field once, in any order.
    fn make(&mut self, ty: TypeId, case: usize) -> Result<Checked, String> {
        let pos = self.pos();
        self.need(Tok::LBrace, "'{'")?;
        let fields = self.types[ty].cases()[case].fields.clone();
        let mut values: Vec<Option<Expr>> = vec![None; fields.len()];
        loop {
            let pos = self.pos();
            let name = self.name()?;
            let Some(field) = fields.iter().position(|(other, _)| *other == name) else {
                return Err(refuse(pos, format_args!("unexpected field '{name}'")));
            };
            if values[field].is_some() {
                return Err(refuse(pos, format_args!("the field '{name}' is given twice")));
            }
            self.need(Tok::Colon, "':'")?;
            values[field] = Some(self.value(scalar_id(fields[field].1))?.expr);
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.need(Tok::RBrace, "'}'")?;
        if let Some(missing) = values.iter().position(Option::is_none) {
            return Err(refuse(pos, format_args!("missing field '{}'", fields[missing].0)));
        }
        Ok(Checked { expr: Expr::Make(ty, case, values.into_iter().flatten().collect()), ty, constant: None })
    }
}

fn known(pos: Pos, value: Option<i64>) -> Result<i64, String> {
    value.ok_or_else(|| format!("E_CONST_OVERFLOW: {}:{}: the result does not fit in an int", pos.line, pos.col))
}
