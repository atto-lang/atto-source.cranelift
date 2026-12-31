//! Typed nominal source frontend for native synchronous roots.
//! Owned record and shared-reference types retain their declaration identity.
//! All guest expressions are lowered to a typed graph before native emission.
use crate::functional_pipelines::{LinkedImportKind, LinkedUnit};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
#[path = "nominal_borrow_audit.rs"]
mod borrow_audit;
use borrow_audit::Audit;
#[path = "nominal_http.rs"]
mod http;
#[path = "nominal_purity.rs"]
mod purity;
pub(crate) use http::HttpOp;
#[path = "nominal_cli.rs"]
mod cli;
#[path = "nominal_nio.rs"]
mod nio;
pub(crate) use cli::{CliOp, DB_ERROR_SCHEMA, IO_ERROR_SCHEMA, SELECT_RESULT_SCHEMA};
pub(crate) use nio::{BytesOp, NIO_PAIR_SCHEMA, NioOp};
#[path = "nominal_enum.rs"]
mod enums;
#[path = "nominal_actor.rs"]
mod generic_actor;
#[path = "nominal_mail.rs"]
mod mail;
#[path = "nominal_stream.rs"]
mod stream;
#[path = "nominal_targets.rs"]
mod targets;
pub(crate) use generic_actor::{
    ActorProtocol, ActorValueLayout, ActorValueShape, GenericActorSignature, MAIL_SCHEMA,
    PIPE_ERROR_SCHEMA, PipeActorSignature, REPLY_ERROR_SCHEMA, REQUEST_ERROR_SCHEMA,
};
pub(crate) use mail::{MailActorProgram, MailActorSignature, SEND_ERROR_SCHEMA};
pub(crate) use stream::StreamStage;

const MAX_SOURCE: usize = 64 * 1024;
const MAX_TOKENS: usize = 32768;
const MAX_DEPTH: usize = 48;
const MAX_FIELDS: usize = 16;
const MAX_ARGUMENTS: usize = 128;
const MAX_FUNCTIONS: usize = 512;
const MAX_CLASSES: usize = 512;
const MAX_LOCALS: usize = 256;
const MAX_FILE_MODULES: usize = 64;

fn error(detail: impl std::fmt::Display) -> String {
    format!("E_NOMINAL_SOURCE: {detail}")
}

fn lex(source: &str) -> Result<Vec<String>, String> {
    use crate::frontend::{line_break_width, quoted_source, skip_block_comment};
    if source.len() > MAX_SOURCE {
        return Err(error("source limit"));
    }
    crate::frontend::reject_source_unicode_controls(source)?;
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let newline = line_break_width(bytes, at);
        if newline != 0 {
            at += newline;
            continue;
        }
        if bytes[at].is_ascii_whitespace() {
            at += 1;
            continue;
        }
        if bytes[at..].starts_with(b"//") {
            while at < bytes.len() && line_break_width(bytes, at) == 0 {
                at += 1;
            }
            continue;
        }
        if bytes[at..].starts_with(b"/*") {
            at = skip_block_comment(bytes, at)?;
            continue;
        }
        if tokens.len() == MAX_TOKENS {
            return Err(error("token limit"));
        }
        let begin = at;
        if matches!(bytes[at], b'\'' | b'"') {
            at = quoted_source::scan_quoted(source, at)
                .map_err(|failure| error(format!("E_SYNTAX: {failure}")))?;
        } else if bytes[at].is_ascii_alphabetic() || bytes[at] == b'_' {
            at += 1;
            while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
                at += 1;
            }
            if matches!(
                &source[begin..at],
                "borrow"
                    | "share"
                    | "take"
                    | "copy"
                    | "stop"
                    | "throw"
                    | "panic"
                    | "trap"
                    | "lt"
                    | "lifetime"
            ) && bytes.get(at) == Some(&b'!')
                && bytes.get(at + 1) != Some(&b'=')
            {
                at += 1;
                if &source[begin..at] == "copy!" && bytes.get(at) == Some(&b'!') {
                    at += 1;
                }
                if matches!(&source[begin..at], "lt!" | "lifetime!")
                    && !bytes.get(at).is_some_and(u8::is_ascii_whitespace)
                {
                    return Err(error(
                        "E_LIFETIME: lifetime declaration requires ASCII whitespace after the bang",
                    ));
                }
            }
        } else if bytes[at].is_ascii_digit() {
            at += 1;
            while at < bytes.len() && (bytes[at].is_ascii_digit() || bytes[at] == b'_') {
                at += 1;
            }
        } else if source[at..].starts_with(">>>") || source[at..].starts_with("<<<") {
            at += 3;
        } else if [
            "->", "<-", "==", "!=", "<=", ">=", "&&", "||", "++", "|>", "^^",
        ]
        .iter()
        .any(|op| source[at..].starts_with(op))
        {
            at += 2;
        } else if b"(){}[]:;,<>.+-*/!?=^|&#~".contains(&bytes[at]) {
            at += 1;
        } else {
            return Err(error(format!("unexpected lexical token at byte {at}")));
        }
        tokens.push(source[begin..at].to_owned());
    }
    tokens.push("<eof>".into());
    Ok(tokens)
}

#[derive(Clone, Debug)]
struct TypeSyntax {
    name: Vec<String>,
    args: Vec<TypeSyntax>,
    lifetime: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Loan {
    Borrow,
    BorrowMut,
    Take,
    Default,
}
#[derive(Clone)]
struct Parameter {
    name: String,
    ty: TypeSyntax,
    loan: Loan,
}

#[derive(Clone)]
struct RawField {
    name: String,
    ty: TypeSyntax,
    public: bool,
    mutable: bool,
    writable_ref: bool,
    init: Option<Expr>,
}
#[derive(Clone)]
struct RawClass {
    name: String,
    public: bool,
    fields: Vec<RawField>,
    methods: Vec<RawFunction>,
    constructor: Option<RawConstructor>,
    implements: Vec<TypeSyntax>,
}
#[derive(Clone)]
struct RawInterface {
    name: String,
    public: bool,
    methods: Vec<RawInterfaceMethod>,
}
#[derive(Clone)]
struct RawInterfaceMethod {
    name: String,
    receiver_mut: bool,
    params: Vec<Parameter>,
    result: TypeSyntax,
}
#[derive(Clone)]
struct RawConstructor {
    public: bool,
    params: Vec<Parameter>,
    body: Vec<Stmt>,
}
#[derive(Clone)]
struct RawFunction {
    name: String,
    type_parameter: Option<String>,
    lifetimes: Vec<String>,
    public: bool,
    receiver_mut: bool,
    routine: bool,
    suspends: bool,
    static_method: bool,
    params: Vec<Parameter>,
    result: TypeSyntax,
    body: Vec<Stmt>,
}

#[derive(Clone)]
struct RawActor {
    name: String,
    public: bool,
    contract: Option<(TypeSyntax, TypeSyntax)>,
    pipe_contract: Option<(TypeSyntax, TypeSyntax)>,
    isolated: bool,
    serial: bool,
    unary: bool,
    receive: RawFunction,
    fields: Vec<RawField>,
    receive_effects: (bool, bool),
    init: Option<(RawFunction, (bool, bool))>,
    // Present only beside init(...); a lone on_start is `init`.
    on_start: Option<(RawFunction, (bool, bool))>,
    init_written: bool,
    retire: Option<(RawFunction, (bool, bool))>,
    members: Vec<(RawFunction, (bool, bool))>,
}

#[derive(Clone, Debug)]
enum Expr {
    Int(i64),
    Bool(bool),
    Text(String),
    Name(String),
    Member(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>),
    New(TypeSyntax, Vec<Expr>),
    Prefix(String, Box<Expr>),
    Binary(String, Box<Expr>, Box<Expr>),
    Choose(Box<Expr>, Box<Expr>, Box<Expr>),
    StateGuard(bool, String, Vec<Stmt>, Option<Box<Expr>>),
    Sleep(i64),
    Spawn(TypeSyntax, Vec<Expr>, Option<i64>, SupervisorSelection),
    PipeBuffer(TypeSyntax, Box<Expr>),
    Task(TypeSyntax, Vec<Stmt>),
    List(Vec<Expr>),
    Lambda(String, bool, Box<Expr>),
    NamedArg(String, Box<Expr>),
    Symbol(String),
    SelectPlan(Box<Expr>),
    SelectStatic(TypeSyntax, Vec<SelectArmSyntax>),
    ChannelNew(TypeSyntax, Box<Expr>),
    TryChannelWrite(Box<Expr>, Box<Expr>),
    Variant(Box<Expr>, Vec<(String, Expr)>),
    /// `ActorTargets<T>` or `ActorSlot<A>` before `.`.
    Type(TypeSyntax),
    /// Postfix `?`.
    Early(Box<Expr>),
    Match(Option<TypeSyntax>, Box<Expr>, Vec<(enums::Pattern, Expr)>),
}
/// Hosted migration profile: selection is resolved authority, not a value
/// that the guest can fabricate or send through a DATA channel.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) enum SupervisorSelection {
    InheritedLegacy,
    Workers,
}

#[derive(Clone, Debug)]
struct SelectArmSyntax {
    future: bool,
    endpoint: Expr,
    annotation: Option<TypeSyntax>,
    binding: String,
    arm: Expr,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BindingFlavor {
    Read,
    MutableValue,
    Rebind,
    RebindMut,
}
impl BindingFlavor {
    fn rebinds(self) -> bool {
        matches!(self, Self::Rebind | Self::RebindMut)
    }
    fn writable(self) -> bool {
        matches!(self, Self::MutableValue | Self::RebindMut)
    }
}
#[derive(Clone, Debug)]
enum Stmt {
    Let(String, Option<TypeSyntax>, Expr, BindingFlavor),
    TupleLet(Vec<String>, Expr, BindingFlavor),
    Set(Expr, Expr),
    InitField(String, Expr),
    For(Box<Stmt>, Expr, Box<Stmt>, Vec<Stmt>),
    ForEach(String, Expr, Vec<Stmt>),
    Loop(Vec<Stmt>),
    Break,
    Continue,
    Panic(Expr),
    Throw(Expr),
    ActorMatch(Expr, Vec<(TypeSyntax, String, Vec<Stmt>)>),
    TryWriteMatch(Expr, Vec<(i64, Option<String>, Vec<Stmt>)>),
    EnumMatch(Expr, Vec<(enums::Pattern, Vec<Stmt>)>),
    WriteChannel(Expr, Expr),
    Cooperate,
    Try(Vec<Stmt>, String, Vec<Stmt>),
    Return(Option<Expr>),
    If(Expr, Vec<Stmt>, Vec<Stmt>),
    Eval(Expr),
}

/// Whether every path through a guard failure block leaves the guard. A jump that
/// ends the block acts on a loop around the guard; an inner loop keeps its own.
fn leaves_guard(body: &[Stmt]) -> bool {
    match body.last() {
        Some(Stmt::Return(_) | Stmt::Break | Stmt::Continue) => true,
        Some(Stmt::If(_, yes, no)) => leaves_guard(yes) && leaves_guard(no),
        _ => false,
    }
}
/// Whether a statement can leave the block by failing, which is not a guard exit.
fn fails(statement: &Stmt) -> bool {
    match statement {
        Stmt::Throw(_) | Stmt::Panic(_) => true,
        Stmt::If(_, yes, no) => yes.iter().chain(no).any(fails),
        Stmt::Loop(body) | Stmt::For(_, _, _, body) | Stmt::ForEach(_, _, body) => {
            body.iter().any(fails)
        }
        Stmt::ActorMatch(_, arms) => arms.iter().any(|arm| arm.2.iter().any(fails)),
        Stmt::TryWriteMatch(_, arms) => arms.iter().any(|arm| arm.2.iter().any(fails)),
        Stmt::EnumMatch(_, arms) => arms.iter().any(|arm| arm.1.iter().any(fails)),
        // The body's own `throw!` is caught.
        Stmt::Try(_, _, catch) => catch.iter().any(fails),
        _ => false,
    }
}

struct RawUnit {
    namespace: Option<String>,
    module: Option<(String, bool)>,
    // Modules declared inside the program's own file, in source order.
    file_modules: Vec<RawUnit>,
    classes: Vec<RawClass>,
    interfaces: Vec<RawInterface>,
    actors: Vec<RawActor>,
    functions: Vec<RawFunction>,
    enums: Vec<enums::RawEnum>,
    /// `T` of every written `ActorTargets<T>`.
    targets: Vec<TypeSyntax>,
    imports: HashMap<String, usize>,
    provider: Option<cli::Provider>,
    uses_http: bool,
}
/// Passed as the precedence, reads one operand and stops at any binary operator.
/// It is below every operator rank, so it is never a rank plus one.
const OPERAND: u8 = 8;
/// Binary operator ranks, loosest first (atto-spec bitwise-and-stream-operators-v1).
fn binary_rank(op: &str) -> Option<u8> {
    Some(match op {
        "||" | "or" | "|>" | "pipe" => 10,
        "&&" | "and" => 11,
        "^^" => 12,
        "&" => 13,
        "==" | "!=" | "eq" | "neq" | "is" => 14,
        "<" | "<=" | ">" | ">=" => 15,
        "<<<" | ">>>" | "ashr" => 16,
        "+" | "-" => 17,
        "*" | "/" => 18,
        _ => return None,
    })
}
struct Parser {
    tokens: Vec<String>,
    at: usize,
    guard_binding: Option<String>,
    targets: Vec<TypeSyntax>,
    named_signature: bool,
    elided_borrow_result: bool,
    in_constructor: bool,
}
impl Parser {
    fn new(source: &str) -> Result<Self, String> {
        Ok(Self {
            tokens: lex(source)?,
            at: 0,
            guard_binding: None,
            targets: Vec::new(),
            named_signature: false,
            elided_borrow_result: false,
            in_constructor: false,
        })
    }
    fn peek(&self) -> &str {
        &self.tokens[self.at]
    }
    fn eat(&mut self, token: &str) -> bool {
        if token == ">" && matches!(self.peek(), ">>" | ">>>") {
            self.tokens[self.at].remove(0);
            return true;
        }
        if self.peek() == token {
            self.at += 1;
            true
        } else {
            false
        }
    }
    /// `susp`, `suspends`, or `async` directly before `fnc`: one effect.
    fn eat_suspends(&mut self) -> bool {
        self.eat("susp")
            || self.eat("suspends")
            || self.peek() == "async"
                && self.tokens.get(self.at + 1).is_some_and(|t| t == "fnc")
                && self.eat("async")
    }
    fn need(&mut self, token: &str) -> Result<(), String> {
        if self.eat(token) {
            Ok(())
        } else {
            Err(error(format!(
                "expected {token}, found {} (token {})",
                self.peek(),
                self.at
            )))
        }
    }
    fn name(&mut self) -> Result<String, String> {
        let value = self.peek();
        if !value
            .as_bytes()
            .first()
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
            || !value
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_')
            || matches!(
                value,
                "define"
                    | "module"
                    | "class"
                    | "actor"
                    | "as"
                    | "end"
                    | "pub"
                    | "fnc"
                    | "routine"
                    | "return"
                    | "if"
                    | "do"
                    | "guard"
                    | "else"
                    | "elif"
                    | "fi"
                    | "let"
                    | "val"
                    | "final"
                    | "new"
                    | "mut"
                    | "true"
                    | "false"
                    | "is"
                    | "eq"
                    | "neq"
                    | "constructor"
            )
        {
            return Err(error(format!("expected identifier, found {value}")));
        }
        let result = value.to_owned();
        self.at += 1;
        Ok(result)
    }
    fn path(&mut self) -> Result<Vec<String>, String> {
        let mut name = vec![self.name()?];
        while self.eat(".") {
            if name.len() == 8 {
                return Err(error("qualified name limit"));
            }
            name.push(self.name()?);
        }
        Ok(name)
    }
    fn ty(&mut self, depth: usize) -> Result<TypeSyntax, String> {
        let first = self.single_ty(depth)?;
        if let ([name], [message]) = (first.name.as_slice(), first.args.as_slice())
            && matches!(name.as_str(), "ActorTargets" | "ActorTargetsBuilder")
        {
            self.targets.push(message.clone());
        }
        if !self.eat("|") {
            return Ok(first);
        }
        let mut members = vec![first];
        loop {
            members.push(self.single_ty(depth + 1)?);
            if members.len() > 16 {
                return Err(error("type union limit"));
            }
            if !self.eat("|") {
                break;
            }
        }
        Ok(TypeSyntax {
            name: vec!["$union".into()],
            args: members,
            lifetime: None,
        })
    }
    fn single_ty(&mut self, depth: usize) -> Result<TypeSyntax, String> {
        if depth > MAX_DEPTH {
            return Err(error("type nesting limit"));
        }
        if self.eat("(") {
            let mut elements = vec![self.ty(depth + 1)?];
            while self.eat(",") {
                if elements.len() == MAX_FIELDS {
                    return Err(error("tuple type arity limit"));
                }
                elements.push(self.ty(depth + 1)?);
            }
            self.need(")")?;
            if elements.len() < 2 {
                return Err(error(
                    "tuple type needs at least two elements in this profile",
                ));
            }
            return Ok(TypeSyntax {
                name: vec!["$product".into()],
                args: elements,
                lifetime: None,
            });
        }
        let name = self.path()?;
        if name.as_slice() == ["Borrow"] {
            if !self.named_signature && !(self.elided_borrow_result && depth == 0) {
                return Err(error(
                    "E_LIFETIME: Borrow requires a checked signature or an eligible elided result",
                ));
            }
            self.need("<")
                .map_err(|_| error("E_LIFETIME: Borrow requires a nominal target"))?;
            let target = self.ty(depth + 1)?;
            if !self.named_signature {
                self.need(">")
                    .map_err(|_| error("E_LIFETIME: elided Borrow requires exactly one target"))?;
                return Ok(TypeSyntax {
                    name,
                    args: vec![target],
                    lifetime: None,
                });
            }
            self.need(",")
                .map_err(|_| error("E_LIFETIME: Borrow requires lt=name"))?;
            self.need("lt").map_err(|_| {
                error("E_SYNTAX: E_LIFETIME: lifetime arguments must be named lt=name")
            })?;
            self.need("=")
                .map_err(|_| error("E_LIFETIME: expected lt=name"))?;
            let lifetime = self.name()?;
            self.need(">").map_err(|_| {
                error("E_LIFETIME: Borrow requires one target and one named lifetime")
            })?;
            return Ok(TypeSyntax {
                name,
                args: vec![target],
                lifetime: Some(lifetime),
            });
        }
        let mut args = Vec::new();
        if self.eat("<") {
            loop {
                if args.len() == 4 {
                    return Err(error("type argument limit"));
                }
                args.push(self.ty(depth + 1)?);
                if !self.eat(",") {
                    break;
                }
            }
            self.need(">")?;
        }
        Ok(TypeSyntax {
            name,
            args,
            lifetime: None,
        })
    }
    fn parameters(&mut self, method: bool) -> Result<(Vec<Parameter>, bool), String> {
        self.need("(")?;
        let mut receiver_mut = false;
        let explicit_self = method
            && (self.peek() == "self"
                || (self.peek() == "mut"
                    && self
                        .tokens
                        .get(self.at + 1)
                        .is_some_and(|token| token == "self")));
        if explicit_self {
            receiver_mut = self.eat("mut");
            self.need("self")?;
            if self.eat(")") {
                let params = if self.peek() == "(" {
                    self.parameters(false)?.0
                } else {
                    Vec::new()
                };
                return Ok((params, receiver_mut));
            }
            self.need(",")?;
        }
        let mut params = Vec::new();
        if self.peek() != ")" {
            loop {
                let loan = if self.eat("borrow!") {
                    if self.eat("mut") {
                        Loan::BorrowMut
                    } else {
                        Loan::Borrow
                    }
                } else if self.eat("mut") {
                    Loan::BorrowMut
                } else if self.eat("take!") {
                    Loan::Take
                } else {
                    Loan::Default
                };
                let ty = self.ty(0)?;
                if self.eat("mut") && loan != Loan::Take {
                    return Err(error("post-type mut requires explicit owned formal"));
                }
                let name = self.name()?;
                params.push(Parameter { name, ty, loan });
                if params.len() > MAX_FIELDS {
                    return Err(error("parameter limit"));
                }
                if !self.eat(",") {
                    break;
                }
            }
        }
        self.need(")")?;
        Ok((params, receiver_mut))
    }
    fn arguments(&mut self, depth: usize) -> Result<Vec<Expr>, String> {
        self.need("(")?;
        let mut args = Vec::new();
        if self.peek() != ")" {
            loop {
                if self
                    .tokens
                    .get(self.at + 1)
                    .is_some_and(|token| token == ":" || token == "=")
                {
                    let name = self.name()?;
                    if !self.eat(":") {
                        self.need("=")?;
                    }
                    args.push(Expr::NamedArg(name, Box::new(self.expr(0, depth + 1)?)));
                } else {
                    args.push(self.expr(0, depth + 1)?);
                }
                let actual = match args.last().expect("parsed argument") {
                    Expr::NamedArg(_, value) => value.as_ref(),
                    other => other,
                };
                if matches!(actual, Expr::Prefix(op, _) if op == "mut") {
                    return Err(error(
                        "E_CALLSITE_MUT_REQUIRES_BORROW: use borrow! for a mutable formal",
                    ));
                }
                if args.len() > MAX_ARGUMENTS {
                    return Err(error("argument limit"));
                }
                if !self.eat(",") {
                    break;
                }
            }
        }
        self.need(")")?;
        Ok(args)
    }
    fn expr(&mut self, precedence: u8, depth: usize) -> Result<Expr, String> {
        if depth > MAX_DEPTH {
            return Err(error("expression nesting limit"));
        }
        let mut value = if self.peek() == "self"
            && self
                .tokens
                .get(self.at + 1)
                .is_some_and(|token| token == ".")
            && self
                .tokens
                .get(self.at + 2)
                .is_some_and(|token| token == "handle_state")
        {
            self.at += 3;
            self.need("(")?;
            self.need("critical")?;
            self.need("-")?;
            let write = if self.eat("write") {
                true
            } else {
                self.need("read")?;
                false
            };
            self.need("|")?;
            let binding = self.name()?;
            self.need("|")?;
            self.need("->")?;
            let (body, result) = if self.eat("{") {
                let enclosing = self.guard_binding.replace(binding.clone());
                let mut body = self.statements(&["}"], depth + 1)?;
                self.guard_binding = enclosing;
                self.need("}")?;
                let result = match body.last() {
                    Some(Stmt::Return(_)) => match body.pop().unwrap() {
                        Stmt::Return(value) => value.map(Box::new),
                        _ => unreachable!(),
                    },
                    _ => None,
                };
                (body, result)
            } else {
                (Vec::new(), Some(Box::new(self.expr(0, depth + 1)?)))
            };
            self.need(")")?;
            Expr::StateGuard(write, binding, body, result)
        } else if self.peek() == "sleep"
            && self
                .tokens
                .get(self.at + 1)
                .is_some_and(|token| token == "(")
        {
            self.at += 2;
            let magnitude: i64 = crate::frontend::integer_digits(self.peek())?
                .parse()
                .map_err(|_| error("timer duration"))?;
            self.at += 1;
            let scale = match self.peek() {
                "ns" => 1,
                "us" => 1000,
                "ms" => 1000000,
                "s" => 1000000000,
                _ => return Err(error("timer requires an explicit duration unit")),
            };
            self.at += 1;
            self.need(")")?;
            let duration = magnitude
                .checked_mul(scale)
                .ok_or_else(|| error("timer overflow"))?;
            if !(0..=30_000_000_000).contains(&duration) {
                return Err(error("timer duration exceeds native bound"));
            }
            Expr::Sleep(duration)
        } else if self.peek() == "|"
            || (self.peek() == "susp"
                && self
                    .tokens
                    .get(self.at + 1)
                    .is_some_and(|token| token == "|"))
        {
            let asynchronous = self.eat("susp");
            self.need("|")?;
            let name = self.name()?;
            self.need("|")?;
            self.need("->")?;
            let body = if self.eat("{") {
                self.need("return")?;
                let body = self.expr(0, depth + 1)?;
                self.need(";")?;
                self.need("}")?;
                body
            } else {
                self.expr(0, depth + 1)?
            };
            Expr::Lambda(name, asynchronous, Box::new(body))
        } else if self.eat("#") {
            Expr::Symbol(self.name()?)
        } else if self.peek() == "await"
            && self
                .tokens
                .get(self.at + 1)
                .is_some_and(|token| token == "select")
        {
            self.at += 2;
            if self.eat("<") {
                let result = self.ty(0)?;
                self.need(">")?;
                self.eat("fair");
                let terminator = if self.eat("{") {
                    "}"
                } else {
                    self.need("over")?;
                    "end"
                };
                let mut arms = Vec::new();
                while self.peek() != terminator {
                    self.need("when")?;
                    let future = self.eat("await");
                    if !future {
                        self.need("readch")?;
                    }
                    let endpoint = self.expr(0, depth + 1)?;
                    self.need(":")?;
                    self.eat("val");
                    let saved = self.at;
                    let candidate = self.ty(0)?;
                    let (annotation, binding) = if self.peek() == "->" {
                        self.at = saved;
                        (None, self.name()?)
                    } else {
                        (Some(candidate), self.name()?)
                    };
                    self.need("->")?;
                    let arm = self.expr(0, depth + 1)?;
                    arms.push(SelectArmSyntax {
                        future,
                        endpoint,
                        annotation,
                        binding,
                        arm,
                    });
                    if arms.len() > 32 {
                        return Err(error("select arm limit"));
                    }
                    self.eat(",");
                }
                self.need(terminator)?;
                if arms.is_empty() {
                    return Err(error("empty static select"));
                }
                Expr::SelectStatic(result, arms)
            } else {
                self.eat("fair");
                self.need("from")?;
                Expr::SelectPlan(Box::new(self.expr(8, depth + 1)?))
            }
        } else if self.eat("[") {
            let mut values = Vec::new();
            if !self.eat("]") {
                loop {
                    values.push(self.expr(0, depth + 1)?);
                    if values.len() > MAX_ARGUMENTS {
                        return Err(error("list element limit"));
                    }
                    if !self.eat(",") {
                        break;
                    }
                }
                self.need("]")?;
            }
            Expr::List(values)
        } else if self.eat("(") {
            let result = self.expr(0, depth + 1)?;
            self.need(")")?;
            result
        } else if self.peek() == "Channel"
            && self
                .tokens
                .get(self.at + 1)
                .is_some_and(|token| token == "<")
        {
            let channel = self.ty(0)?;
            self.need(".")?;
            self.need("bounded")?;
            let mut args = self.arguments(depth + 1)?;
            if args.len() != 1 {
                return Err(error("Channel.bounded arity"));
            }
            Expr::ChannelNew(channel, Box::new(args.pop().unwrap()))
        } else if self.target_type_name() {
            Expr::Type(self.ty(0)?)
        } else if self.eat("task") {
            self.need("<")?;
            let result = self.ty(0)?;
            self.need(">")?;
            self.need("{")?;
            let body = self.statements(&["}"], depth + 1)?;
            self.need("}")?;
            Expr::Task(result, body)
        } else if self.eat("try") {
            if self.eat("writech") {
                let channel = self.expr(0, depth + 1)?;
                self.need(",")?;
                let value = self.expr(0, depth + 1)?;
                Expr::TryChannelWrite(Box::new(channel), Box::new(value))
            } else {
                self.need("readch")?;
                Expr::Prefix("try readch".into(), Box::new(self.expr(8, depth + 1)?))
            }
        } else if self.eat("spawn") {
            let actor = self.ty(0)?;
            let args = self.arguments(depth + 1)?;
            let mut selection = SupervisorSelection::InheritedLegacy;
            let mut mailbox_capacity = None;
            if self.eat("under") {
                self.need("workers").map_err(|_| {
                    error("E_SUPERVISOR_SELECTION: only the trusted workers supervisor is admitted")
                })?;
                selection = SupervisorSelection::Workers;
            }
            if self.eat("with") {
                self.need("{")?;
                let mut options = false;
                while !self.eat("}") {
                    options = true;
                    if self.eat("supervisor") {
                        if selection != SupervisorSelection::InheritedLegacy {
                            return Err(error(
                                "E_SUPERVISOR_SELECTION: duplicate supervisor selection",
                            ));
                        }
                        self.need("=")?;
                        self.need("workers").map_err(|_| error("E_SUPERVISOR_SELECTION: only the trusted workers supervisor is admitted"))?;
                        self.need(";")?;
                        selection = SupervisorSelection::Workers;
                    } else if self.eat("resources") {
                        if mailbox_capacity.is_some() {
                            return Err(error("duplicate actor resources"));
                        }
                        self.need("{")?;
                        self.need("mailbox_capacity")?;
                        self.need("=")?;
                        let capacity = self.expr(0, depth + 1)?;
                        self.need(";")?;
                        self.need("}")?;
                        let Expr::Int(capacity) = capacity else {
                            return Err(error(
                                "mailbox capacity must be a positive static integer",
                            ));
                        };
                        if !(1..=1024).contains(&capacity) {
                            return Err(error("mailbox capacity bound"));
                        }
                        mailbox_capacity = Some(capacity);
                    } else {
                        return Err(error("E_SUPERVISOR_SELECTION: unsupported spawn option"));
                    }
                }
                if !options {
                    return Err(error("empty spawn options"));
                }
            }
            match std::env::var("ATTO_REQUIRE_EXPLICIT_SUPERVISOR") {
                Ok(value) if value == "1" && selection == SupervisorSelection::InheritedLegacy => {
                    return Err(error(
                        "E_SUPERVISOR_REQUIRED: select the owning supervisor explicitly",
                    ));
                }
                Ok(value) if value == "0" || value == "1" => {}
                Err(std::env::VarError::NotPresent) => {}
                _ => {
                    return Err(error(
                        "E_SPAWN_POLICY: invalid ATTO_REQUIRE_EXPLICIT_SUPERVISOR",
                    ));
                }
            }
            Expr::Spawn(actor, args, mailbox_capacity, selection)
        } else if self.peek() == "Stream"
            && self.tokens.get(self.at + 1).is_some_and(|v| v == ".")
            && self
                .tokens
                .get(self.at + 2)
                .is_some_and(|v| v == "buffered")
        {
            self.at += 3;
            self.need("<")?;
            let ty = self.ty(0)?;
            self.need(">")?;
            let mut args = self.arguments(depth + 1)?;
            if args.len() != 1 {
                return Err(error("Stream.buffered capacity arity"));
            }
            Expr::PipeBuffer(ty, Box::new(args.pop().unwrap()))
        } else if self.peek() == "match" {
            self.value_match(depth)?
        } else if self.eat("new") {
            let ty = self.ty(0)?;
            Expr::New(ty, self.arguments(depth + 1)?)
        } else if matches!(
            self.peek(),
            "!" | "not"
                | "-"
                | "~"
                | "share!"
                | "take!"
                | "copy!"
                | "copy!!"
                | "borrow!"
                | "mut"
                | "await"
                | "readch"
                | "stop!"
                | "trap!"
        ) {
            let mut op = self.peek().to_owned();
            self.at += 1;
            if op == "borrow!" && self.eat("mut") {
                op = "borrow! mut".into();
            }
            Expr::Prefix(op, Box::new(self.expr(OPERAND, depth + 1)?))
        } else if self.eat("true") {
            Expr::Bool(true)
        } else if self.eat("false") {
            Expr::Bool(false)
        } else if self.peek().starts_with(['"', '\'']) {
            let text = crate::frontend::quoted_source::decode_ordinary(self.peek())?;
            self.at += 1;
            Expr::Text(text)
        } else if self
            .peek()
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_digit)
        {
            let text = crate::frontend::integer_digits(self.peek())?;
            let value = text.parse().map_err(|_| error("integer literal"))?;
            self.at += 1;
            Expr::Int(value)
        } else {
            Expr::Name(self.name()?)
        };
        let mut chain = 0;
        loop {
            chain += 1;
            if chain > MAX_DEPTH {
                return Err(error("expression chain limit"));
            }
            if self.eat(".") {
                let member = if self.eat("end") {
                    "end".into()
                } else {
                    self.name()?
                };
                value = Expr::Member(Box::new(value), member);
                continue;
            }
            if self.eat("[") {
                let index = self.expr(0, depth + 1)?;
                self.need("]")?;
                value = Expr::Index(Box::new(value), Box::new(index));
                continue;
            }
            if self.peek() == "(" {
                value = Expr::Call(Box::new(value), self.arguments(depth + 1)?);
                continue;
            }
            value = match self.variant_fields(value, depth)? {
                Ok(variant) => {
                    value = variant;
                    continue;
                }
                Err(value) => value,
            };
            // `value?` ends an operand; `test ? a : b` goes on with one.
            if self.peek() == "?"
                && self.tokens.get(self.at + 1).is_some_and(|next| {
                    matches!(
                        next.as_str(),
                        ";" | ","
                            | ")"
                            | "]"
                            | "}"
                            | "."
                            | "?"
                            | "over"
                            | "end"
                            | "do"
                            | "+"
                            | "*"
                            | "/"
                            | "=="
                            | "!="
                            | "<"
                            | ">"
                            | "<="
                            | ">="
                            | "&&"
                            | "||"
                            | "and"
                            | "or"
                            | "eq"
                            | "neq"
                    )
                })
            {
                self.at += 1;
                value = Expr::Early(Box::new(value));
                continue;
            }
            if precedence == 0 && self.eat("?") {
                let yes = self.expr(0, depth + 1)?;
                self.need(":")?;
                let no = self.expr(0, depth + 1)?;
                value = Expr::Choose(Box::new(value), Box::new(yes), Box::new(no));
                continue;
            }
            let Some(level) = binary_rank(self.peek()) else {
                break;
            };
            if precedence == OPERAND || level < precedence {
                break;
            }
            let op = self.peek().to_owned();
            self.at += 1;
            let rhs = self.expr(level + 1, depth + 1)?;
            value = Expr::Binary(op, Box::new(value), Box::new(rhs));
        }
        Ok(value)
    }
    /// `do`, or `; do`. A semicolon can only be followed by `do`.
    fn block_do(&mut self) -> Result<bool, String> {
        if self.eat(";") {
            self.need("do")?;
            return Ok(true);
        }
        Ok(self.eat("do"))
    }
    /// The body of a `for`: `do … done` or `{ … }`.
    fn loop_body(&mut self, depth: usize) -> Result<Vec<Stmt>, String> {
        let end = if self.eat("do") {
            "done"
        } else {
            self.need("{")?;
            "}"
        };
        let body = self.statements(&[end], depth + 1)?;
        self.need(end)?;
        Ok(body)
    }
    fn branch(&mut self, depth: usize) -> Result<Stmt, String> {
        let condition = self.expr(0, 0)?;
        if self.block_do()? {
            let yes = self.statements(&["elif", "else", "fi"], depth + 1)?;
            let no = if self.eat("elif") {
                vec![self.branch(depth + 1)?]
            } else if self.eat("else") {
                let no = self.statements(&["fi"], depth + 1)?;
                self.need("fi")?;
                no
            } else {
                self.need("fi")?;
                Vec::new()
            };
            Ok(Stmt::If(condition, yes, no))
        } else {
            self.need("{")?;
            let yes = self.statements(&["}"], depth + 1)?;
            self.need("}")?;
            let no = if self.eat("else") {
                self.need("{")?;
                let no = self.statements(&["}"], depth + 1)?;
                self.need("}")?;
                no
            } else {
                Vec::new()
            };
            Ok(Stmt::If(condition, yes, no))
        }
    }
    /// `guard test, test { ... }` or `guard test, test else ... end`: an `if` on the
    /// failed tests whose block leaves on every path (atto-spec 29).
    fn guard_statement(&mut self, depth: usize) -> Result<Stmt, String> {
        let mut test = self.expr(0, 0)?;
        while self.eat(",") {
            test = Expr::Binary("&&".into(), Box::new(test), Box::new(self.expr(0, 0)?));
        }
        let end = if self.eat("else") {
            "end"
        } else {
            self.need("{")?;
            "}"
        };
        let failure = self.statements(&[end], depth + 1)?;
        self.need(end)?;
        if !leaves_guard(&failure) || failure.iter().any(fails) {
            return Err(error(
                "E_GUARD: every path of a guard failure block must end with return, or with break or continue for a loop around the guard",
            ));
        }
        Ok(Stmt::If(
            Expr::Prefix("!".into(), Box::new(test)),
            failure,
            Vec::new(),
        ))
    }
    fn binding_decl(&mut self) -> Result<Stmt, String> {
        let flavor = if self.eat("let") {
            if self.eat("mut") {
                BindingFlavor::RebindMut
            } else {
                BindingFlavor::Rebind
            }
        } else if self.eat("val") {
            if self.eat("mut") {
                eprintln!("warning[redundant_mut]: val mut has the same ownership policy as val");
            }
            BindingFlavor::MutableValue
        } else {
            self.need("const")?;
            if self.eat("mut") {
                BindingFlavor::MutableValue
            } else {
                BindingFlavor::Read
            }
        };
        if self.eat("(") {
            let mut names = vec![self.name()?];
            while self.eat(",") {
                names.push(self.name()?);
            }
            self.need(")")?;
            self.need("=")?;
            return Ok(Stmt::TupleLet(names, self.expr(0, 0)?, flavor));
        }
        let annotation = self.tokens.get(self.at + 1).map(String::as_str);
        let (name, ty) = match annotation {
            Some("=") => (self.name()?, None),
            Some(":") => {
                let name = self.name()?;
                self.need(":")?;
                (name, Some(self.ty(0)?))
            }
            _ => {
                let ty = self.ty(0)?;
                (self.name()?, Some(ty))
            }
        };
        self.need("=")?;
        let value = self.expr(0, 0)?;
        Ok(Stmt::Let(name, ty, value, flavor))
    }
    fn set_statement(&mut self) -> Result<Stmt, String> {
        // `x = e` and `x++` mean `set x <- e` and `set x++`.
        let arrow = self.eat("set");
        let target = self.expr(OPERAND, 0)?;
        let value = if self.eat("++") {
            Expr::Binary("+".into(), Box::new(target.clone()), Box::new(Expr::Int(1)))
        } else {
            self.need(if arrow { "<-" } else { "=" })?;
            self.expr(0, 0)?
        };
        Ok(Stmt::Set(target, value))
    }
    fn for_statement(&mut self, depth: usize) -> Result<Stmt, String> {
        self.need("(")?;
        if self.peek() == "const"
            && self
                .tokens
                .get(self.at + 2)
                .is_some_and(|token| token == "of")
        {
            self.need("const")?;
            let name = self.name()?;
            self.need("of")?;
            let array = self.expr(0, 0)?;
            self.need(")")?;
            return Ok(Stmt::ForEach(name, array, self.loop_body(depth)?));
        }
        let init = self.binding_decl()?;
        self.need(";")?;
        let condition = self.expr(0, 0)?;
        self.need(";")?;
        let step = self.set_statement()?;
        self.need(")")?;
        let body = self.loop_body(depth)?;
        Ok(Stmt::For(Box::new(init), condition, Box::new(step), body))
    }
    fn statements(&mut self, terminators: &[&str], depth: usize) -> Result<Vec<Stmt>, String> {
        if depth > MAX_DEPTH {
            return Err(error("statement nesting limit"));
        }
        let mut body = Vec::new();
        while !terminators.contains(&self.peek()) {
            if body.len() == MAX_LOCALS {
                return Err(error("statement limit"));
            }
            let statement = if matches!(self.peek(), "val" | "const" | "let") {
                let stmt = self.binding_decl()?;
                self.need(";")?;
                stmt
            } else if let Some(assignment) = self.guard_assignment()? {
                assignment
            } else if self.peek() == "self"
                && self
                    .tokens
                    .get(self.at + 1)
                    .is_some_and(|token| token == ".")
                && self
                    .tokens
                    .get(self.at + 3)
                    .is_some_and(|token| token == "=")
            {
                self.need("self")?;
                self.need(".")?;
                let field = self.name()?;
                self.need("=")?;
                let value = self.expr(0, 0)?;
                self.need(";")?;
                // Only a constructor initializes. Elsewhere this is an ordinary
                // write, with the ownership and actor state rules of `set`.
                if self.in_constructor {
                    Stmt::InitField(field, value)
                } else {
                    let place = Expr::Member(Box::new(Expr::Name("self".into())), field);
                    Stmt::Set(place, value)
                }
            } else if self.peek() == "set"
                || (self
                    .tokens
                    .get(self.at + 1)
                    .is_some_and(|token| token == "=" || token == "++")
                    && !self
                        .peek()
                        .starts_with(|c: char| !c.is_alphabetic() && c != '_'))
            {
                let stmt = self.set_statement()?;
                self.need(";")?;
                stmt
            } else if self.eat("for") {
                self.for_statement(depth)?
            } else if self.eat("while") {
                let condition = self.expr(0, 0)?;
                if !self.block_do()? {
                    self.need("do")?;
                }
                let body = self.statements(&["done"], depth + 1)?;
                self.need("done")?;
                let mut loop_body = vec![Stmt::If(
                    Expr::Prefix("!".into(), Box::new(condition)),
                    vec![Stmt::Break],
                    Vec::new(),
                )];
                loop_body.extend(body);
                Stmt::Loop(loop_body)
            } else if self.eat("loop") {
                self.need("{")?;
                let body = self.statements(&["}"], depth + 1)?;
                self.need("}")?;
                Stmt::Loop(body)
            } else if self.eat("break") {
                self.need(";")?;
                Stmt::Break
            } else if self.eat("continue") {
                self.need(";")?;
                Stmt::Continue
            } else if self.eat("throw!") {
                let value = self.expr(0, 0)?;
                self.need(";")?;
                Stmt::Throw(value)
            } else if self.eat("writech") {
                let channel = self.expr(0, 0)?;
                self.need(",")?;
                let value = self.expr(0, 0)?;
                self.need(";")?;
                Stmt::WriteChannel(channel, value)
            } else if self.eat("do") {
                if self.peek() == "task" {
                    let task = self.expr(0, depth + 1)?;
                    self.need(";")?;
                    body.push(Stmt::Eval(task));
                    continue;
                }
                self.need("match")?;
                self.match_statement(depth)?
            } else if self.peek() == "match" {
                self.at += 1;
                self.match_statement(depth)?
            } else if self.eat("try") {
                self.need("{")?;
                let body = self.statements(&["}"], depth + 1)?;
                self.need("}")?;
                self.need("catch")?;
                self.need("(")?;
                let failure = self.name()?;
                self.need(")")?;
                self.need("{")?;
                let catch = self.statements(&["}"], depth + 1)?;
                self.need("}")?;
                Stmt::Try(body, failure, catch)
            } else if self.eat("rt") {
                self.need("cooperate")?;
                self.need(";")?;
                Stmt::Cooperate
            } else if self.eat("panic") || self.eat("panic!") {
                let failure = self.expr(0, 0)?;
                self.need(";")?;
                Stmt::Panic(failure)
            } else if self.eat("return") || self.eat("^") {
                let void = self.eat("void");
                let value = if void || self.peek() == ";" {
                    None
                } else {
                    Some(self.expr(0, 0)?)
                };
                // `return match ... end` is closed by its own `end`.
                if !self.eat(";")
                    && !matches!(value, Some(Expr::Match(..)))
                    && !(void && terminators.contains(&self.peek()))
                {
                    self.need(";")?;
                }
                Stmt::Return(value)
            } else if self.eat("if") {
                self.branch(depth)?
            } else if self.eat("guard") {
                self.guard_statement(depth)?
            } else {
                let expr = self.expr(0, 0)?;
                self.need(";")?;
                Stmt::Eval(expr)
            };
            body.push(statement);
        }
        Ok(body)
    }
    /// The arms of a channel write outcome or a `Result`.
    fn outcome_arms(
        &mut self,
        depth: usize,
    ) -> Result<Vec<(i64, Option<String>, Vec<Stmt>)>, String> {
        let result_arms = self
            .tokens
            .get(self.at + 1)
            .is_some_and(|v| v == "Ok" || v == "Err");
        let mut arms = Vec::new();
        while !self.eat("end") {
            self.need("on")?;
            let tag = match self.peek() {
                "Accepted" => 1,
                "Full" => 2,
                "Closed" => 3,
                "Ok" if result_arms => mail::RESULT_OK,
                "Err" if result_arms => mail::RESULT_ERR,
                _ => return Err(error("unknown immediate write outcome arm")),
            };
            self.at += 1;
            let binding = if tag != 1 {
                self.need("(")?;
                let name = self.name()?;
                self.need(")")?;
                Some(name)
            } else {
                None
            };
            self.need("->")?;
            self.need("{")?;
            let body = self.statements(&["}"], depth + 1)?;
            self.need("}")?;
            self.eat(",");
            arms.push((tag, binding, body));
            if arms.len() > 3 {
                return Err(error("immediate write match arm count"));
            }
        }
        self.eat(";");
        Ok(arms)
    }
    /// A statement match, after the word `match`.
    fn match_statement(&mut self, depth: usize) -> Result<Stmt, String> {
        if self.eat("<") {
            self.need("void")?;
            self.need(">")?;
        }
        let target = self.expr(0, 0)?;
        self.need("over")?;
        // Channel receipts and typed mail both have an `on` introducer.
        // Only the type pattern narrows a borrowed message payload.
        if self.peek() == "on" && !self.tokens.get(self.at + 1).is_some_and(|v| v == "is") {
            let start = self.at;
            return match self.outcome_arms(depth) {
                Ok(arms) => Ok(Stmt::TryWriteMatch(target, arms)),
                // An enum may reuse an outcome name for one of its variants.
                Err(failure) => {
                    let outcome = matches!(
                        self.tokens.get(start + 1).map(String::as_str),
                        Some("Accepted" | "Full" | "Closed" | "Ok" | "Err")
                    );
                    self.at = start;
                    match self.enum_arms(depth) {
                        Ok(arms) => Ok(Stmt::EnumMatch(target, arms)),
                        Err(_) if outcome => Err(failure),
                        Err(other) => Err(other),
                    }
                }
            };
        }
        let mut arms = Vec::new();
        while !self.eat("end") {
            let explicit = self.eat("on");
            self.need("is")?;
            let ty = self.ty(0)?;
            self.need("as")?;
            if explicit {
                self.need("val")?;
            }
            let name = self.name()?;
            self.need("->")?;
            self.need("{")?;
            let body = self.statements(&["}"], depth + 1)?;
            self.need("}")?;
            self.eat(",");
            arms.push((ty, name, body));
        }
        self.eat(";");
        Ok(Stmt::ActorMatch(target, arms))
    }
    fn function(
        &mut self,
        name: String,
        public: bool,
        method: bool,
        routine: bool,
    ) -> Result<RawFunction, String> {
        let mut lifetimes = Vec::new();
        let mut type_parameter = None;
        if self.eat("<") {
            if !matches!(self.peek(), "lt!" | "lifetime!") {
                let parameter = self
                    .name()
                    .map_err(|_| error("E_LIFETIME: invalid type parameter"))?;
                if matches!(parameter.as_str(), "lt" | "lifetime" | "static" | "Borrow") {
                    return Err(error("E_LIFETIME: reserved generic type parameter"));
                }
                self.need(",").map_err(|_| {
                    error("E_LIFETIME: generic borrow signature requires named lifetime binders")
                })?;
                type_parameter = Some(parameter);
            }
            loop {
                if !self.eat("lt!") && !self.eat("lifetime!") {
                    return Err(error(
                        "E_LIFETIME: expected contiguous lt! or lifetime! declaration",
                    ));
                }
                let lifetime = self.name()?;
                if matches!(lifetime.as_str(), "static" | "lt" | "lifetime")
                    || lifetimes.contains(&lifetime)
                    || type_parameter.as_ref() == Some(&lifetime)
                    || lifetimes.len() == 2
                {
                    return Err(error(
                        "E_LIFETIME: reserved, duplicate or excessive lifetime declaration",
                    ));
                }
                lifetimes.push(lifetime);
                if !self.eat(",") {
                    break;
                }
            }
            self.need(">")?;
        }
        self.named_signature = !lifetimes.is_empty();
        let (params, receiver_mut) = self.parameters(method)?;
        if !self.eat(":") {
            self.need("->")?;
        }
        self.elided_borrow_result = lifetimes.is_empty();
        let result = self.ty(0)?;
        self.named_signature = false;
        self.elided_borrow_result = false;
        let body = if self.eat("{") {
            let body = self.statements(&["}"], 0)?;
            self.need("}")?;
            body
        } else {
            self.need("->")?;
            let value = self.expr(0, 0)?;
            self.need(";")?;
            vec![Stmt::Return(Some(value))]
        };
        Ok(RawFunction {
            name,
            type_parameter,
            lifetimes,
            public,
            receiver_mut,
            routine,
            suspends: false,
            static_method: false,
            params,
            result,
            body,
        })
    }
    fn class(&mut self, public: bool) -> Result<RawClass, String> {
        let name = self.name()?;
        let mut implements = Vec::new();
        if self.eat("implements") {
            loop {
                implements.push(self.ty(0)?);
                if !self.eat(",") {
                    break;
                }
            }
        }
        self.need("as")?;
        let mut fields = Vec::new();
        let mut methods = Vec::new();
        let mut constructor = None;
        while !self.eat("end") {
            let member_public = self.eat("pub");
            if !member_public {
                self.eat("private");
            }
            if matches!(self.peek(), "val" | "final" | "let") {
                let mutable = self.eat("let");
                let permits_mut = mutable || self.eat("val");
                if !permits_mut {
                    self.need("final")?;
                }
                let writable_ref = self.eat("mut");
                if writable_ref && !permits_mut {
                    return Err(error("final field cannot request mutable referent"));
                }
                let ty = self.ty(0)?;
                let field = self.name()?;
                let init = if self.eat("=") {
                    Some(self.expr(0, 0)?)
                } else {
                    None
                };
                self.need(";")?;
                if fields.len() == MAX_FIELDS {
                    return Err(error("class field limit"));
                }
                fields.push(RawField {
                    name: field,
                    ty,
                    public: member_public,
                    mutable,
                    writable_ref,
                    init,
                });
            } else if self.eat("constructor") {
                if constructor.is_some() {
                    return Err(error(
                        "multiple explicit constructors require overload lowering",
                    ));
                }
                let (params, _) = self.parameters(false)?;
                self.need("{")?;
                self.in_constructor = true;
                let body = self.statements(&["}"], 0)?;
                self.in_constructor = false;
                self.need("}")?;
                constructor = Some(RawConstructor {
                    public: member_public,
                    params,
                    body,
                });
            } else {
                let suspends = self.eat_suspends();
                let static_method = self.eat("static");
                if static_method {
                    self.need("fnc")?;
                } else {
                    self.eat("fnc");
                }
                let method = self.name()?;
                let mut function = self.function(method, member_public, !static_method, false)?;
                function.static_method = static_method;
                function.suspends = suspends;
                methods.push(function);
                if methods.len() >= MAX_FUNCTIONS {
                    return Err(error("method limit"));
                }
            }
        }
        Ok(RawClass {
            name,
            public,
            fields,
            methods,
            constructor,
            implements,
        })
    }
    fn interface(&mut self, public: bool) -> Result<RawInterface, String> {
        let name = self.name()?;
        self.need("as")?;
        let mut methods = Vec::new();
        while !self.eat("end") {
            self.eat("pub");
            let name = self.name()?;
            let (params, receiver_mut) = self.parameters(true)?;
            if !self.eat(":") {
                self.need("->")?;
            }
            let result = self.ty(0)?;
            self.need(";")?;
            methods.push(RawInterfaceMethod {
                name,
                receiver_mut,
                params,
                result,
            });
            if methods.len() >= MAX_FUNCTIONS {
                return Err(error("interface method budget"));
            }
        }
        Ok(RawInterface {
            name,
            public,
            methods,
        })
    }
    fn actor(&mut self, public: bool) -> Result<RawActor, String> {
        let isolated = self.eat("isolated");
        let serial = if isolated { false } else { self.eat("serial") };
        let unary = !isolated && !serial && self.eat("unary");
        let http_unary = unary && self.eat("http");
        if !isolated && !serial && !unary {
            self.eat("shared");
        }
        self.need("actor")?;
        let name = self.name()?;
        let mut one_way = None;
        let mut received = if self.eat("receives") {
            Some(self.ty(0)?)
        } else {
            None
        };
        let sent = if self.eat("sends") && !self.eat("never") {
            Some(self.ty(0)?)
        } else {
            None
        };
        // `receives T` without a reply names the mail of a general actor.
        if sent.is_none()
            && !unary
            && self.peek() == "as"
            && received
                .as_ref()
                .is_some_and(|ty| ty.name.as_slice() != ["String"])
        {
            one_way = received.take();
        }
        let emitted = if self.eat("emits") {
            Some(self.ty(0)?)
        } else {
            None
        };
        let pipe_contract = if let Some(output) = emitted {
            if !serial || unary || isolated || sent.is_some() {
                return Err(error(
                    "emitting stage requires serial receives/emits profile",
                ));
            }
            Some((
                received
                    .clone()
                    .ok_or_else(|| error("missing stage receive type"))?,
                output,
            ))
        } else {
            None
        };
        let contract = if pipe_contract.is_some() {
            None
        } else if http_unary {
            if received
                .as_ref()
                .is_none_or(|ty| ty.name.as_slice() != ["HttpRequest"] || !ty.args.is_empty())
                || sent
                    .as_ref()
                    .is_none_or(|ty| ty.name.as_slice() != ["HttpResponse"] || !ty.args.is_empty())
            {
                return Err(error("unary HTTP actor requires explicit HTTP contract"));
            }
            None
        } else if received
            .as_ref()
            .is_some_and(|ty| ty.name.as_slice() != ["String"] || !ty.args.is_empty())
            || unary
            || sent.is_some()
        {
            let (Some(request), Some(reply)) = (received, sent) else {
                return Err(error("generic actor requires nominal receives and sends"));
            };
            Some((request, reply))
        } else {
            None
        };
        self.need("as")?;
        let mut fields = Vec::new();
        let mut members = Vec::new();
        let (mut init, mut on_start, mut receive, mut retire) = (None, None, None, None);
        while !self.eat("end") {
            if self.peek() == "state" && self.tokens.get(self.at + 1).is_some_and(|t| t == "{") {
                self.at += 2;
                while !self.eat("}") {
                    let field = self.actor_field(false)?;
                    mail::add_actor_field(&mut fields, field)?;
                }
                continue;
            }
            if matches!(self.peek(), "let" | "val") {
                let field = self.actor_field(false)?;
                mail::add_actor_field(&mut fields, field)?;
                continue;
            }
            let private = self.eat("private");
            let suspends = self.eat_suspends();
            let hook = match self.peek() {
                hook @ ("receive" | "init" | "on_start" | "tear_down") => hook.to_owned(),
                _ => String::new(),
            };
            let name = if hook.is_empty() {
                if !private {
                    self.eat("private");
                }
                self.eat("fnc");
                self.name()?
            } else if private {
                return Err(error("actor hooks cannot be private"));
            } else {
                self.at += 1;
                format!("${hook}")
            };
            let (params, _) = self.parameters(false)?;
            let start = matches!(hook.as_str(), "init" | "on_start");
            let result = if self.eat(":") {
                self.ty(0)?
            } else if start {
                mail::void_type()
            } else {
                self.need("->")?;
                self.ty(0)?
            };
            let effects = self.actor_effects()?;
            self.need("{")?;
            let body = self.statements(&["}"], 0)?;
            self.need("}")?;
            let function = mail::actor_function(name, suspends, params, result, body);
            let slot = match hook.as_str() {
                "receive" => &mut receive,
                "init" => &mut init,
                "on_start" => &mut on_start,
                "tear_down" => &mut retire,
                _ => {
                    mail::add_actor_member(&mut members, function, effects)?;
                    continue;
                }
            };
            if slot.replace((function, effects)).is_some() {
                return Err(error(format!("E_DUPLICATE: duplicate actor {hook}")));
            }
        }
        let (receive, receive_effects) =
            receive.ok_or_else(|| error("actor requires a receive handler"))?;
        if let Some(declared) = one_way {
            let mail = receive.params.first().map(|param| &param.ty);
            if !mail.is_some_and(|ty| {
                ty.name.as_slice() == ["ActorMail"]
                    && format!("{:?}", ty.args) == format!("{:?}", [&declared])
            }) {
                return Err(error(
                    "E_TYPE: receive must take ActorMail of the declared type",
                ));
            }
        }
        let init_written = init.is_some();
        if init.is_none() {
            init = on_start.take();
        }
        Ok(RawActor {
            name,
            public,
            contract,
            pipe_contract,
            isolated,
            serial,
            unary,
            receive,
            fields,
            receive_effects,
            init,
            on_start,
            init_written,
            retire,
            members,
        })
    }
    fn actor_effects(&mut self) -> Result<(bool, bool), String> {
        let (mut read, mut write) = (false, false);
        if self.eat("using") {
            loop {
                self.need("state")?;
                self.need(".")?;
                if self.eat("read") {
                    if read {
                        return Err(error("duplicate state read effect"));
                    }
                    read = true;
                } else {
                    self.need("write")?;
                    if write {
                        return Err(error("duplicate state write effect"));
                    }
                    write = true;
                }
                if !self.eat(",") {
                    break;
                }
            }
        }
        Ok((read, write))
    }
    fn unit(mut self, module: bool, allow_library: bool) -> Result<RawUnit, String> {
        let unit = self.unit_body(module, allow_library)?;
        self.need("<eof>")?;
        Ok(unit)
    }
    fn at_module(&self) -> bool {
        let word = |offset| self.tokens.get(self.at + offset).map(String::as_str);
        word(0) == Some("define")
            && (word(1) == Some("module") || (word(1) == Some("pub") && word(2) == Some("module")))
    }
    fn unit_body(&mut self, module: bool, allow_library: bool) -> Result<RawUnit, String> {
        let namespace_header = if self.eat("use") {
            self.need("namespace")?;
            true
        } else {
            self.eat("namespace")
        };
        let namespace = if namespace_header {
            let value = self.path()?.join(".");
            self.need(";")?;
            Some(value)
        } else {
            None
        };
        let module = if module {
            if !self.at_module() {
                return Err(error(
                    "an imported module file must start with its module; import a file without one as a namespace",
                ));
            }
            self.need("define")?;
            let public = self.eat("pub");
            self.need("module")?;
            let name = self.name()?;
            self.need("as")?;
            Some((name, public))
        } else {
            None
        };
        let mut classes = Vec::new();
        let mut interfaces = Vec::new();
        let mut enums = Vec::new();
        let mut actors: Vec<RawActor> = Vec::new();
        let mut functions = Vec::new();
        // Parts declared outside their owner bind to it once the unit is read.
        let mut declared = Vec::new();
        let mut attached = Vec::new();
        let mut methods = Vec::new();
        let mut file_modules: Vec<RawUnit> = Vec::new();
        let terminator = if module.is_some() { "end" } else { "<eof>" };
        while self.peek() != terminator {
            if module.is_none() && self.at_module() {
                if file_modules.len() == MAX_FILE_MODULES {
                    return Err(error("file module limit"));
                }
                let outer = std::mem::take(&mut self.targets);
                file_modules.push(self.unit_body(true, false)?);
                self.targets = outer;
                continue;
            }
            let mut public = self.eat("pub");
            if self.eat("declare") {
                self.need("actor")?;
                declared.push(self.name()?);
                self.need(";")?;
            } else if self.eat("mtd") {
                methods.push(self.outside_method(public)?);
            } else if self.eat("define") {
                public |= self.eat("pub");
                if self.eat("state") {
                    self.need("on")?;
                    self.need("actor")?;
                    let actor = self.name()?;
                    self.need("as")?;
                    self.need("{")?;
                    let mut fields = Vec::new();
                    while !self.eat("}") {
                        let field = self.actor_field(true)?;
                        mail::add_actor_field(&mut fields, field)?;
                    }
                    attached.push((actor, fields));
                } else if self.eat("enum") {
                    enums.push(self.enumeration(public)?);
                } else if self.eat("interface") {
                    interfaces.push(self.interface(public)?);
                } else if matches!(
                    self.peek(),
                    "actor" | "isolated" | "serial" | "unary" | "shared"
                ) {
                    actors.push(self.actor(public)?);
                } else {
                    self.need("class")?;
                    classes.push(self.class(public)?);
                }
            } else if self.eat("class") {
                classes.push(self.class(public)?);
            } else {
                let suspends = self.eat_suspends();
                let routine = !self.eat("fnc");
                if routine {
                    self.need("routine")?;
                }
                if routine && suspends {
                    return Err(error("routine cannot suspend"));
                }
                let name = self.name()?;
                let mut function = self.function(name, public, false, routine)?;
                function.suspends = suspends;
                functions.push(function);
            }
            if functions.len()
                + classes.len()
                + interfaces.len()
                + enums.len()
                + actors.len()
                + declared.len()
                + attached.len()
                + methods.len()
                > MAX_FUNCTIONS
            {
                return Err(error("declaration limit"));
            }
        }
        if module.is_some() {
            self.need("end")?;
        }
        for name in declared {
            if !actors.iter().any(|actor| actor.name == name) {
                return Err(error(format!("E_UNLINKED: actor {name} is never defined")));
            }
        }
        let unknown = |name: &str| error(format!("E_UNLINKED: unknown actor {name}"));
        for (name, fields) in attached {
            let actor = actors
                .iter_mut()
                .find(|actor| actor.name == name)
                .ok_or_else(|| unknown(&name))?;
            for field in fields {
                mail::add_actor_field(&mut actor.fields, field)?;
            }
        }
        for method in methods {
            if let Some(class) = classes.iter_mut().find(|class| class.name == method.owner) {
                method.add_to_class(class)?;
            } else if let Some(actor) = actors.iter_mut().find(|actor| actor.name == method.owner) {
                method.add_to_actor(actor)?;
            } else {
                return Err(error(format!(
                    "E_UNLINKED: unknown class or actor {}",
                    method.owner
                )));
            }
        }
        let uses_http = self
            .tokens
            .iter()
            .any(|token| matches!(token.as_str(), "http" | "HttpHandler" | "HttpRequest"));
        // A file holding one module and nothing else is that module's library.
        if allow_library
            && file_modules.len() == 1
            && classes.is_empty()
            && enums.is_empty()
            && interfaces.is_empty()
            && actors.is_empty()
            && functions.is_empty()
        {
            let mut library = file_modules.remove(0);
            library.namespace = namespace;
            return Ok(library);
        }
        Ok(RawUnit {
            uses_http,
            namespace,
            module,
            file_modules,
            classes,
            interfaces,
            actors,
            functions,
            enums,
            targets: std::mem::take(&mut self.targets),
            imports: HashMap::new(),
            provider: None,
        })
    }
}

#[derive(Default)]
struct ModuleGraph {
    units: Vec<RawUnit>,
    paths: HashMap<PathBuf, usize>,
    libraries: HashMap<String, usize>,
}
impl ModuleGraph {
    /// Adds the program's file and the modules declared in it. A file module
    /// sees the file's imports and the modules written before it.
    fn add_root(&mut self, mut root: RawUnit) -> usize {
        for mut module in std::mem::take(&mut root.file_modules) {
            module.imports = root.imports.clone();
            let name = module.module.as_ref().map(|(name, _)| name.clone());
            root.imports
                .extend(name.map(|name| (name, self.units.len())));
            self.units.push(module);
        }
        self.units.push(root);
        self.units.len() - 1
    }
    fn imported(&mut self, unit: &LinkedUnit) -> Result<usize, String> {
        if unit.kind == LinkedImportKind::Function {
            return Err(error("nominal module imports only"));
        }
        if unit.compiler_owned {
            if let Some(index) = self.libraries.get(&unit.exported_name).copied() {
                return Ok(index);
            }
            let mut parsed = Parser::new(&unit.source)?.unit(true, false)?;
            parsed.provider = match unit.exported_name.as_str() {
                "fs" => Some(cli::Provider::Fs),
                "http" => Some(cli::Provider::HttpClient),
                "sqlite" => Some(cli::Provider::Sqlite),
                "stream" => Some(cli::Provider::Stream),
                "rx" => Some(cli::Provider::Rx),
                "flow" => Some(cli::Provider::Flow),
                _ => None,
            };
            Self::validate_export(&parsed, unit)?;
            parsed.imports = self.imports(&unit.imports)?;
            let index = self.units.len();
            self.units.push(parsed);
            self.libraries.insert(unit.exported_name.clone(), index);
            return Ok(index);
        }
        let path = unit
            .source_identity
            .as_ref()
            .ok_or_else(|| error("missing resolved source identity"))?;
        if let Some(index) = self.paths.get(path).copied() {
            Self::validate_export(&self.units[index], unit)?;
            return Ok(index);
        }
        let module = unit.kind == LinkedImportKind::Module;
        let mut parsed = Parser::new(&unit.source)?.unit(module, false)?;
        Self::validate_export(&parsed, unit)?;
        parsed.imports = self.imports(&unit.imports)?;
        let index = self.units.len();
        self.units.push(parsed);
        self.paths.insert(path.clone(), index);
        Ok(index)
    }
    /// A namespace import binds one file, so no other file of the program may
    /// add to that file's namespace (atto-spec package-sources-and-authority-v1).
    fn check_whole_namespaces(&self, root: usize) -> Result<(), String> {
        for (index, unit) in self.units.iter().enumerate() {
            if index == root || unit.module.is_some() {
                continue;
            }
            if let Some(name) = &unit.namespace
                && self
                    .units
                    .iter()
                    .enumerate()
                    .any(|(other, unit)| other != index && unit.namespace.as_ref() == Some(name))
            {
                return Err(error(format!(
                    "E_NAMESPACE_PARTIAL: more than one file adds to namespace {name}"
                )));
            }
        }
        Ok(())
    }
    fn validate_export(parsed: &RawUnit, unit: &LinkedUnit) -> Result<(), String> {
        if unit.kind == LinkedImportKind::Namespace {
            if parsed.module.is_some() || !parsed.file_modules.is_empty() {
                return Err(error(
                    "a file that declares modules cannot be imported as a namespace yet",
                ));
            }
            // A file without a header has no name of its own.
            return match &parsed.namespace {
                Some(name) if *name != unit.exported_name => Err(error(format!(
                    "E_NAMESPACE: the file declares namespace {name}, not {}",
                    unit.exported_name
                ))),
                _ => Ok(()),
            };
        }
        if parsed.module.as_ref().is_none_or(|(name, public)| {
            name != &unit.exported_name || (!public && !unit.compiler_owned)
        }) {
            return Err(error("module is missing or private"));
        }
        if unit
            .expected_namespace
            .as_ref()
            .is_some_and(|expected| parsed.namespace.as_ref() != Some(expected))
        {
            return Err(error("package namespace mismatch"));
        }
        Ok(())
    }
    fn imports(&mut self, imports: &[LinkedUnit]) -> Result<HashMap<String, usize>, String> {
        let mut bindings = HashMap::new();
        for unit in imports {
            let index = self.imported(unit)?;
            if bindings.insert(unit.local_name.clone(), index).is_some() {
                return Err(error("duplicate module binding"));
            }
        }
        Ok(bindings)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Ty {
    Int,
    Bool,
    Text,
    Bytes,
    NioListener,
    NioConnection,
    NioReader,
    NioWriter,
    NioPair,
    NioFuture(NioOp),
    Void,
    Class(usize),
    Interface(usize),
    Shared(usize),
    Array(usize),
    Product(usize),
    Option(usize),
    Result(usize),
    Future(usize),
    HttpExchange,
    HttpHandler,
    HttpServer,
    HttpRequest,
    HttpResponse,
    HttpClientResponse,
    HttpClientBody,
    ActorMailString,
    ActorMailHttpRequest,
    Error,
    IoError,
    DbError,
    TextTail,
    SqliteConnection,
    SqliteStatement,
    LineStream,
    SelectCase,
    SelectPlan,
    SelectResult,
    ActorRef(usize),
    GenericMail(usize),
    UnionMail(usize),
    Union(usize),
    SpawnFuture(usize),
    RequestFuture(usize),
    RequestFutureV2(usize),
    DoneFuture,
    TaskFuture(usize),
    TaskReady(usize),
    CallFuture(usize),
    Channel(usize),
    TryWrite(usize),
    StreamPlan(usize),
    FlowSource,
    FlowSubscription,
    StreamFuture(usize),
    StreamCloseFuture,
    StreamSinkFuture,
    PipePlan(usize),
    PipeGraph,
    PipeDoneFuture(usize),
    PipeEmitFuture,
    PipeError,
    RequestError,
    ReplyError,
    /// The mail of a general actor; only its members are values.
    MailToken,
    /// The accepted sequence of a send.
    SendAck,
    SendError,
    /// An enum without fields: its ordinal.
    Enum(usize),
    /// An enum with fields: an immutable record.
    Data(usize),
    /// The `as r` view of one matched variant.
    EnumCase(usize, usize),
    /// A reserved actor that has not been spawned.
    Slot(usize),
}
pub(crate) const ERROR_SCHEMA: i64 = 1 << 25;

impl Ty {
    pub(crate) fn persistent_array_element(self) -> bool {
        matches!(
            self,
            Self::Int | Self::Bool | Self::Bytes | Self::Channel(_)
        )
    }
    fn owner(self) -> bool {
        matches!(
            self,
            Self::Bytes
                | Self::NioListener
                | Self::NioConnection
                | Self::NioReader
                | Self::NioWriter
                | Self::NioPair
                | Self::NioFuture(_)
                | Self::Class(_)
                | Self::Interface(_)
                | Self::Shared(_)
                | Self::Array(_)
                | Self::Option(_)
                | Self::Result(_)
                | Self::Slot(_)
                | Self::Future(_)
                | Self::HttpExchange
                | Self::HttpHandler
                | Self::HttpServer
                | Self::HttpResponse
                | Self::HttpClientResponse
                | Self::HttpClientBody
                | Self::Error
                | Self::IoError
                | Self::DbError
                | Self::TextTail
                | Self::SqliteConnection
                | Self::SqliteStatement
                | Self::SelectPlan
                | Self::SelectResult
                | Self::SpawnFuture(_)
                | Self::RequestFuture(_)
                | Self::RequestFutureV2(_)
                | Self::DoneFuture
                | Self::TaskFuture(_)
                | Self::TaskReady(_)
                | Self::StreamPlan(_)
                | Self::FlowSource
                | Self::FlowSubscription
                | Self::StreamFuture(_)
                | Self::StreamCloseFuture
                | Self::StreamSinkFuture
                | Self::PipePlan(_)
                | Self::PipeGraph
                | Self::PipeDoneFuture(_)
                | Self::PipeEmitFuture
                | Self::PipeError
                | Self::CallFuture(_)
                | Self::TryWrite(_)
                | Self::RequestError
                | Self::ReplyError
                | Self::SendError
        )
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Access {
    Copy,
    Own,
    Read,
    Write,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Unary {
    Not,
    Negate,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Binary {
    Add,
    Sub,
    Mul,
    Div,
    /// Truncating remainder; the sign follows the dividend.
    Rem,
    /// Euclidean modulus; never negative.
    Mod,
    BitAnd,
    BitXor,
    ShiftLeft,
    LogicalShiftRight,
    ArithmeticShiftRight,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Concat,
    TextEq,
    TextNe,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProcessOp {
    UniqueId,
    MonotonicNs,
    UnixMs,
}
#[derive(Clone, Copy)]
pub(crate) struct FlatShape {
    pub(crate) schema: i64,
    pub(crate) fields: u64,
    pub(crate) text_mask: u64,
}
#[derive(Clone)]
pub(crate) enum Value {
    Int(i64),
    Text(String),
    Local(usize),
    Unary(Unary, Box<Value>),
    Binary(Binary, Box<Value>, Box<Value>),
    Choose(Box<Value>, Box<Value>, Box<Value>),
    New(usize, u64, Vec<Value>),
    Field(usize, usize, Box<Value>),
    TextField(usize, usize, Box<Value>),
    Call(usize, Vec<Value>),
    CallOrdered(usize, Vec<Value>, Vec<usize>),
    Replace(Box<Value>, Box<Value>, Box<Value>),
    TextLength(Box<Value>),
    TextCodepoints(Box<Value>),
    TextFromCodepoints(i64, Box<Value>),
    StartsWith(Box<Value>, Box<Value>),
    ArrayNew(Vec<Value>),
    Product(i64, Vec<Value>),
    ProductIndex(i64, usize, Box<Value>, Box<Value>),
    ArraySize(Box<Value>),
    ArrayGet(Box<Value>, Box<Value>),
    ArrayGetCopy(i64, Box<Value>, Box<Value>),
    ArrayAdd(Box<Value>, Box<Value>, bool),
    ArraySet(Box<Value>, Box<Value>, Box<Value>, Ty),
    FlatArrayAdd(FlatShape, Box<Value>, Box<Value>),
    FlatArraySet(FlatShape, Box<Value>, Box<Value>, Box<Value>),
    Sum(i64, i64, Option<Box<Value>>),
    SumTest(i64, i64, Box<Value>),
    SumUnwrap(i64, i64, Box<Value>),
    SumUnwrapOr(i64, Box<Value>, Box<Value>),
    InterfaceCast(usize, usize, Box<Value>),
    InterfaceCall(usize, Vec<(usize, usize)>, Box<Value>, Vec<Value>),
    Print(Ty, bool, Box<Value>),
    ToText(Ty, Box<Value>),
    Process(ProcessOp),
    Http(HttpOp, Vec<Value>),
    Cli(CliOp, Vec<Value>),
    CliStaticSelect(i64, i64, Vec<Value>, Vec<(usize, Value)>),
    TaskSpawn(usize, ActorValueShape, u64, u64, Vec<Value>),
    TaskSpawnV2(usize, ActorValueLayout, u64, u64, u64, Vec<Value>),
    TaskSpawnV3(usize, ActorValueLayout, u64, u64, u64, [u64; 3], Vec<Value>),
    ChannelNew(ActorValueLayout, Box<Value>),
    CliMixedSelect(Vec<(i64, Value)>, Vec<(usize, Value)>, i64, i64),
    SuspCall(usize, Vec<Value>),
    TrapAwait(i64, Box<Value>),
    StreamSink(Box<Value>, Vec<StreamStage>, usize, i64, bool, i64, i64),
    PipeOpen(Box<Value>, Vec<Value>, Vec<i64>, i64),
    HttpServe(usize, Box<Value>, Box<Value>, Box<Value>),
    Await(Ty, Box<Value>),
    StateGuard(Vec<Instruction>, Box<Value>),
    ActorInline(Vec<Instruction>, Box<Value>),
    /// Straight-line bindings, then a value. Never suspends.
    Block(Vec<Instruction>, Box<Value>),
    ArrayPop(i64, Box<Value>),
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoopScratch {
    None,
    Tail,
    Channel,
}
#[derive(Clone)]
pub(crate) enum Instruction {
    Let(usize, Value),
    Set(usize, Value),
    SetField(usize, usize, Ty, Value, Value),
    For(
        Vec<Instruction>,
        Value,
        Vec<Instruction>,
        Vec<Instruction>,
        LoopScratch,
    ),
    ForEach(usize, usize, usize, Value, Vec<Instruction>),
    Loop(Vec<Instruction>, bool),
    Break,
    Continue,
    Panic(Value),
    Throw(Value),
    Try(Vec<Instruction>, usize, Vec<Instruction>),
    Return(Option<Value>),
    If(Value, Vec<Instruction>, Vec<Instruction>),
    Eval(Value),
}
pub(crate) fn loop_can_exit(body: &[Instruction]) -> bool {
    body.iter().any(|instruction| match instruction {
        Instruction::Break => true,
        Instruction::If(_, yes, no) | Instruction::Try(yes, _, no) => {
            loop_can_exit(yes) || loop_can_exit(no)
        }
        _ => false,
    })
}
pub(crate) struct Function {
    pub(crate) routine: bool,
    pub(crate) suspends: bool,
    pub(crate) spawns_tasks: bool,
    pub(crate) actor: Option<usize>,
    pub(crate) result: Ty,
    pub(crate) parameters: usize,
    pub(crate) locals: usize,
    pub(crate) local_types: Vec<Ty>,
    pub(crate) body: Vec<Instruction>,
}
pub(crate) struct TaskSignature {
    pub(crate) function: Function,
    pub(crate) captures: Vec<(usize, Ty)>,
    pub(crate) layout: Option<ActorValueLayout>,
}
pub(crate) struct Program {
    pub(crate) functions: Vec<Function>,
    pub(crate) entry: usize,
    pub(crate) uses_text: bool,
    pub(crate) uses_arrays: bool,
    pub(crate) uses_stdout: bool,
    pub(crate) uses_process: bool,
    pub(crate) root_suspends: bool,
    pub(crate) uses_http: bool,
    pub(crate) uses_cli: bool,
    pub(crate) uses_channel_probe: bool,
    pub(crate) uses_nio: bool,
    pub(crate) uses_pop: bool,
    pub(crate) uses_codepoints: bool,
    pub(crate) uses_array_set: bool,
    pub(crate) actors: Vec<ActorSignature>,
    pub(crate) tasks: Vec<TaskSignature>,
    pub(crate) channels: Vec<ActorValueLayout>,
    pub(crate) serve_callbacks: Vec<usize>,
    pub(crate) mail_actors: Vec<MailActorProgram>,
}
struct TypedValue {
    ty: Ty,
    access: Access,
    value: Value,
    root: Option<usize>,
    place: Option<usize>,
    writable: bool,
}
impl TypedValue {
    fn plain(ty: Ty, value: Value) -> Self {
        Self {
            ty,
            access: Access::Copy,
            value,
            root: None,
            place: None,
            writable: false,
        }
    }
    fn owned(ty: Ty, value: Value) -> Self {
        Self {
            ty,
            access: Access::Own,
            value,
            root: None,
            place: None,
            writable: !matches!(ty, Ty::Shared(_)),
        }
    }
    fn borrowed(ty: Ty, value: Value) -> Self {
        Self {
            ty,
            access: if ty.owner() {
                Access::Read
            } else {
                Access::Copy
            },
            value,
            root: None,
            place: None,
            writable: false,
        }
    }
    fn expect(self, expected: Ty, own: bool) -> Result<Value, String> {
        if self.ty == expected
            && own
            && matches!(expected, Ty::Future(_))
            && self.access == Access::Read
        {
            return Err(error("E_BORROW: cannot consume a borrowed Future"));
        }
        if self.ty != expected {
            return Err(error(format!(
                "type mismatch: expected {expected:?}, found {:?}",
                self.ty
            )));
        }
        if own && expected.owner() && self.access != Access::Own {
            return Err(error(format!(
                "E_BORROW: owning {expected:?} result requires an owned value",
            )));
        }
        Ok(self.value)
    }
}
#[derive(Clone)]
struct Field {
    name: String,
    ty: Ty,
    public: bool,
    mutable: bool,
    writable_ref: bool,
    init: Option<Expr>,
}
struct Interface {
    public: bool,
    methods: HashMap<(String, usize), InterfaceMethod>,
}
#[derive(Clone)]
struct InterfaceMethod {
    receiver_mut: bool,
    params: Vec<Formal>,
    result: Ty,
}
struct Class {
    unit: usize,
    public: bool,
    fields: Vec<Field>,
}
#[derive(Clone)]
struct Formal {
    name: String,
    ty: Ty,
    loan: Loan,
}
#[derive(Clone, Copy)]
struct NamedBorrow {
    ty: Ty,
    lifetime: usize,
}
struct NamedLifetimeContract {
    parameters: Vec<Option<NamedBorrow>>,
    result: NamedBorrow,
    // Elided result lifetime of exactly one ordinary borrowed formal,
    // verified to return its direct nominal field on every return path.
    inferred_field: Option<String>,
}
struct Signature {
    name: String,
    unit: usize,
    owner: Option<usize>,
    constructor: Option<usize>,
    public: bool,
    routine: bool,
    suspends: bool,
    actor: Option<usize>,
    params: Vec<Formal>,
    result: Ty,
    named_lifetime: Option<NamedLifetimeContract>,
    body: Vec<Stmt>,
}
pub(crate) struct ActorStateField {
    pub(crate) name: String,
    pub(crate) ty: Ty,
    pub(crate) mutable: bool,
    pub(crate) initial: Value,
    pub(crate) has_initial: bool,
}
pub(crate) struct ActorSignature {
    pub(crate) name: String,
    pub(crate) generic: Option<GenericActorSignature>,
    pub(crate) pipe: Option<PipeActorSignature>,
    pub(crate) mail: Option<MailActorSignature>,
    pub(crate) isolated: bool,
    pub(crate) serial: bool,
    pub(crate) unary: bool,
    pub(crate) function: usize,
    pub(crate) fields: Vec<ActorStateField>,
    pub(crate) init: Option<usize>,
    pub(crate) retire: Option<usize>,
    retire_effects: (bool, bool),
    receive_effects: (bool, bool),
    init_effects: (bool, bool),
    members: Vec<(RawFunction, (bool, bool))>,
}
impl ActorSignature {
    fn owned_state(&self) -> bool {
        self.pipe.is_some() || self.mail.is_some() || self.generic.as_ref().is_some_and(|g| g.v2)
    }
}
struct GenericBorrowDispatch {
    first_type_argument: usize,
    instances: HashMap<usize, usize>,
}
struct Declarations {
    units: Vec<RawUnit>,
    classes: Vec<Class>,
    class_names: HashMap<(usize, String), usize>,
    interfaces: Vec<Interface>,
    interface_names: HashMap<(usize, String), usize>,
    implements: HashSet<(usize, usize)>,
    functions: Vec<Signature>,
    function_names: HashMap<(usize, String, usize), usize>,
    generic_borrows: HashMap<(usize, String, usize), GenericBorrowDispatch>,
    method_names: HashMap<(usize, String, usize), usize>,
    static_names: HashMap<(usize, String, usize), usize>,
    constructors: HashMap<usize, usize>,
    array_types: RefCell<Vec<Ty>>,
    product_types: RefCell<Vec<(Ty, usize)>>,
    option_types: RefCell<Vec<Ty>>,
    result_types: RefCell<Vec<(Ty, Ty)>>,
    future_types: RefCell<Vec<Ty>>,
    union_types: RefCell<Vec<Vec<Ty>>>,
    channel_types: RefCell<Vec<Ty>>,
    actors: Vec<ActorSignature>,
    actor_names: HashMap<(usize, String), usize>,
    mail_actors: HashSet<usize>,
    unary_requests: HashMap<usize, Ty>,
    enums: Vec<enums::Enum>,
    enum_names: HashMap<(usize, String), usize>,
    targets: targets::TargetTypes,
}
impl Declarations {
    fn array_type(&self, element: Ty) -> Ty {
        let mut types = self.array_types.borrow_mut();
        if let Some(index) = types.iter().position(|existing| *existing == element) {
            return Ty::Array(index);
        }
        let index = types.len();
        types.push(element);
        Ty::Array(index)
    }
    fn flat_shape(&self, ty: Ty) -> Option<FlatShape> {
        let Ty::Class(class) = ty else {
            return None;
        };
        let fields = &self.classes[class].fields;
        if fields
            .iter()
            .any(|f| f.mutable || !matches!(f.ty, Ty::Int | Ty::Bool | Ty::Text))
        {
            return None;
        }
        let text_mask = fields.iter().enumerate().fold(0, |mask, (index, field)| {
            if field.ty == Ty::Text {
                mask | (1 << index)
            } else {
                mask
            }
        });
        Some(FlatShape {
            schema: class as i64 + 1,
            fields: fields.len() as u64,
            text_mask,
        })
    }
    fn array_element(&self, id: usize) -> Ty {
        self.array_types.borrow()[id]
    }
    fn option_type(&self, element: Ty) -> Ty {
        let mut types = self.option_types.borrow_mut();
        if let Some(index) = types.iter().position(|existing| *existing == element) {
            return Ty::Option(index);
        }
        let index = types.len();
        types.push(element);
        Ty::Option(index)
    }
    fn result_type(&self, success: Ty, failure: Ty) -> Ty {
        let mut types = self.result_types.borrow_mut();
        if let Some(index) = types
            .iter()
            .position(|existing| *existing == (success, failure))
        {
            return Ty::Result(index);
        }
        let index = types.len();
        types.push((success, failure));
        Ty::Result(index)
    }
    fn product_type(&self, element: Ty, count: usize) -> Ty {
        let mut types = self.product_types.borrow_mut();
        if let Some(index) = types
            .iter()
            .position(|existing| *existing == (element, count))
        {
            return Ty::Product(index);
        }
        let index = types.len();
        types.push((element, count));
        Ty::Product(index)
    }
    fn product_schema(index: usize) -> i64 {
        (1 << 24) + index as i64
    }
    fn try_write_schema(index: usize) -> i64 {
        (1 << 22) + index as i64
    }
    fn sum_schema(ty: Ty) -> Option<i64> {
        // Distinct nominal record schema spaces, independent of class IDs.
        match ty {
            Ty::Option(index) => Some((1 << 20) + index as i64),
            Ty::Result(index) => Some((1 << 21) + index as i64),
            _ => None,
        }
    }
    fn byte_option_schema(&self, ty: Ty) -> Option<i64> {
        if matches!(ty, Ty::Option(index) if self.option_types.borrow()[index] == Ty::Bytes) {
            Self::sum_schema(ty)
        } else {
            None
        }
    }
    fn sum_payload(&self, ty: Ty, success: bool) -> Result<Ty, String> {
        match ty {
            Ty::Option(index) if success => Ok(self.option_types.borrow()[index]),
            Ty::Result(index) => {
                let (ok, err) = self.result_types.borrow()[index];
                Ok(if success { ok } else { err })
            }
            _ => Err(error("sum payload type does not match variant")),
        }
    }
    /// An `Option` or `Result` holding only plain values. Its record never
    /// changes after construction, so any number of names may share it.
    fn copy_sum(&self, ty: Ty) -> bool {
        let copy = |ty: Ty| {
            matches!(
                ty,
                Ty::Int | Ty::Bool | Ty::Text | Ty::Enum(_) | Ty::Data(_)
            )
        };
        match ty {
            Ty::Option(index) => copy(self.option_types.borrow()[index]),
            Ty::Result(index) => {
                let (ok, err) = self.result_types.borrow()[index];
                copy(ok) && copy(err)
            }
            _ => false,
        }
    }
    fn future_type(&self, payload: Ty) -> Ty {
        let mut types = self.future_types.borrow_mut();
        if let Some(index) = types.iter().position(|existing| *existing == payload) {
            return Ty::Future(index);
        }
        let index = types.len();
        types.push(payload);
        Ty::Future(index)
    }
    fn resolve_type(&self, unit: usize, ty: &TypeSyntax) -> Result<Ty, String> {
        if ty.lifetime.is_some() || ty.name.as_slice() == ["Borrow"] {
            return Err(error(
                "E_LIFETIME: Borrow is only admitted in a checked named lifetime signature",
            ));
        }
        if let [name] = ty.name.as_slice() {
            if name == "$product" {
                let elements = ty
                    .args
                    .iter()
                    .map(|ty| self.resolve_type(unit, ty))
                    .collect::<Result<Vec<_>, _>>()?;
                let first = *elements.first().ok_or_else(|| error("empty tuple type"))?;
                if !matches!(first, Ty::Text | Ty::Int | Ty::Bool)
                    || elements.iter().any(|ty| *ty != first)
                {
                    return Err(error(
                        "native dynamic tuple profile requires homogeneous Copy scalars",
                    ));
                }
                return Ok(self.product_type(first, elements.len()));
            }
            if name == "$union" {
                let mut members = Vec::new();
                for member in &ty.args {
                    let member = self.resolve_type(unit, member)?;
                    if members.contains(&member) {
                        return Err(error("duplicate union member"));
                    }
                    members.push(member);
                }
                let mut types = self.union_types.borrow_mut();
                if let Some(id) = types.iter().position(|x| *x == members) {
                    return Ok(Ty::Union(id));
                }
                let id = types.len();
                types.push(members);
                return Ok(Ty::Union(id));
            }
            if name == "Channel" {
                let [payload] = ty.args.as_slice() else {
                    return Err(error("Channel requires payload type"));
                };
                let payload = self.resolve_type(unit, payload)?;
                return Ok(self.channel_type(payload));
            }
            if name == "TryWriteResult" {
                let [payload] = ty.args.as_slice() else {
                    return Err(error("TryWriteResult requires one payload type"));
                };
                let Ty::Channel(id) = self.channel_type(self.resolve_type(unit, payload)?) else {
                    unreachable!()
                };
                return Ok(Ty::TryWrite(id));
            }
            if name == "Future" {
                let [payload] = ty.args.as_slice() else {
                    return Err(error("Future requires one payload"));
                };
                return Ok(self.future_type(self.resolve_type(unit, payload)?));
            }
            if name == "ActorRef" {
                let [actor] = ty.args.as_slice() else {
                    return Err(error("ActorRef requires one actor"));
                };
                return Ok(Ty::ActorRef(self.actor_index(unit, actor)?));
            }
            if name == "ActorMail" {
                let [payload] = ty.args.as_slice() else {
                    return Err(error("ActorMail requires one payload"));
                };
                return match self.resolve_type(unit, payload)? {
                    Ty::Text => Ok(Ty::ActorMailString),
                    Ty::HttpRequest => Ok(Ty::ActorMailHttpRequest),
                    Ty::Class(id) => Ok(Ty::GenericMail(id)),
                    Ty::Union(id) => Ok(Ty::UnionMail(id)),
                    _ => Err(error("unsupported ActorMail payload")),
                };
            }
            if let Some(ty) = self.target_type(unit, ty)? {
                return Ok(ty);
            }
            if name == "Option" {
                let [element] = ty.args.as_slice() else {
                    return Err(error("Option requires one payload type"));
                };
                let element = self.resolve_type(unit, element)?;
                if element == Ty::Void {
                    return Err(error("void Option payload"));
                }
                return Ok(self.option_type(element));
            }
            if name == "Result" {
                let [success, failure] = ty.args.as_slice() else {
                    return Err(error("Result requires success and failure payload types"));
                };
                let success = self.resolve_type(unit, success)?;
                let failure = self.resolve_type(unit, failure)?;
                if failure == Ty::Void {
                    return Err(error("void Result payload"));
                }
                return Ok(self.result_type(success, failure));
            }
            if name == "Array" {
                let [element] = ty.args.as_slice() else {
                    return Err(error("Array requires one element type"));
                };
                let element = self.resolve_type(unit, element)?;
                if element == Ty::Void {
                    return Err(error("Array cannot contain void"));
                }
                return Ok(self.array_type(element));
            }
            if name == "Shared" {
                let [payload] = ty.args.as_slice() else {
                    return Err(error("Shared requires one nominal payload"));
                };
                let Ty::Class(index) = self.resolve_type(unit, payload)? else {
                    return Err(error("Shared payload must be a class"));
                };
                return Ok(Ty::Shared(index));
            }
            if ty.args.is_empty() {
                let primitive = match name.as_str() {
                    "int" => Some(Ty::Int),
                    "bool" | "boolean" => Some(Ty::Bool),
                    "String" | "string" => Some(Ty::Text),
                    "void" => Some(Ty::Void),
                    "Bytes" => Some(Ty::Bytes),
                    "NioListener" => Some(Ty::NioListener),
                    "NioConnection" => Some(Ty::NioConnection),
                    "NioReader" => Some(Ty::NioReader),
                    "NioWriter" => Some(Ty::NioWriter),
                    "HttpExchange" => Some(Ty::HttpExchange),
                    "HttpHandler" => Some(Ty::HttpHandler),
                    "HttpServer" => Some(Ty::HttpServer),
                    "HttpRequest" => Some(Ty::HttpRequest),
                    "HttpResponse" => Some(Ty::HttpResponse),
                    "Error" => Some(Ty::Error),
                    "IoError" => Some(Ty::IoError),
                    "RequestError" => Some(Ty::RequestError),
                    "ReplyError" => Some(Ty::ReplyError),
                    "Ack" | "SendError"
                        if !self.class_names.contains_key(&(unit, name.clone())) =>
                    {
                        Some(if name == "Ack" {
                            Ty::SendAck
                        } else {
                            Ty::SendError
                        })
                    }
                    "SelectCase" => Some(Ty::SelectCase),
                    "SelectPlan" => Some(Ty::SelectPlan),
                    "SelectResult" => Some(Ty::SelectResult),
                    _ => None,
                };
                if let Some(ty) = primitive {
                    return Ok(ty);
                }
            }
        }
        if !ty.args.is_empty() {
            return Err(error("generic type has no nominal lowering"));
        }
        let (owner, name) = match ty.name.as_slice() {
            [name] => (unit, name),
            [module, name] => (
                *self.units[unit]
                    .imports
                    .get(module)
                    .ok_or_else(|| error("unknown module qualifier"))?,
                name,
            ),
            _ => return Err(error("unsupported nominal type path")),
        };
        if let Some(provider) = self.units[owner].provider {
            return provider
                .ty(name)
                .ok_or_else(|| error("unknown provider type"));
        }
        if let Some(class) = self.class_names.get(&(owner, name.clone())).copied() {
            if owner != unit && !self.classes[class].public {
                return Err(error(format!("private class {name}")));
            }
            return Ok(Ty::Class(class));
        }
        if let Some(interface) = self.interface_names.get(&(owner, name.clone())).copied() {
            if owner != unit && !self.interfaces[interface].public {
                return Err(error(format!("private interface {name}")));
            }
            return Ok(Ty::Interface(interface));
        }
        if let Some(ty) = self.named_enum(owner, name, unit)? {
            return Ok(ty);
        }
        Err(error(format!("unknown class or interface {name}")))
    }

    fn frozen(&self, index: usize) -> bool {
        fn visit(
            declarations: &Declarations,
            index: usize,
            visiting: &mut HashSet<usize>,
            known: &mut HashMap<usize, bool>,
        ) -> bool {
            if let Some(value) = known.get(&index) {
                return *value;
            }
            if visiting.len() == MAX_DEPTH || !visiting.insert(index) {
                return false;
            }
            let result = declarations.classes[index].fields.iter().all(|field| {
                !field.mutable
                    && match field.ty {
                        Ty::Class(child) | Ty::Shared(child) => {
                            visit(declarations, child, visiting, known)
                        }
                        Ty::Int
                        | Ty::Bool
                        | Ty::Text
                        | Ty::Product(_)
                        | Ty::Enum(_)
                        | Ty::Data(_) => true,
                        Ty::Void
                        | Ty::Bytes
                        | Ty::NioListener
                        | Ty::NioConnection
                        | Ty::NioReader
                        | Ty::NioWriter
                        | Ty::NioPair
                        | Ty::NioFuture(_)
                        | Ty::Array(_)
                        | Ty::Option(_)
                        | Ty::Result(_)
                        | Ty::Interface(_)
                        | Ty::Future(_)
                        | Ty::HttpExchange
                        | Ty::HttpHandler
                        | Ty::HttpServer
                        | Ty::HttpRequest
                        | Ty::HttpResponse
                        | Ty::HttpClientResponse
                        | Ty::HttpClientBody
                        | Ty::ActorMailString
                        | Ty::ActorMailHttpRequest
                        | Ty::Error
                        | Ty::IoError
                        | Ty::DbError
                        | Ty::TextTail
                        | Ty::SqliteConnection
                        | Ty::SqliteStatement
                        | Ty::LineStream
                        | Ty::SelectCase
                        | Ty::SelectPlan
                        | Ty::SelectResult
                        | Ty::ActorRef(_)
                        | Ty::GenericMail(_)
                        | Ty::UnionMail(_)
                        | Ty::Union(_)
                        | Ty::TaskReady(_)
                        | Ty::CallFuture(_)
                        | Ty::Channel(_)
                        | Ty::TryWrite(_)
                        | Ty::StreamPlan(_)
                        | Ty::FlowSource
                        | Ty::FlowSubscription
                        | Ty::StreamFuture(_)
                        | Ty::StreamCloseFuture
                        | Ty::StreamSinkFuture
                        | Ty::PipePlan(_)
                        | Ty::PipeGraph
                        | Ty::PipeDoneFuture(_)
                        | Ty::PipeEmitFuture
                        | Ty::PipeError
                        | Ty::SpawnFuture(_)
                        | Ty::RequestFuture(_)
                        | Ty::RequestFutureV2(_)
                        | Ty::DoneFuture
                        | Ty::TaskFuture(_)
                        | Ty::RequestError
                        | Ty::ReplyError
                        | Ty::MailToken
                        | Ty::SendAck
                        | Ty::SendError
                        | Ty::EnumCase(..)
                        | Ty::Slot(_) => false,
                    }
            });
            visiting.remove(&index);
            known.insert(index, result);
            result
        }
        visit(self, index, &mut HashSet::new(), &mut HashMap::new())
    }
    fn validate_frozen_type(&self, ty: Ty) -> Result<(), String> {
        if let Ty::Shared(payload) = ty
            && !self.frozen(payload)
        {
            return Err(error("mutable Shared payload"));
        }
        Ok(())
    }
    fn named_borrow(
        &self,
        unit: usize,
        syntax: &TypeSyntax,
        lifetimes: &[String],
    ) -> Result<NamedBorrow, String> {
        let (Some(name), [target]) = (syntax.lifetime.as_ref(), syntax.args.as_slice()) else {
            return Err(error("E_LIFETIME: expected Borrow<PlainClass, lt=name>"));
        };
        if syntax.name.as_slice() != ["Borrow"]
            || target.name.len() != 1
            || !target.args.is_empty()
            || target.lifetime.is_some()
        {
            return Err(error("E_LIFETIME: Borrow requires a plain nominal class"));
        }
        let lifetime = lifetimes
            .iter()
            .position(|declared| declared == name)
            .ok_or_else(|| error(format!("E_LIFETIME: unbound lifetime {name}")))?;
        let ty = self.resolve_type(unit, target)?;
        let Ty::Class(class) = ty else {
            return Err(error("E_LIFETIME: Borrow requires a plain nominal class"));
        };
        if self.classes[class]
            .fields
            .iter()
            .any(|field| !matches!(field.ty, Ty::Int | Ty::Bool | Ty::Text))
        {
            return Err(error(
                "E_LIFETIME: named lifetime profile requires scalar class fields",
            ));
        }
        Ok(NamedBorrow { ty, lifetime })
    }
    fn named_lifetime_contract(
        &self,
        unit: usize,
        owner: Option<usize>,
        function: &RawFunction,
    ) -> Result<Option<NamedLifetimeContract>, String> {
        if function.lifetimes.is_empty() {
            if function.result.name.as_slice() != ["Borrow"] {
                return Ok(None);
            }
            if function.routine
                || function.suspends
                || function.static_method
                || function.name == "main"
                || self.units.len() != 1
                || self.units[unit].module.is_some()
                || function.name.starts_with('$')
                || (owner.is_none() && function.public)
            {
                return Err(error(
                    "E_LIFETIME: elided field result requires a synchronous single-file checked callable",
                ));
            }
            return self
                .inferred_field_contract(unit, owner, function)
                .map(Some);
        }
        if owner.is_some()
            || function.public
            || function.routine
            || function.suspends
            || function.static_method
            || function.name == "main"
            || self.units.len() != 1
            || self.units[unit].module.is_some()
            || function.name.starts_with('$')
        {
            return Err(error(
                "E_LIFETIME: only a private synchronous single-file top-level function is admitted",
            ));
        }
        let result = self.named_borrow(unit, &function.result, &function.lifetimes)?;
        let mut parameters = Vec::with_capacity(function.params.len());
        for formal in &function.params {
            if formal.loan != Loan::Default {
                return Err(error(
                    "E_LIFETIME: Borrow signature has implicit immutable access",
                ));
            }
            if formal.ty.name.as_slice() == ["Borrow"] {
                parameters.push(Some(self.named_borrow(
                    unit,
                    &formal.ty,
                    &function.lifetimes,
                )?));
            } else {
                if self.resolve_type(unit, &formal.ty)? != Ty::Bool {
                    return Err(error("E_LIFETIME: other formals must be bool selectors"));
                }
                parameters.push(None);
            }
        }
        if !(0..function.lifetimes.len()).all(|lifetime| {
            parameters
                .iter()
                .flatten()
                .any(|formal| formal.lifetime == lifetime)
        }) {
            return Err(error(
                "E_LIFETIME: lifetime declaration has no input origin",
            ));
        }
        let selector = |expr: &Expr| {
            matches!(expr, Expr::Name(name)
            if function.params.iter().enumerate().any(|(index, formal)|
                formal.name == *name && parameters[index].is_none()))
        };
        let direct_return = |body: &[Stmt]| matches!(body, [Stmt::Return(Some(Expr::Name(_)))]);
        let proven_shape = direct_return(&function.body)
            || matches!(function.body.as_slice(),
                [Stmt::If(condition, yes, no), Stmt::Return(Some(Expr::Name(_)))]
                if selector(condition) && direct_return(yes) && no.is_empty())
            || matches!(function.body.as_slice(), [Stmt::If(condition, yes, no)]
                if selector(condition) && direct_return(yes) && direct_return(no));
        if !proven_shape {
            return Err(error(
                "E_LIFETIME: returns must be direct named input loans, optionally selected by a bool formal",
            ));
        }
        Ok(Some(NamedLifetimeContract {
            parameters,
            result,
            inferred_field: None,
        }))
    }
    fn inferred_field_contract(
        &self,
        unit: usize,
        owner: Option<usize>,
        function: &RawFunction,
    ) -> Result<NamedLifetimeContract, String> {
        let (parent, origin) = if let Some(class) = owner {
            if function.receiver_mut || !function.params.is_empty() {
                return Err(error(
                    "E_LIFETIME: elided method result requires self as sole read origin",
                ));
            }
            (Ty::Class(class), "self")
        } else {
            let [formal] = function.params.as_slice() else {
                return Err(error(
                    "E_LIFETIME: elided field result requires exactly one input formal",
                ));
            };
            if !matches!(formal.loan, Loan::Default | Loan::Borrow) {
                return Err(error(
                    "E_LIFETIME: elided result requires one ordinary nominal read loan",
                ));
            }
            (self.resolve_type(unit, &formal.ty)?, formal.name.as_str())
        };
        let [target] = function.result.args.as_slice() else {
            return Err(error("E_LIFETIME: expected Borrow<PlainClass>"));
        };
        if function.result.lifetime.is_some()
            || target.name.len() != 1
            || !target.args.is_empty()
            || target.lifetime.is_some()
        {
            return Err(error(
                "E_LIFETIME: elided result requires one ordinary nominal read loan",
            ));
        }
        let result = self.resolve_type(unit, target)?;
        let (Ty::Class(parent_class), Ty::Class(_)) = (parent, result) else {
            return Err(error(
                "E_LIFETIME: elided field result requires plain nominal classes",
            ));
        };
        let [Stmt::Return(Some(Expr::Member(receiver, field)))] = function.body.as_slice() else {
            return Err(error(
                "E_LIFETIME: returned view requires a direct input field projection",
            ));
        };
        if !matches!(receiver.as_ref(), Expr::Name(name) if name == origin)
            || !self.classes[parent_class].fields.iter().any(|candidate| {
                candidate.name == *field
                    && (candidate.public || owner == Some(parent_class))
                    && candidate.ty == result
            })
        {
            return Err(error("E_LIFETIME: result field has no exact input origin"));
        }
        Ok(NamedLifetimeContract {
            parameters: vec![Some(NamedBorrow {
                ty: parent,
                lifetime: 0,
            })],
            result: NamedBorrow {
                ty: result,
                lifetime: 0,
            },
            inferred_field: Some(field.clone()),
        })
    }
    fn register_function(
        &mut self,
        unit: usize,
        owner: Option<usize>,
        function: RawFunction,
    ) -> Result<(), String> {
        if let Some(parameter) = function.type_parameter.clone() {
            return self.register_generic_borrow(unit, owner, function, &parameter);
        }
        if self.functions.len() == MAX_FUNCTIONS {
            return Err(error("function graph limit"));
        }
        if owner.is_none()
            && self.generic_borrows.contains_key(&(
                unit,
                function.name.clone(),
                function.params.len(),
            ))
        {
            return Err(error("duplicate callable"));
        }
        let named_lifetime = self.named_lifetime_contract(unit, owner, &function)?;
        let mut params = Vec::new();
        if let Some(class) = owner
            && !function.static_method
        {
            params.push(Formal {
                name: "self".into(),
                ty: Ty::Class(class),
                loan: if function.receiver_mut {
                    Loan::BorrowMut
                } else {
                    Loan::Borrow
                },
            });
        }
        let mut names = params
            .iter()
            .map(|p| p.name.clone())
            .collect::<HashSet<_>>();
        for (index, param) in function.params.into_iter().enumerate() {
            let ty = if let Some(borrow) = named_lifetime
                .as_ref()
                .and_then(|contract| contract.parameters[index])
            {
                borrow.ty
            } else {
                self.resolve_type(unit, &param.ty)?
            };
            if ty == Ty::Void
                || (ty.nio_capability() && param.loan != Loan::Take)
                || (param.loan == Loan::BorrowMut
                    && !matches!(
                        ty,
                        Ty::Class(_)
                            | Ty::Array(_)
                            | Ty::Interface(_)
                            | Ty::HttpExchange
                            | Ty::HttpHandler
                            | Ty::HttpServer
                            | Ty::TextTail
                            | Ty::SqliteConnection
                            | Ty::SqliteStatement
                            | Ty::SelectPlan
                    ))
                || (!ty.owner() && param.loan != Loan::Default)
            {
                return Err(error("unsupported parameter ownership"));
            }
            self.validate_frozen_type(ty)?;
            if !names.insert(param.name.clone()) {
                return Err(error("duplicate parameter"));
            }
            let loan = if ty.owner() && param.loan == Loan::Default {
                Loan::Borrow
            } else {
                param.loan
            };
            params.push(Formal {
                name: param.name,
                ty,
                loan,
            });
        }
        let result = if let Some(contract) = &named_lifetime {
            contract.result.ty
        } else {
            self.resolve_type(unit, &function.result)?
        };
        self.validate_frozen_type(result)?;
        let index = self.functions.len();
        let callable_name = function.name.clone();
        let inserted = if let Some(class) = owner {
            if function.static_method {
                self.static_names
                    .insert((class, function.name, params.len()), index)
            } else {
                self.method_names
                    .insert((class, function.name, params.len() - 1), index)
            }
        } else {
            self.function_names
                .insert((unit, function.name, params.len()), index)
        };
        if inserted.is_some() {
            return Err(error("duplicate callable"));
        }
        self.functions.push(Signature {
            name: callable_name,
            unit,
            owner,
            constructor: None,
            public: function.public,
            routine: function.routine,
            suspends: function.suspends,
            actor: None,
            params,
            result,
            named_lifetime,
            body: function.body,
        });
        Ok(())
    }
    fn substitute_borrow_type(syntax: &mut TypeSyntax, parameter: &str, actual: &str) -> bool {
        if syntax.name.as_slice() != ["Borrow"] || syntax.lifetime.is_none() {
            return false;
        }
        let [target] = syntax.args.as_mut_slice() else {
            return false;
        };
        if target.name.as_slice() != [parameter]
            || !target.args.is_empty()
            || target.lifetime.is_some()
        {
            return false;
        }
        target.name = vec![actual.to_owned()];
        true
    }

    fn register_generic_borrow(
        &mut self,
        unit: usize,
        owner: Option<usize>,
        function: RawFunction,
        parameter: &str,
    ) -> Result<(), String> {
        // This closed-world profile monomorphizes one nominal type binder
        // together with its explicit lifetime signature, not erased handles.
        // Arbitrary generic members, owned generic returns and generic
        // module exports still require their own effect/type contracts.
        if owner.is_some()
            || function.public
            || function.routine
            || function.suspends
            || function.static_method
            || self.units.len() != 1
            || self.units[unit].module.is_some()
        {
            return Err(error(
                "E_LIFETIME: generic borrow requires a private synchronous single-file callable",
            ));
        }
        if self.class_names.contains_key(&(unit, parameter.to_owned()))
            || self
                .interface_names
                .contains_key(&(unit, parameter.to_owned()))
        {
            return Err(error(
                "E_LIFETIME: generic type parameter conflicts with a nominal declaration",
            ));
        }
        let key = (unit, function.name.clone(), function.params.len());
        if self.function_names.contains_key(&key) || self.generic_borrows.contains_key(&key) {
            return Err(error("duplicate callable"));
        }
        let mut sample = function.clone();
        if !Self::substitute_borrow_type(&mut sample.result, parameter, parameter) {
            return Err(error(
                "E_LIFETIME: generic result must Borrow the declared type parameter",
            ));
        }
        let mut first_type_argument = None;
        for (index, formal) in sample.params.iter_mut().enumerate() {
            if Self::substitute_borrow_type(&mut formal.ty, parameter, parameter) {
                if first_type_argument.is_none() {
                    first_type_argument = Some(index);
                }
            } else if self.resolve_type(unit, &formal.ty)? != Ty::Bool {
                return Err(error(
                    "E_LIFETIME: generic arguments must Borrow the bound type or be bool selectors",
                ));
            }
        }
        let first_type_argument = first_type_argument
            .ok_or_else(|| error("E_LIFETIME: generic result requires an input owner"))?;
        let cases: Vec<_> = self.units[unit]
            .classes
            .iter()
            .filter_map(|raw| {
                let id = self.class_names[&(unit, raw.name.clone())];
                self.classes[id]
                    .fields
                    .iter()
                    .all(|field| matches!(field.ty, Ty::Int | Ty::Bool | Ty::Text))
                    .then(|| (id, raw.name.clone()))
            })
            .collect();
        if cases.is_empty() {
            return Err(error(
                "E_LIFETIME: no closed-world nominal borrow specialization is supported",
            ));
        }
        let mut instances = HashMap::new();
        for (class, actual) in cases {
            let mut specialized = function.clone();
            specialized.type_parameter = None;
            specialized.name = format!("{}<{}>", function.name, actual);
            if !Self::substitute_borrow_type(&mut specialized.result, parameter, &actual) {
                return Err(error("E_LIFETIME: invalid generic result substitution"));
            }
            for formal in &mut specialized.params {
                Self::substitute_borrow_type(&mut formal.ty, parameter, &actual);
            }
            let specialized_key = (unit, specialized.name.clone(), specialized.params.len());
            let index = self.functions.len();
            // Every specialization is checked by the existing typed named
            // lifetime signature and body checker before guest publication.
            self.register_function(unit, None, specialized)?;
            self.function_names.remove(&specialized_key);
            instances.insert(class, index);
        }
        self.generic_borrows.insert(
            key,
            GenericBorrowDispatch {
                first_type_argument,
                instances,
            },
        );
        Ok(())
    }

    // A default nominal initializer must construct a fresh owner each
    // time. The bounded single-file profile admits only a zero-argument
    // implicit constructor and a finite acyclic default-initializer graph.
    fn validate_default_nominal(
        &self,
        class_id: usize,
        visiting: &mut HashSet<usize>,
        verified: &mut HashSet<usize>,
    ) -> Result<(), String> {
        if verified.contains(&class_id) {
            return Ok(());
        }
        if self.units.len() != 1 || visiting.len() >= MAX_DEPTH || !visiting.insert(class_id) {
            return Err(error(
                "E_DEFAULT_INITIALIZER: nominal default requires a finite single-file construction graph",
            ));
        }
        let class = &self.classes[class_id];
        let raw = self.units[class.unit]
            .classes
            .iter()
            .find(|candidate| {
                self.class_names.get(&(class.unit, candidate.name.clone())) == Some(&class_id)
            })
            .ok_or_else(|| error("E_DEFAULT_INITIALIZER: missing nominal declaration"))?;
        if raw.constructor.is_some() || class.fields.iter().any(|field| field.init.is_none()) {
            return Err(error(
                "E_DEFAULT_INITIALIZER: nested default needs a zero-argument implicit constructor",
            ));
        }
        for field in &class.fields {
            if let Some(Expr::New(target, _)) = &field.init
                && let Ty::Class(child) = self.resolve_type(class.unit, target)?
            {
                self.validate_default_nominal(child, visiting, verified)?;
            }
        }
        visiting.remove(&class_id);
        verified.insert(class_id);
        Ok(())
    }

    fn build(mut units: Vec<RawUnit>) -> Result<Self, String> {
        targets::add_builder_classes(&mut units);
        let mut result = Self {
            units,
            classes: Vec::new(),
            class_names: HashMap::new(),
            interfaces: Vec::new(),
            interface_names: HashMap::new(),
            implements: HashSet::new(),
            functions: Vec::new(),
            function_names: HashMap::new(),
            generic_borrows: HashMap::new(),
            method_names: HashMap::new(),
            static_names: HashMap::new(),
            constructors: HashMap::new(),
            array_types: RefCell::new(Vec::new()),
            product_types: RefCell::new(Vec::new()),
            option_types: RefCell::new(Vec::new()),
            result_types: RefCell::new(Vec::new()),
            future_types: RefCell::new(Vec::new()),
            union_types: RefCell::new(Vec::new()),
            channel_types: RefCell::new(Vec::new()),
            actors: Vec::new(),
            actor_names: HashMap::new(),
            mail_actors: HashSet::new(),
            unary_requests: HashMap::new(),
            enums: Vec::new(),
            enum_names: HashMap::new(),
            targets: targets::TargetTypes::default(),
        };
        for (unit, module) in result.units.iter().enumerate() {
            for class in &module.classes {
                let id = result.classes.len();
                if id == MAX_CLASSES {
                    return Err(error("nominal class graph limit"));
                }
                if result
                    .class_names
                    .insert((unit, class.name.clone()), id)
                    .is_some()
                {
                    return Err(error("duplicate class"));
                }
                result.classes.push(Class {
                    unit,
                    public: class.public,
                    fields: Vec::new(),
                });
            }
        }
        for (unit, module) in result.units.iter().enumerate() {
            for actor in &module.actors {
                if result
                    .actor_names
                    .insert((unit, actor.name.clone()), result.actor_names.len())
                    .is_some()
                {
                    return Err(error("duplicate actor declaration"));
                }
            }
        }
        for (unit, module) in result.units.iter().enumerate() {
            for interface in &module.interfaces {
                let key = (unit, interface.name.clone());
                if result.class_names.contains_key(&key)
                    || result
                        .interface_names
                        .insert(key, result.interfaces.len())
                        .is_some()
                {
                    return Err(error("duplicate nominal class/interface"));
                }
                result.interfaces.push(Interface {
                    public: interface.public,
                    methods: HashMap::new(),
                });
            }
        }
        result.register_enums()?;
        result.register_targets()?;
        for unit in 0..result.units.len() {
            for interface in result.units[unit].interfaces.clone() {
                let index = result.interface_names[&(unit, interface.name)];
                for method in interface.methods {
                    let mut params = Vec::new();
                    let mut names = HashSet::new();
                    for parameter in method.params {
                        let ty = result.resolve_type(unit, &parameter.ty)?;
                        if ty == Ty::Void || !names.insert(parameter.name.clone()) {
                            return Err(error("invalid interface parameter"));
                        }
                        result.validate_frozen_type(ty)?;
                        let loan = if ty.owner() && parameter.loan == Loan::Default {
                            Loan::Borrow
                        } else {
                            parameter.loan
                        };
                        if !ty.owner() && loan != Loan::Default
                            || (ty.nio_capability() && loan != Loan::Take)
                            || (loan == Loan::BorrowMut && matches!(ty, Ty::Shared(_)))
                        {
                            return Err(error("invalid interface loan"));
                        }
                        params.push(Formal {
                            name: parameter.name,
                            ty,
                            loan,
                        });
                    }
                    let return_type = result.resolve_type(unit, &method.result)?;
                    if result.interfaces[index]
                        .methods
                        .insert(
                            (method.name, params.len()),
                            InterfaceMethod {
                                receiver_mut: method.receiver_mut,
                                params,
                                result: return_type,
                            },
                        )
                        .is_some()
                    {
                        return Err(error("duplicate interface method"));
                    }
                }
            }
        }
        for unit in 0..result.units.len() {
            for class in result.units[unit].classes.clone() {
                let id = result.class_names[&(unit, class.name.clone())];
                let mut fields = Vec::new();
                let mut names = HashSet::new();
                for field in class.fields {
                    let ty = result.resolve_type(unit, &field.ty)?;
                    if ty == Ty::Void || !names.insert(field.name.clone()) {
                        return Err(error("invalid class field"));
                    }
                    fields.push(Field {
                        name: field.name,
                        ty,
                        public: field.public,
                        mutable: field.mutable,
                        writable_ref: field.writable_ref,
                        init: field.init,
                    });
                }
                result.classes[id].fields = fields;
            }
        }
        let mut verified_defaults = HashSet::new();
        for class in &result.classes {
            for field in &class.fields {
                result.validate_frozen_type(field.ty)?;
                if let Some(init) = &field.init {
                    let actual = match init {
                        Expr::Int(_) => Ty::Int,
                        Expr::Prefix(op, operand)
                            if op == "-" && matches!(operand.as_ref(), Expr::Int(_)) =>
                        {
                            Ty::Int
                        }
                        Expr::Bool(_) => Ty::Bool,
                        Expr::Text(_) => Ty::Text,
                        Expr::Member(..) if matches!(field.ty, Ty::Enum(_)) => field.ty,
                        Expr::ChannelNew(ty, capacity) if matches!(capacity.as_ref(), Expr::Int(value) if *value > 0) => {
                            result.resolve_type(class.unit, ty)?
                        }
                        Expr::New(ty, args) if args.is_empty() => {
                            let ty = result.resolve_type(class.unit, ty)?;
                            match ty {
                                Ty::Array(_) => {}
                                Ty::Class(id) => result.validate_default_nominal(
                                    id,
                                    &mut HashSet::new(),
                                    &mut verified_defaults,
                                )?,
                                _ => return Err(error("unsupported default owner initializer")),
                            }
                            ty
                        }
                        _ => return Err(error("unsupported field initializer")),
                    };
                    if actual != field.ty {
                        return Err(error("field initializer type mismatch"));
                    }
                }
            }
        }
        for unit in 0..result.units.len() {
            for class in result.units[unit].classes.clone() {
                let id = result.class_names[&(unit, class.name)];
                for interface in &class.implements {
                    if interface.name.as_slice() == ["UnaryRequest"] {
                        let [reply] = interface.args.as_slice() else {
                            return Err(error("UnaryRequest requires one reply shape"));
                        };
                        let reply = result.resolve_type(unit, reply)?;
                        if result.unary_requests.insert(id, reply).is_some() {
                            return Err(error("duplicate UnaryRequest contract"));
                        }
                    }
                }
            }
        }
        for unit in 0..result.units.len() {
            for function in result.units[unit].functions.clone() {
                result.register_function(unit, None, function)?;
            }
            for class in result.units[unit].classes.clone() {
                let id = result.class_names[&(unit, class.name.clone())];
                if let Some(constructor) = class.constructor {
                    let index = result.functions.len();
                    result.register_function(
                        unit,
                        Some(id),
                        RawFunction {
                            name: "$constructor".into(),
                            type_parameter: None,
                            lifetimes: Vec::new(),
                            public: constructor.public,
                            receiver_mut: false,
                            routine: false,
                            suspends: false,
                            static_method: true,
                            params: constructor.params,
                            result: TypeSyntax {
                                name: vec![class.name.clone()],
                                args: Vec::new(),
                                lifetime: None,
                            },
                            body: constructor.body,
                        },
                    )?;
                    result.functions[index].constructor = Some(id);
                    result.constructors.insert(id, index);
                }
                for method in class.methods {
                    result.register_function(unit, Some(id), method)?;
                }
            }
        }
        // References may name later actors, so classify every actor first.
        let http_graph = result.units.iter().any(|unit| unit.uses_http);
        for (unit, raw) in result.units.iter().enumerate() {
            for actor in raw.actors.iter().filter(|actor| actor.is_mail(http_graph)) {
                result
                    .mail_actors
                    .insert(result.actor_names[&(unit, actor.name.clone())]);
            }
        }
        let mut actor_names = HashSet::new();
        for unit in 0..result.units.len() {
            for actor in result.units[unit].actors.clone() {
                let qualified = result.units[unit].module.as_ref().map_or_else(
                    || actor.name.clone(),
                    |(module, _)| format!("{module}.{}", actor.name),
                );
                if !actor_names.insert(qualified.clone()) {
                    return Err(error("duplicate qualified actor declaration"));
                }
                if result.is_mail_actor(result.actors.len()) {
                    result.register_mail_actor(unit, qualified, actor)?;
                    continue;
                }
                if actor.on_start.is_some() {
                    return Err(error("actor declares both init and on_start"));
                }
                let id = result.actors.len();
                let index = result.functions.len();
                let generic = if let Some((request, reply)) = actor.contract {
                    if actor.isolated
                        || actor.members.iter().any(|(member, _)| member.suspends)
                        || actor.receive.suspends
                    {
                        return Err(error(
                            "generic actor isolation/member suspension profile unavailable",
                        ));
                    }
                    let message = result.resolve_type(unit, &request)?;
                    let reply = result.resolve_type(unit, &reply)?;
                    let requests = result.union_members(message);
                    let allowed = result.union_members(reply);
                    let mut protocols = Vec::new();
                    for request in requests {
                        let Ty::Class(class) = request else {
                            return Err(error("UnaryRequest payload must be nominal"));
                        };
                        let response = *result
                            .unary_requests
                            .get(&class)
                            .ok_or_else(|| error("nominal UnaryRequest required"))?;
                        if !allowed.contains(&response) {
                            return Err(error(
                                "declared actor reply differs from nominal contract",
                            ));
                        }
                        protocols.push(ActorProtocol {
                            message: class,
                            reply: response,
                            payload_layout: result.actor_value_layout(request)?,
                            reply_layout: result.actor_value_layout(response)?,
                        });
                    }
                    if allowed
                        .iter()
                        .any(|ty| !protocols.iter().any(|protocol| protocol.reply == *ty))
                    {
                        return Err(error("unused actor sends contract"));
                    }
                    if actor.unary && protocols.iter().any(|p| p.reply != reply) {
                        return Err(error(
                            "unary actor union needs compatible single return type",
                        ));
                    }
                    let init_types = if let Some((init, _)) = &actor.init {
                        init.params
                            .iter()
                            .map(|param| result.resolve_type(unit, &param.ty))
                            .collect::<Result<Vec<_>, _>>()?
                    } else {
                        vec![]
                    };
                    let init_layouts = init_types
                        .iter()
                        .map(|ty| result.actor_value_layout(*ty))
                        .collect::<Result<Vec<_>, _>>()?;
                    let payload_shape = result.actor_value_shape(message).ok();
                    let reply_shape = result.actor_value_shape(reply).ok();
                    let v2 = protocols.len() != 1
                        || payload_shape.is_none()
                        || reply_shape.is_none()
                        || !actor.fields.is_empty()
                        || actor.init.is_some()
                        || actor.retire.is_some();
                    Some(GenericActorSignature {
                        message,
                        reply,
                        protocols,
                        init_types,
                        init_layouts,
                        payload_shape,
                        reply_shape,
                        v2,
                    })
                } else {
                    None
                };
                let pipe = if let Some((input, output)) = actor.pipe_contract {
                    let input = result.resolve_type(unit, &input)?;
                    let output = result.resolve_type(unit, &output)?;
                    if !matches!(input, Ty::Text | Ty::Class(_))
                        || !actor.receive.suspends
                        || actor.members.iter().any(|(m, _)| m.suspends)
                    {
                        return Err(error("unsupported emitting actor receive profile"));
                    }
                    let init_types = if let Some((init, _)) = &actor.init {
                        init.params
                            .iter()
                            .map(|p| result.resolve_type(unit, &p.ty))
                            .collect::<Result<Vec<_>, _>>()?
                    } else {
                        vec![]
                    };
                    let init_actor_mask =
                        init_types.iter().enumerate().fold(0u64, |mask, (i, t)| {
                            if matches!(t, Ty::ActorRef(_)) {
                                mask | (1 << i)
                            } else {
                                mask
                            }
                        });
                    let init_layouts = init_types
                        .iter()
                        .map(|t| {
                            result.actor_value_layout(if matches!(t, Ty::ActorRef(_)) {
                                Ty::Int
                            } else {
                                *t
                            })
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    Some(PipeActorSignature {
                        input,
                        output,
                        input_layout: result.actor_value_layout(input)?,
                        output_layout: result.actor_value_layout(output)?,
                        init_types,
                        init_layouts,
                        init_actor_mask,
                    })
                } else {
                    None
                };
                let mut receive = actor.receive;
                receive.name = format!("$actor_{id}");
                result.register_function(unit, None, receive)?;
                let signature = &mut result.functions[index];
                let expected = if let Some(pipe) = &pipe {
                    match pipe.input {
                        Ty::Text => Ty::ActorMailString,
                        Ty::Class(id) => Ty::GenericMail(id),
                        _ => unreachable!(),
                    }
                } else if let Some(generic) = &generic {
                    match generic.message {
                        Ty::Class(class) => Ty::GenericMail(class),
                        Ty::Union(id) => Ty::UnionMail(id),
                        _ => unreachable!(),
                    }
                } else if actor.unary {
                    Ty::ActorMailHttpRequest
                } else {
                    Ty::ActorMailString
                };
                let returned = if let Some(generic) = &generic {
                    if actor.unary { generic.reply } else { Ty::Void }
                } else if actor.unary {
                    Ty::HttpResponse
                } else {
                    Ty::Void
                };
                if signature.params.len() != 1
                    || signature.params[0].ty != expected
                    || signature.result != returned
                {
                    return Err(error("actor receive signature mismatch"));
                }
                signature.actor = Some(id);
                let mut fields = Vec::new();
                for field in actor.fields {
                    let ty = result.resolve_type(unit, &field.ty)?;
                    let has_initial = field.init.is_some();
                    if pipe.is_some()
                        && !matches!(ty, Ty::Text | Ty::Int | Ty::Bool | Ty::ActorRef(_))
                    {
                        return Err(error(
                            "emitting actor state requires a persistent scalar or ActorRef slot",
                        ));
                    }
                    let initial = match (ty, field.init) {
                        (Ty::Int, Some(Expr::Int(value))) => Value::Int(value),
                        (Ty::Bool, Some(Expr::Bool(value))) => Value::Int(i64::from(value)),
                        (Ty::Text, Some(Expr::Text(value))) => Value::Text(value),
                        (Ty::Option(_), Some(Expr::Name(name)))
                            if generic.as_ref().is_some_and(|g| g.v2) && name == "None" =>
                        {
                            Value::Int(0)
                        }
                        (
                            Ty::Int
                            | Ty::Bool
                            | Ty::Text
                            | Ty::ActorRef(_)
                            | Ty::Class(_)
                            | Ty::Array(_),
                            None,
                        ) if pipe.is_some()
                            || (matches!(ty, Ty::Class(_) | Ty::Array(_) | Ty::Int | Ty::Bool)
                                && generic.as_ref().is_some_and(|g| g.v2)
                                && actor.init.is_some()) =>
                        {
                            Value::Int(0)
                        }
                        _ => return Err(error("unsupported actor state initial value")),
                    };
                    fields.push(ActorStateField {
                        name: field.name,
                        ty,
                        mutable: field.mutable,
                        initial,
                        has_initial,
                    });
                }
                if pipe.is_some() {
                    let mut initialized = fields
                        .iter()
                        .filter(|field| field.has_initial)
                        .map(|field| field.name.clone())
                        .collect::<HashSet<_>>();
                    if let Some((init, _)) = &actor.init {
                        // READY must not publish an uninitialized persistent slot.
                        for stmt in &init.body {
                            let Stmt::Eval(Expr::StateGuard(true, binding, body, None)) = stmt
                            else {
                                return Err(error(
                                    "emitting actor init requires straight-line critical-write initialization",
                                ));
                            };
                            for assignment in body {
                                let Stmt::Set(Expr::Member(receiver, name), _) = assignment else {
                                    return Err(error(
                                        "emitting actor init requires direct guarded slot assignment",
                                    ));
                                };
                                if !matches!(receiver.as_ref(),Expr::Name(slot) if slot==binding)
                                    || !fields.iter().any(|field| field.name == *name)
                                    || !initialized.insert(name.clone())
                                {
                                    return Err(error(
                                        "duplicate or invalid emitting actor state initialization",
                                    ));
                                }
                            }
                        }
                    }
                    if initialized.len() != fields.len() {
                        return Err(error(
                            "emitting actor state is not initialized before READY",
                        ));
                    }
                }
                let (init, init_effects) = if let Some((mut function, effects)) = actor.init {
                    let index = result.functions.len();
                    function.name = format!("$actor_init_{id}");
                    result.register_function(unit, None, function)?;
                    let signature = &mut result.functions[index];
                    if signature.result != Ty::Void
                        || (generic.is_none() && pipe.is_none() && !signature.params.is_empty())
                    {
                        return Err(error("actor on_start must be void without parameters"));
                    }
                    signature.actor = Some(id);
                    (Some(index), effects)
                } else {
                    (None, (false, false))
                };
                let (retire, retire_effects) = if let Some((mut function, effects)) = actor.retire {
                    let index = result.functions.len();
                    function.name = format!("$actor_retire_{id}");
                    result.register_function(unit, None, function)?;
                    let signature = &mut result.functions[index];
                    if signature.result != Ty::Void || !signature.params.is_empty() {
                        return Err(error("actor tear_down signature"));
                    }
                    signature.actor = Some(id);
                    (Some(index), effects)
                } else {
                    (None, (false, false))
                };
                result.actors.push(ActorSignature {
                    name: qualified,
                    generic,
                    pipe,
                    mail: None,
                    isolated: actor.isolated,
                    serial: actor.serial,
                    unary: actor.unary,
                    function: index,
                    fields,
                    init,
                    retire,
                    retire_effects,
                    receive_effects: actor.receive_effects,
                    init_effects,
                    members: actor.members,
                });
            }
        }
        // A native root publishes one request-actor descriptor inventory. V2
        // also represents flat stateless protocols, so use it consistently
        // when any actor requires recursive or stateful transfer.
        if result
            .actors
            .iter()
            .any(|actor| actor.generic.as_ref().is_some_and(|g| g.v2))
        {
            for actor in &mut result.actors {
                if let Some(generic) = &mut actor.generic {
                    generic.v2 = true;
                }
            }
        }
        for unit in 0..result.units.len() {
            for class in result.units[unit].classes.clone() {
                let id = result.class_names[&(unit, class.name)];
                for interface in class.implements {
                    if interface.name.as_slice() == ["UnaryRequest"] {
                        continue;
                    }
                    let Ty::Interface(interface) = result.resolve_type(unit, &interface)? else {
                        return Err(error("implements requires interface"));
                    };
                    if !result.implements.insert((id, interface)) {
                        return Err(error("duplicate implemented interface"));
                    }
                    for ((name, arity), contract) in &result.interfaces[interface].methods {
                        let function = *result
                            .method_names
                            .get(&(id, name.clone(), *arity))
                            .ok_or_else(|| {
                                error(format!("missing interface implementation {name}"))
                            })?;
                        let implementation = &result.functions[function];
                        let receiver = if contract.receiver_mut {
                            Loan::BorrowMut
                        } else {
                            Loan::Borrow
                        };
                        if !implementation.public
                            || implementation.params.first().map(|param| param.loan)
                                != Some(receiver)
                            || implementation.result != contract.result
                            || implementation.params[1..].iter().zip(&contract.params).any(
                                |(actual, expected)| {
                                    actual.ty != expected.ty || actual.loan != expected.loan
                                },
                            )
                        {
                            return Err(error(format!(
                                "interface implementation signature mismatch {name}"
                            )));
                        }
                    }
                }
            }
        }
        for interface in &result.interfaces {
            for method in interface.methods.values() {
                result.validate_frozen_type(method.result)?;
                for formal in &method.params {
                    result.validate_frozen_type(formal.ty)?;
                }
            }
        }
        Ok(result)
    }
}

#[derive(Clone)]
struct Binding {
    ty: Ty,
    access: Access,
    index: usize,
    moved: bool,
    moved_fields: HashSet<usize>,
    task_result_consumed: bool,
    flavor: BindingFlavor,
    loan_root: Option<usize>,
    loan_expired: bool,
    returned_read_loan: bool,
}
type Scope = HashMap<String, Binding>;

#[derive(Default)]
struct LoopOwnershipEdges {
    // Critical-state slots already taken on entry. Every edge out of the
    // body must restore exactly this set.
    state_taken: HashSet<usize>,
    // First local bound inside the loop; those owners end on every edge.
    local_start: usize,
    breaks: Option<Scope>,
    continues: Option<Scope>,
}

struct Checker<'a> {
    declarations: &'a Declarations,
    signature: &'a Signature,
    locals: usize,
    local_types: Vec<Ty>,
    uses_text: bool,
    uses_arrays: bool,
    uses_stdout: bool,
    uses_process: bool,
    uses_http: bool,
    uses_cli: bool,
    uses_channel_probe: bool,
    uses_nio: bool,
    tail_initial_reads: usize,
    channel_reads: usize,
    tasks: Vec<TaskSignature>,
    stream_plans: Vec<Option<stream::StreamPlan>>,
    pipe_plans: Vec<Option<stream::PipePlan>>,
    task_base: usize,
    capture_limit: Option<usize>,
    external_reads: HashSet<usize>,
    uses_pop: bool,
    uses_codepoints: bool,
    uses_array_set: bool,
    serve_callbacks: HashSet<usize>,
    claimed_http: bool,
    reply_protocol: Option<usize>,
    state_taken: HashSet<usize>,
    /// Immutable actor state the start hook has assigned.
    state_initialized: HashSet<usize>,
    /// Inside the `init` of a general actor.
    in_init: bool,
    state_guard: Option<(String, bool)>,
    actor_member_stack: Vec<String>,
    member_effects: Option<(bool, bool)>,
    member_suspends: Option<bool>,
    loop_edges: Vec<LoopOwnershipEdges>,
    exceptional_ownership: Vec<Scope>,
    loan_control_depth: usize,
    temporary_loans: HashSet<usize>,
    temporary_field_loans: HashSet<(usize, usize)>,
    temporary_exclusive: HashSet<usize>,
    suspension_count: usize,
    audit: Option<Audit>,
}
impl Checker<'_> {
    fn can_suspend(&self) -> bool {
        self.member_suspends.unwrap_or(self.signature.suspends)
    }
    fn coerce(&self, value: TypedValue, expected: Ty) -> Result<TypedValue, String> {
        if value.ty == expected {
            return Ok(value);
        }
        if let (Ty::TaskReady(payload), Ty::Future(expected_payload)) = (value.ty, expected)
            && payload == expected_payload
            && value.access == Access::Own
        {
            return Ok(TypedValue::owned(expected, value.value));
        }
        if let (Ty::Class(class), Ty::Interface(interface)) = (value.ty, expected) {
            if !self.declarations.implements.contains(&(class, interface))
                || value.access != Access::Own
            {
                return Err(error(
                    "interface conversion requires declared owned implementation",
                ));
            }
            return Ok(TypedValue::owned(
                expected,
                Value::InterfaceCast(interface, class, Box::new(value.value)),
            ));
        }
        Err(error(format!(
            "type mismatch: expected {expected:?}, found {:?}",
            value.ty
        )))
    }
    fn expect_value(&self, value: TypedValue, expected: Ty, own: bool) -> Result<Value, String> {
        self.coerce(value, expected)?.expect(expected, own)
    }
    fn argument_value(
        &mut self,
        scope: &mut Scope,
        arg: &Expr,
        expected: Ty,
        exclusive: bool,
    ) -> Result<TypedValue, String> {
        if exclusive
            && let Expr::Prefix(op, operand) = arg
            && op == "borrow!"
        {
            let previous_reads = self.temporary_loans.clone();
            let inner = self.expression_expected(scope, operand, Some(expected))?;
            return self.acquire_write(scope, inner, &previous_reads);
        }
        self.expression_expected(scope, arg, Some(expected))
    }
    fn call_argument(
        &mut self,
        scope: &mut Scope,
        arg: &Expr,
        formal: &Formal,
        synchronous: bool,
    ) -> Result<Value, String> {
        let previous_reads = self.temporary_loans.clone();
        let exclusive = formal.loan == Loan::BorrowMut;
        let mut supplied = arg;
        while let Expr::Prefix(op, inner) = supplied {
            if matches!(op.as_str(), "borrow!" | "borrow! mut" | "mut") {
                supplied = inner;
            } else {
                break;
            }
        }
        if formal.ty.owner()
            && matches!(formal.loan, Loan::Borrow | Loan::BorrowMut)
            && matches!(supplied, Expr::Prefix(op, _) if op == "take!")
        {
            return Err(error(
                "E_BORROW: take! requires a consuming formal, not a read or write loan",
            ));
        }
        let mut value = self.argument_value(scope, arg, formal.ty, exclusive)?;
        if exclusive && value.access != Access::Write {
            // An incoming writable loan may be forwarded without inventing
            // a new mutable right for a bare owning value.
            if matches!(arg, Expr::Name(name) if Self::local(scope, name)?.access == Access::Write)
            {
                value = self.acquire_write(scope, value, &previous_reads)?;
            } else {
                return Err(error(format!(
                    "E_BORROW_MUT_REQUIRED: mutable formal {} requires an exclusive borrow!",
                    formal.name
                )));
            }
        }
        if formal.loan == Loan::Take {
            if value.access == Access::Write {
                return Err(error("cannot consume an exclusive loan"));
            }
            if value.access == Access::Read {
                return Err(error("cannot consume a borrowed value"));
            }
        }
        if let Some(audit) = &mut self.audit
            && formal.loan == Loan::Take
            && formal.ty.owner()
            && !matches!(value.value, Value::Local(_))
        {
            audit.unsupported("fresh transferred call operand outside observed local-move profile");
        }
        // A checked nominal owned construction or ordinary owned-return
        // callable allocates in the active record region, rather than the
        // callee's stack. A synchronous nonescaping loan of that fresh
        // temporary has an independent logical origin even without a
        // named caller binding.
        let fresh_temporary = synchronous
            && value.root.is_none()
            && matches!(value.ty, Ty::Class(_))
            && match &value.value {
                Value::New(..) => true,
                Value::Call(index, _) | Value::CallOrdered(index, _, _) => {
                    let called = &self.declarations.functions[*index];
                    called.result == value.ty
                        && called.named_lifetime.is_none()
                        && !called.suspends
                        && !called.routine
                }
                _ => false,
            };
        if let Some(audit) = &mut self.audit
            && matches!(formal.loan, Loan::Borrow | Loan::BorrowMut)
            && formal.ty.owner()
        {
            if let Some(root) = value.root {
                audit.call_borrow(root, exclusive);
            } else if fresh_temporary {
                audit.call_temporary_borrow(exclusive);
            } else {
                audit.unsupported("unrooted borrowed call operand");
            }
        }
        self.expect_value(value, formal.ty, formal.loan == Loan::Take)
    }
    fn call_arguments(
        &mut self,
        scope: &mut Scope,
        args: &[Expr],
        formals: &[Formal],
        prior_loan: bool,
        projection: Option<&[bool]>,
        synchronous: bool,
    ) -> Result<Vec<Value>, String> {
        if args.iter().any(|arg| matches!(arg, Expr::NamedArg(..))) {
            return Err(error(
                "named arguments require a resolved ordinary synchronous call",
            ));
        }
        if args.len() != formals.len() {
            return Err(error("call arity mismatch"));
        }
        let plan = args.iter().enumerate().collect::<Vec<_>>();
        self.call_argument_plan(scope, &plan, formals, prior_loan, projection, synchronous)
    }
    fn named_argument_plan<'b>(
        args: &'b [Expr],
        formals: &[Formal],
    ) -> Result<Vec<(usize, &'b Expr)>, String> {
        let mut named = false;
        let mut seen = HashSet::new();
        let mut plan = Vec::with_capacity(args.len());
        for (position, arg) in args.iter().enumerate() {
            let (slot, value) = match arg {
                Expr::NamedArg(label, value) => {
                    named = true;
                    let slot = formals
                        .iter()
                        .position(|formal| formal.name == *label)
                        .ok_or_else(|| error(format!("unknown named argument {label}")))?;
                    (slot, value.as_ref())
                }
                _ if named => return Err(error("positional argument follows named argument")),
                _ => (position, arg),
            };
            if slot >= formals.len() || !seen.insert(slot) {
                return Err(error("duplicate or excessive call argument"));
            }
            plan.push((slot, value));
        }
        if seen.len() != formals.len() {
            return Err(error("missing call argument"));
        }
        Ok(plan)
    }
    fn call_argument_plan(
        &mut self,
        scope: &mut Scope,
        plan: &[(usize, &Expr)],
        formals: &[Formal],
        mut prior_loan: bool,
        projection: Option<&[bool]>,
        synchronous: bool,
    ) -> Result<Vec<Value>, String> {
        let mark = self.audit.as_ref().map(Audit::call_begin);
        let mut values = Vec::with_capacity(plan.len());
        for &(slot, arg) in plan {
            let formal = &formals[slot];
            let before = self.suspension_count;
            let value = self.call_argument(scope, arg, formal, synchronous)?;
            if prior_loan && before != self.suspension_count {
                return Err(error(
                    "E_BORROW_ACROSS_SUSPENSION: earlier call argument loan crosses a later argument suspension",
                ));
            }
            prior_loan |=
                formal.ty.owner() && matches!(formal.loan, Loan::Borrow | Loan::BorrowMut);
            values.push(value);
        }
        if let (Some(audit), Some(mark)) = (&mut self.audit, mark) {
            audit.call_end(mark, projection, synchronous);
            // The call itself runs after its operands are transferred.
            audit.may_throw(scope);
        }
        Ok(values)
    }
    fn bind(
        &mut self,
        scope: &mut Scope,
        name: String,
        ty: Ty,
        access: Access,
        flavor: BindingFlavor,
        loan_root: Option<usize>,
    ) -> Result<usize, String> {
        let scalar_shadow = scope.get(&name).is_some_and(|binding| {
            binding.flavor.rebinds() && flavor.rebinds() && !binding.ty.owner() && !ty.owner()
        });
        if matches!(
            name.as_str(),
            "Option" | "Result" | "Some" | "None" | "Ok" | "Err" | "Array" | "TryWriteResult"
        ) {
            return Err(error("prelude name cannot be shadowed"));
        }
        if self.locals >= MAX_LOCALS
            || (scope.contains_key(&name) && !scalar_shadow)
            || self.declarations.units[self.signature.unit]
                .imports
                .contains_key(&name)
        {
            return Err(error("duplicate, shadowed or excessive local"));
        }
        let index = self.locals;
        self.locals += 1;
        self.local_types.push(ty);
        scope.insert(
            name,
            Binding {
                ty,
                access,
                index,
                moved: false,
                moved_fields: HashSet::new(),
                task_result_consumed: false,
                flavor,
                loan_root,
                loan_expired: false,
                returned_read_loan: false,
            },
        );
        if let Some(audit) = &mut self.audit {
            audit.bind(index, ty, access, loan_root);
        }
        Ok(index)
    }
    fn local<'a>(scope: &'a Scope, name: &str) -> Result<&'a Binding, String> {
        let binding = scope
            .get(name)
            .ok_or_else(|| error(format!("unbound name {name}")))?;
        if binding.loan_expired {
            return Err(error(format!(
                "E_BORROW_ACROSS_SUSPENSION: local loan {name} is used after a potential suspension"
            )));
        }
        if binding.moved {
            return Err(error(format!("E_MOVED: use after move: {name}")));
        }
        Ok(binding)
    }
    // A lexical alias has no independent continuation lifetime proof. End
    // its loan at the park boundary. A later use fails, while a last use
    // before the boundary does not prevent subsequent owner operations.
    fn expire_local_loans(&mut self, scope: &mut Scope) -> Result<(), String> {
        if let Some(audit) = &mut self.audit {
            audit.park(scope, self.loan_control_depth != 0);
        }
        // The shallow statement joins distinguish terminating branches from
        // fallthrough, but do not yet carry separate break, continue, return
        // and exceptional edge states. Never expire a user loan within such
        // a region: an exiting arm could otherwise silently revive it.
        if self.loan_control_depth != 0
            && scope
                .iter()
                .any(|(name, binding)| binding.loan_root.is_some() && !name.starts_with("$array"))
        {
            return Err(error(
                "E_BORROW_ACROSS_SUSPENSION: local loan in repeating or exceptional control flow requires an explicit edge lifetime proof",
            ));
        }
        self.suspension_count += 1;
        for (name, binding) in scope.iter_mut() {
            // The generated for-of cursor is an internal, pinned traversal
            // of its owner. Its loan still prevents mutation or transfer.
            if binding.loan_root.is_some() && !name.starts_with("$array") {
                binding.loan_expired = true;
                binding.loan_root = None;
            }
        }
        // The awaited operation reports its failure when it resumes.
        if let Some(audit) = &mut self.audit {
            audit.may_throw(scope);
        }
        Ok(())
    }
    fn merge_loan_expiration(binding: &mut Binding, other: &Binding) {
        if other.loan_expired {
            binding.loan_expired = true;
            binding.loan_root = None;
        }
    }
    fn check_loop_loan(original: &Binding, after: &Binding) -> Result<(), String> {
        if !original.loan_expired && after.loan_expired {
            return Err(error(
                "E_BORROW_ACROSS_SUSPENSION: loop-carried local loan requires a fresh loan each iteration",
            ));
        }
        Ok(())
    }
    fn consume(&mut self, scope: &mut Scope, name: &str) -> Result<TypedValue, String> {
        if let (Some(audit), Some(binding)) = (&mut self.audit, scope.get(name)) {
            audit.take(binding);
        }
        let binding = Self::local(scope, name)?.clone();
        if !binding.ty.owner()
            || binding.access != Access::Own
            || !binding.moved_fields.is_empty()
            || self.temporary_loans.contains(&binding.index)
            || self
                .temporary_field_loans
                .iter()
                .any(|(root, _)| *root == binding.index)
            || self.temporary_exclusive.contains(&binding.index)
            || scope
                .values()
                .any(|other| other.loan_root == Some(binding.index))
        {
            return Err(error(
                "E_BORROW: take requires an owner without any active loans",
            ));
        }
        if self
            .capture_limit
            .is_some_and(|limit| binding.index < limit)
        {
            self.external_reads.insert(binding.index);
        }
        scope.get_mut(name).expect("checked binding").moved = true;
        self.record_exceptional_ownership(scope);
        let value = Value::Local(binding.index);
        if binding.flavor.rebinds()
            && let Some(schema) = self.declarations.byte_option_schema(binding.ty)
        {
            self.uses_nio = true;
            return Ok(self.cli_value(binding.ty, CliOp::ByteOptionTake(schema), vec![value]));
        }
        Ok(TypedValue::owned(binding.ty, value))
    }
    fn acquire_write(
        &mut self,
        scope: &Scope,
        mut value: TypedValue,
        previous_reads: &HashSet<usize>,
    ) -> Result<TypedValue, String> {
        if !value.writable || !value.ty.owner() || matches!(value.ty, Ty::Shared(_)) {
            // A borrowing formal or view cannot be upgraded to a writable
            // loan. A readonly owner or field instead lacks declared
            // referent mutability, independently of any outstanding loan.
            if value.place.is_some_and(|place| {
                scope
                    .values()
                    .any(|binding| binding.index == place && binding.access == Access::Read)
            }) {
                return Err(error(
                    "E_BORROW: a readonly loan cannot acquire exclusive authority",
                ));
            }
            return Err(error(
                "E_MUTABILITY: exclusive loan requires writable object authority",
            ));
        }
        if value.root.is_none() && value.access != Access::Own {
            return Err(error("exclusive loan has unresolved origin"));
        }
        if let Some(root) = value.root {
            if previous_reads.contains(&root)
                || self
                    .temporary_field_loans
                    .iter()
                    .any(|(owner, _)| *owner == root)
                || self.temporary_exclusive.contains(&root)
                || scope
                    .values()
                    .any(|other| other.loan_root == Some(root) && Some(other.index) != value.place)
            {
                return Err(error("E_BORROW: conflicting rooted mutable loan"));
            }
            self.temporary_loans.remove(&root);
            self.temporary_exclusive.insert(root);
        }
        value.access = Access::Write;
        Ok(value)
    }
    fn mutable_field(
        &self,
        receiver: &TypedValue,
        name: &str,
    ) -> Result<(usize, usize, Ty), String> {
        let Ty::Class(class) = receiver.ty else {
            return Err(error("field writer requires a nominal owner"));
        };
        let (index, field) = self.declarations.classes[class]
            .fields
            .iter()
            .enumerate()
            .find(|(_, field)| field.name == name)
            .ok_or_else(|| error("unknown mutable field"))?;
        if !field.mutable
            || (!field.public && self.signature.owner != Some(class))
            || (field.ty.owner()
                && !matches!(field.ty, Ty::Array(kind) if !self.declarations.array_element(kind).owner()))
        {
            return Err(error(
                "field is private, fixed, or requires owned replacement lowering",
            ));
        }
        Ok((class, index, field.ty))
    }
    fn array_get(
        &mut self,
        scope: &mut Scope,
        array: TypedValue,
        index: &Expr,
        projection: bool,
    ) -> Result<TypedValue, String> {
        let Ty::Array(kind) = array.ty else {
            return Err(error("indexed receiver must be Array"));
        };
        let element = self.declarations.array_element(kind);
        let index = self.expression(scope, index)?.expect(Ty::Int, false)?;
        if array.access == Access::Own && element.owner() {
            return Err(error("element loan from temporary Array"));
        }
        let mut value = TypedValue::borrowed(
            element,
            Value::ArrayGet(Box::new(array.value), Box::new(index)),
        );
        if element.owner() {
            value.root = array.root;
            value.place = array.place;
            value.writable = projection && array.writable && !matches!(element, Ty::Shared(_));
        }
        self.uses_arrays = true;
        Ok(value)
    }
    fn expression_expected(
        &mut self,
        scope: &mut Scope,
        expr: &Expr,
        expected: Option<Ty>,
    ) -> Result<TypedValue, String> {
        if matches!(expr, Expr::Name(name) if name == "None") {
            let Some(ty @ Ty::Option(_)) = expected else {
                return Err(error("None requires contextual Option type"));
            };
            return Ok(TypedValue::owned(
                ty,
                Value::Sum(
                    Declarations::sum_schema(ty).expect("Option schema"),
                    0,
                    None,
                ),
            ));
        }
        if let Expr::Call(callee, args) = expr
            && let Expr::Name(variant) = callee.as_ref()
            && matches!(variant.as_str(), "Some" | "Ok" | "Err")
        {
            let [payload] = args.as_slice() else {
                return Err(error("sum constructor arity"));
            };
            let (ty, tag, payload) = if variant == "Some" {
                let (ty, payload) = match expected {
                    Some(ty @ Ty::Option(_)) => {
                        let element = self.declarations.sum_payload(ty, true)?;
                        (
                            ty,
                            self.expression_expected(scope, payload, Some(element))?
                                .expect(element, element.owner())?,
                        )
                    }
                    Some(_) => return Err(error("Some requires Option context")),
                    None => {
                        let value = self.expression_expected(scope, payload, None)?;
                        if value.ty == Ty::Void {
                            return Err(error("void Some payload"));
                        }
                        let element = value.ty;
                        let ty = self.declarations.option_type(element);
                        (ty, value.expect(element, element.owner())?)
                    }
                };
                (ty, 1, payload)
            } else {
                let Some(ty @ Ty::Result(_)) = expected else {
                    return Err(error("Ok/Err require contextual Result type"));
                };
                let success = variant == "Ok";
                let element = self.declarations.sum_payload(ty, success)?;
                let value = self
                    .expression_expected(scope, payload, Some(element))?
                    .expect(element, element.owner())?;
                (ty, i64::from(success), value)
            };
            return Ok(TypedValue::owned(
                ty,
                Value::Sum(
                    Declarations::sum_schema(ty).expect("sum schema"),
                    tag,
                    Some(Box::new(payload)),
                ),
            ));
        }
        if let (Expr::List(items), Some(ty @ Ty::Array(kind))) = (expr, expected) {
            let element = self.declarations.array_element(kind);
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                values.push(
                    self.expression_expected(scope, item, Some(element))?
                        .expect(element, element.owner())?,
                );
            }
            self.uses_arrays = true;
            return Ok(TypedValue::owned(ty, Value::ArrayNew(values)));
        }
        if let Expr::Match(result, subject, arms) = expr {
            let result = match result {
                Some(ty) => Some(self.declarations.resolve_type(self.signature.unit, ty)?),
                None => expected,
            };
            let value = self.enum_value_match(scope, subject, arms, result)?;
            return match expected {
                Some(expected) => self.coerce(value, expected),
                None => Ok(value),
            };
        }
        if let Expr::Choose(condition, yes, no) = expr
            && expected.is_some()
        {
            return self.choose_expected(scope, condition, yes, no, expected);
        }
        let value = self.expression(scope, expr)?;
        if let Some(expected) = expected {
            self.coerce(value, expected)
        } else {
            Ok(value)
        }
    }
    fn choose_expected(
        &mut self,
        scope: &mut Scope,
        condition: &Expr,
        yes: &Expr,
        no: &Expr,
        expected: Option<Ty>,
    ) -> Result<TypedValue, String> {
        let condition = self.expression(scope, condition)?.expect(Ty::Bool, false)?;
        let mut alternate = scope.clone();
        let taken = self.state_taken.clone();
        let yes = self.expression_expected(scope, yes, expected)?;
        let yes_taken = std::mem::replace(&mut self.state_taken, taken);
        let no = self.expression_expected(&mut alternate, no, expected.or(Some(yes.ty)))?;
        let no_taken = std::mem::take(&mut self.state_taken);
        self.join_state_taken(yes_taken, false, no_taken, false)?;
        if yes.ty != no.ty
            || yes.access != no.access
            || (yes.ty.owner() && yes.access != Access::Own && yes.root != no.root)
        {
            return Err(error("conditional expression type/ownership mismatch"));
        }
        Self::check_request_join(scope, scope, &alternate)?;
        Self::merge_moves(scope, &alternate);
        Ok(TypedValue {
            ty: yes.ty,
            access: yes.access,
            root: if yes.root == no.root { yes.root } else { None },
            place: if yes.place == no.place {
                yes.place
            } else {
                None
            },
            writable: yes.writable && no.writable,
            value: Value::Choose(Box::new(condition), Box::new(yes.value), Box::new(no.value)),
        })
    }
    fn state_member(
        &self,
        receiver: &Expr,
        name: &str,
    ) -> Result<Option<(usize, Ty, bool)>, String> {
        let Some((binding, _)) = &self.state_guard else {
            return Ok(None);
        };
        if !matches!(receiver, Expr::Name(receiver_name) if receiver_name == binding) {
            return Ok(None);
        }
        let actor = self
            .signature
            .actor
            .ok_or_else(|| error("state guard outside actor"))?;
        let (index, field) = self.declarations.actors[actor]
            .fields
            .iter()
            .enumerate()
            .find(|(_, field)| field.name == name)
            .ok_or_else(|| error("unknown actor state field"))?;
        Ok(Some((index, field.ty, field.mutable)))
    }

    fn guard_expression_allowed(expr: &Expr) -> bool {
        match expr {
            Expr::Int(_) | Expr::Bool(_) | Expr::Text(_) | Expr::Name(_) => true,
            Expr::Member(receiver, _) => Self::guard_expression_allowed(receiver),
            Expr::Prefix(op, operand) => {
                matches!(op.as_str(), "!" | "not" | "-" | "copy!!")
                    && Self::guard_expression_allowed(operand)
            }
            Expr::Binary(_, left, right) => {
                Self::guard_expression_allowed(left) && Self::guard_expression_allowed(right)
            }
            Expr::Choose(condition, yes, no) => [condition, yes, no]
                .into_iter()
                .all(|value| Self::guard_expression_allowed(value)),
            _ => false,
        }
    }

    fn guard_statements_allowed(name: &str, body: &[Stmt]) -> bool {
        body.iter().all(|stmt| match stmt {
            Stmt::Set(Expr::Member(receiver, _), rhs) => {
                matches!(receiver.as_ref(), Expr::Name(binding) if binding == name)
                    && Self::guard_expression_allowed(rhs)
            }
            Stmt::Let(_, _, value, _) => Self::guard_expression_allowed(value),
            Stmt::If(condition, yes, no) => {
                Self::guard_expression_allowed(condition)
                    && Self::guard_statements_allowed(name, yes)
                    && Self::guard_statements_allowed(name, no)
            }
            _ => false,
        })
    }

    /// Declared (read, write) state effects of the callable being checked.
    fn state_effects(&self) -> (bool, bool) {
        let actor = self.signature.actor.expect("actor callable");
        let declared = &self.declarations.actors[actor];
        self.member_effects.unwrap_or_else(|| {
            if self.signature.name.starts_with("$actor_init_") {
                declared.init_effects
            } else if self.signature.name.starts_with("$actor_retire_") {
                declared.retire_effects
            } else {
                declared.receive_effects
            }
        })
    }

    fn lower_state_guard(
        &mut self,
        scope: &mut Scope,
        write: bool,
        name: &str,
        body: &[Stmt],
        result: Option<&Expr>,
    ) -> Result<TypedValue, String> {
        let generic = self
            .signature
            .actor
            .is_some_and(|actor| self.declarations.actors[actor].owned_state());
        if self.state_guard.is_some()
            || scope.contains_key(name)
            || name == "self"
            || (!generic
                && (!Self::guard_statements_allowed(name, body)
                    || result.is_some_and(|expr| !Self::guard_expression_allowed(expr))))
        {
            return Err(error("critical state loans cannot nest, escape or suspend"));
        }
        if self.signature.actor.is_none() {
            return Err(error("state guard outside actor"));
        }
        let effects = self.state_effects();
        if (write && !effects.1) || (!write && !effects.0) {
            return Err(error("critical state loan lacks the declared effect"));
        }
        self.state_guard = Some((name.to_owned(), write));
        self.state_taken.clear();
        let lowered = (|| {
            let mut guard_scope = scope.clone();
            let (instructions, returned) = self.statements(&mut guard_scope, body)?;
            if returned {
                return Err(error("critical state arm cannot return from receive"));
            }
            let output = match result {
                Some(value) => self.expression(&mut guard_scope, value)?,
                None => TypedValue::plain(Ty::Void, Value::Int(0)),
            };
            if !self.state_taken.is_empty() {
                return Err(error("critical state take requires slot reinitialization"));
            }
            if !matches!(
                output.ty,
                Ty::Void
                    | Ty::Int
                    | Ty::Bool
                    | Ty::Text
                    | Ty::ActorRef(_)
                    | Ty::Enum(_)
                    | Ty::Data(_)
            ) && (!generic || output.access != Access::Own)
            {
                return Err(error("critical state arm cannot leak borrowed state"));
            }
            Self::merge_moves(scope, &guard_scope);
            let ty = output.ty;
            let value = Value::StateGuard(instructions, Box::new(output.value));
            Ok(if ty.owner() {
                TypedValue::owned(ty, value)
            } else {
                TypedValue::plain(ty, value)
            })
        })();
        self.state_guard = None;
        self.state_taken.clear();
        lowered
    }

    fn named_lifetime_return(
        &mut self,
        scope: &mut Scope,
        expression: &Expr,
        contract: &NamedLifetimeContract,
    ) -> Result<Value, String> {
        if let Some(field) = &contract.inferred_field {
            let formal = &self.signature.params[0];
            if !matches!(expression, Expr::Member(receiver, name)
                if name == field && matches!(receiver.as_ref(), Expr::Name(origin) if *origin == formal.name))
            {
                return Err(error(
                    "E_LIFETIME: returned view is missing its exact input field",
                ));
            }
            let value = self.expression(scope, expression)?;
            if value.access != Access::Read || value.root != Some(0) || value.place != Some(0) {
                return Err(error(
                    "E_LIFETIME: returned field has no verified formal provenance",
                ));
            }
            return value.expect(contract.result.ty, false);
        }
        let Expr::Name(name) = expression else {
            return Err(error("E_LIFETIME: returned loan must name an input formal"));
        };
        let index = self
            .signature
            .params
            .iter()
            .position(|formal| formal.name == *name)
            .ok_or_else(|| error("E_LIFETIME: returned loan has no input origin"))?;
        let Some(origin) = contract.parameters[index] else {
            return Err(error("E_LIFETIME: returned value is not an input loan"));
        };
        if origin.lifetime != contract.result.lifetime || origin.ty != contract.result.ty {
            return Err(error(
                "E_LIFETIME: returned input does not match the declared result lifetime and type",
            ));
        }
        let value = self.expression(scope, expression)?;
        if value.access != Access::Read || value.root != Some(index) || value.place != Some(index) {
            return Err(error(
                "E_LIFETIME: returned loan is missing its exact formal provenance",
            ));
        }
        value.expect(contract.result.ty, false)
    }
    fn resolve_source_callable(
        &mut self,
        scope: &Scope,
        unit: usize,
        name: &str,
        args: &[Expr],
    ) -> Result<Option<usize>, String> {
        let key = (unit, name.to_owned(), args.len());
        if let Some(index) = self.declarations.function_names.get(&key) {
            return Ok(Some(*index));
        }
        let Some(dispatch) = self.declarations.generic_borrows.get(&key) else {
            return Ok(None);
        };
        let Some(Expr::Name(local)) = args.get(dispatch.first_type_argument) else {
            return Err(error(
                "E_LIFETIME: generic borrow specialization requires a stable nominal input",
            ));
        };
        if let (Some(audit), Some(binding)) = (&mut self.audit, scope.get(local))
            && (binding.moved || binding.loan_expired)
        {
            audit.read(binding);
        }
        let binding = Self::local(scope, local)?;
        let Ty::Class(class) = binding.ty else {
            return Err(error(
                "E_LIFETIME: generic borrow specialization requires a nominal class",
            ));
        };
        let index = dispatch.instances.get(&class).copied().ok_or_else(|| {
            error("E_LIFETIME: no checked generic borrow specialization for the input type")
        })?;
        Ok(Some(index))
    }

    fn named_lifetime_projection(
        &mut self,
        scope: &mut Scope,
        receiver: &Expr,
        field: &str,
    ) -> Result<Option<TypedValue>, String> {
        let Expr::Call(callee, args) = receiver else {
            return Ok(None);
        };
        let Expr::Name(name) = callee.as_ref() else {
            return Ok(None);
        };
        let Some(index) = self.resolve_source_callable(scope, self.signature.unit, name, args)?
        else {
            return Ok(None);
        };
        let signature = &self.declarations.functions[index];
        let Some(contract) = &signature.named_lifetime else {
            return Ok(None);
        };
        if contract.inferred_field.is_some() {
            // The inferred single-input field loan uses ordinary local
            // provenance and may be stored as a fixed read-only alias.
            return Ok(None);
        }
        if self.signature.owner.is_some()
            || self.signature.actor.is_some()
            || self.signature.routine
            || self.can_suspend()
            || self.signature.named_lifetime.is_some()
        {
            return Err(error(
                "E_LIFETIME: named lifetime invocation requires a synchronous top-level caller",
            ));
        }
        for (arg, formal) in args.iter().zip(&contract.parameters) {
            if let Some(borrow) = formal {
                let Expr::Name(local) = arg else {
                    return Err(error(
                        "E_LIFETIME: borrowed argument requires a bare stable owner local",
                    ));
                };
                if let (Some(audit), Some(binding)) = (&mut self.audit, scope.get(local))
                    && (binding.moved || binding.loan_expired)
                {
                    audit.read(binding);
                }
                let binding = Self::local(scope, local)?;
                if binding.access != Access::Own
                    || binding.ty != borrow.ty
                    || !binding.moved_fields.is_empty()
                    || binding.loan_root.is_some()
                {
                    return Err(error(
                        "E_LIFETIME: borrowed argument requires a live stable owner of the exact nominal type",
                    ));
                }
            } else if !matches!(arg, Expr::Bool(_) | Expr::Name(_)) {
                return Err(error(
                    "E_LIFETIME: bool selectors must be literals or locals",
                ));
            }
        }
        let Ty::Class(class) = contract.result.ty else {
            unreachable!()
        };
        let (field_index, selected) = self.declarations.classes[class]
            .fields
            .iter()
            .enumerate()
            .find(|(_, candidate)| candidate.name == field)
            .ok_or_else(|| error("E_LIFETIME: unknown immediate result field"))?;
        if !selected.public || selected.ty != Ty::Int {
            return Err(error(
                "E_LIFETIME: result permits only an immediate public int field read",
            ));
        }
        // Every borrowed argument is checked, including all possible origins
        // of the result lifetime. Its ordinary read loan remains active until
        // the statement boundary. The return is a real record handle used only
        // by this checked scalar projection; no owning value is available.
        let actuals = self.call_arguments(
            scope,
            args,
            &signature.params,
            false,
            Some(
                &contract
                    .parameters
                    .iter()
                    .flatten()
                    .map(|formal| {
                        formal.lifetime == contract.result.lifetime
                            && formal.ty == contract.result.ty
                    })
                    .collect::<Vec<_>>(),
            ),
            true,
        )?;
        Ok(Some(TypedValue::plain(
            Ty::Int,
            Value::Field(class, field_index, Box::new(Value::Call(index, actuals))),
        )))
    }
    fn expression(&mut self, scope: &mut Scope, expr: &Expr) -> Result<TypedValue, String> {
        self.expression_context(scope, expr, false)
    }

    // Only the syntactically direct operand of await may retain a shared
    // loan during a suspending helper call. Recursive expression evaluation
    // deliberately does not inherit this permission.
    fn expression_context(
        &mut self,
        scope: &mut Scope,
        expr: &Expr,
        immediately_awaited: bool,
    ) -> Result<TypedValue, String> {
        if let Some(audit) = &mut self.audit {
            audit.source_node();
            if !matches!(
                expr,
                Expr::Int(_)
                    | Expr::Bool(_)
                    | Expr::Text(_)
                    | Expr::Name(_)
                    | Expr::Member(..)
                    | Expr::Call(..)
                    | Expr::New(..)
                    | Expr::Prefix(..)
                    | Expr::Binary(..)
                    | Expr::Task(..)
            ) {
                audit.unsupported("expression outside bounded ownership observation");
            }
            if let Expr::Prefix(op, _) = expr
                && !matches!(
                    op.as_str(),
                    "borrow!" | "take!" | "await" | "copy!" | "!" | "not" | "-"
                )
            {
                audit.unsupported("prefix outside bounded ownership observation");
            }
            if let Expr::Call(callee, _) = expr
                && !matches!(callee.as_ref(), Expr::Name(_))
                && !matches!(callee.as_ref(), Expr::Member(receiver, method) if matches!(receiver.as_ref(), Expr::Name(name) if name == "process") && method == "sleep_async")
            {
                audit.unsupported("call outside bounded ownership observation");
            }
        }
        if let Some(value) = self.enum_literal(scope, expr)? {
            return Ok(value);
        }
        let result = match expr {
            Expr::Match(..) => return self.expression_expected(scope, expr, None),
            Expr::Type(_) => return Err(error("a generic type is not a value")),
            Expr::Early(operand) => {
                if self.can_suspend() {
                    return Err(error("bind the result of this postfix ? to a local first"));
                }
                let (code, value) = self.early_return(scope, operand)?;
                return Ok(TypedValue {
                    value: Value::Block(code, Box::new(value.value)),
                    ..value
                });
            }
            Expr::Variant(..) => unreachable!("resolved enum literal"),
            Expr::Int(n) => TypedValue::plain(Ty::Int, Value::Int(*n)),
            Expr::Bool(n) => TypedValue::plain(Ty::Bool, Value::Int(i64::from(*n))),
            Expr::Text(s) => TypedValue::plain(Ty::Text, Value::Text(s.clone())),
            Expr::Spawn(actor, args, capacity, selection) => {
                return self.generic_spawn(scope, actor, args, *capacity, *selection);
            }
            Expr::PipeBuffer(..) => {
                return Err(error("buffer must be connected into a typed actor pipe"));
            }
            Expr::Task(ty, body) => return self.generic_task(scope, ty, body),
            Expr::ChannelNew(ty, capacity) => return self.cli_channel_new(scope, ty, capacity),
            Expr::TryChannelWrite(channel, value) => {
                return self.cli_try_channel_write(scope, channel, value);
            }
            Expr::List(_) => return Err(error("a list literal needs a declared Array type here")),
            Expr::Lambda(..) | Expr::NamedArg(..) | Expr::Symbol(..) => {
                return Err(error("contextual stream factory argument required"));
            }
            Expr::SelectPlan(plan) => return self.cli_select_plan(scope, plan),
            Expr::SelectStatic(ty, arms) => return self.cli_select_static(scope, ty, arms),
            Expr::Name(name) => {
                if name == "None" {
                    return Err(error("None requires contextual Option type"));
                }
                if let (Some(audit), Some(binding)) = (&mut self.audit, scope.get(name)) {
                    audit.read(binding);
                }
                let local = Self::local(scope, name)?;
                if local.ty == Ty::MailToken {
                    return Err(error("ActorMail cannot be aliased or passed as a whole"));
                }
                if self
                    .signature
                    .actor
                    .is_some_and(|id| self.declarations.actors[id].pipe.is_some())
                    && matches!(local.ty, Ty::GenericMail(_) | Ty::ActorMailString)
                {
                    return Err(error(
                        "emitting ActorMail cannot be aliased or passed as a whole",
                    ));
                }
                if !local.moved_fields.is_empty() {
                    return Err(error("partially moved record used as whole"));
                }
                if self.capture_limit.is_some_and(|limit| local.index < limit) {
                    self.external_reads.insert(local.index);
                }
                let mut value = TypedValue::borrowed(local.ty, Value::Local(local.index));
                if local.ty.owner() {
                    let root = local.loan_root.unwrap_or(local.index);
                    if self.temporary_exclusive.contains(&root)
                        || scope.values().any(|other| {
                            other.loan_root == Some(root)
                                && other.access == Access::Write
                                && other.index != local.index
                        })
                    {
                        return Err(error("read conflicts with exclusive object loan"));
                    }
                    self.temporary_loans.insert(root);
                    value.root = Some(root);
                    value.place = Some(local.index);
                    value.writable = !matches!(local.ty, Ty::Shared(_))
                        && (local.access == Access::Write
                            || (local.access == Access::Own && local.flavor.writable()));
                }
                value
            }
            Expr::Member(receiver, name) => {
                if let Some(value) = self.named_lifetime_projection(scope, receiver, name)? {
                    return Ok(value);
                }
                if matches!(receiver.as_ref(), Expr::Name(alias) if alias == "stdio")
                    && name == "in"
                {
                    return Ok(self.cli_value(Ty::LineStream, CliOp::Stdin, vec![]));
                }
                if let Expr::Name(local) = receiver.as_ref()
                    && Self::local(scope, local).is_ok_and(|binding| binding.ty == Ty::SelectResult)
                {
                    if name == "index" {
                        let binding = Self::local(scope, local)?;
                        return Ok(TypedValue::plain(
                            Ty::Int,
                            Value::Field(
                                (SELECT_RESULT_SCHEMA - 1) as usize,
                                0,
                                Box::new(Value::Local(binding.index)),
                            ),
                        ));
                    }
                    return Err(error("SelectResult.value requires explicit take! transfer"));
                }
                if let Expr::Name(local) = receiver.as_ref()
                    && let Ok(binding) = Self::local(scope, local)
                    && let Ty::EnumCase(id, ordinal) = binding.ty
                {
                    return self.enum_case_member(id, ordinal, binding.index, name);
                }
                if let Some(value) = self.pipe_mail_member(scope, receiver, name, false)? {
                    return Ok(value);
                }
                if let Some(value) = self.mail_member(scope, receiver, name)? {
                    return Ok(value);
                }
                if let Some((index, ty, mutable)) = self.state_member(receiver, name)? {
                    if self
                        .signature
                        .actor
                        .is_some_and(|id| self.declarations.actors[id].owned_state())
                    {
                        return self.generic_state_read(index, ty, mutable);
                    }
                    if ty == Ty::Text {
                        return Err(error(
                            "String state must be copied out of the critical loan",
                        ));
                    }
                    return Ok(self.http_value(
                        ty,
                        HttpOp::StateReadScalar,
                        vec![Value::Int(index as i64)],
                    ));
                }
                let direct = if let Expr::Name(local) = receiver.as_ref() {
                    Self::local(scope, local)
                        .ok()
                        .filter(|b| matches!(b.ty, Ty::Class(_)))
                        .cloned()
                } else {
                    None
                };
                let receiver = if let Some(binding) = &direct
                    && !binding.moved_fields.is_empty()
                {
                    let root = binding.loan_root.unwrap_or(binding.index);
                    if self.temporary_exclusive.contains(&root)
                        || scope.values().any(|other| {
                            other.loan_root == Some(root)
                                && other.access == Access::Write
                                && other.index != binding.index
                        })
                    {
                        return Err(error("read conflicts with exclusive object loan"));
                    }
                    self.temporary_loans.insert(root);
                    let mut value = TypedValue::borrowed(binding.ty, Value::Local(binding.index));
                    value.root = Some(root);
                    value.place = Some(binding.index);
                    value.writable = binding.access == Access::Write
                        || (binding.access == Access::Own && binding.flavor.writable());
                    value
                } else {
                    self.expression(scope, receiver)?
                };
                if receiver.ty.http_receiver() {
                    return self.http_member(receiver, name);
                }
                if let Ty::UnionMail(union) = receiver.ty {
                    if name != "value" {
                        return Err(error("unknown union ActorMail member"));
                    }
                    return Ok(TypedValue::borrowed(Ty::Union(union), receiver.value));
                }
                if let Ty::GenericMail(class) = receiver.ty {
                    if name != "value" {
                        return Err(error("unknown ActorMail member"));
                    }
                    return Ok(TypedValue::borrowed(
                        Ty::Class(class),
                        Value::Field((MAIL_SCHEMA - 1) as usize, 1, Box::new(receiver.value)),
                    ));
                }
                if receiver.ty == Ty::Text && name == "length" {
                    return Ok(TypedValue::plain(
                        Ty::Int,
                        Value::TextLength(Box::new(receiver.value)),
                    ));
                }
                if matches!(receiver.ty, Ty::Channel(_)) && name == "depth" {
                    return self.cli_channel_depth(receiver);
                }
                if matches!(receiver.ty, Ty::Array(_)) && name == "size" {
                    self.uses_arrays = true;
                    return Ok(TypedValue::plain(
                        Ty::Int,
                        Value::ArraySize(Box::new(receiver.value)),
                    ));
                }
                if self.declarations.is_report(receiver.ty) {
                    let what = match name.as_str() {
                        "count" => 1,
                        "admitted_count" => 2,
                        _ => return Err(error("unknown DeliveryReport member")),
                    };
                    return self.report_read(Ty::Int, receiver.value, what, Value::Int(0));
                }
                if receiver.ty == Ty::SendAck && name == "sequence" {
                    return Ok(TypedValue::plain(Ty::Int, receiver.value));
                }
                if matches!(
                    receiver.ty,
                    Ty::Error | Ty::IoError | Ty::DbError | Ty::SendError
                ) {
                    let (field, ty) = match name.as_str() {
                        "code" => (0, Ty::Int),
                        "message" => (1, Ty::Text),
                        _ => return Err(error("unknown Error field")),
                    };
                    return Ok(TypedValue::plain(
                        ty,
                        Value::Field(
                            (match receiver.ty {
                                Ty::IoError => IO_ERROR_SCHEMA,
                                Ty::DbError => DB_ERROR_SCHEMA,
                                Ty::SendError => SEND_ERROR_SCHEMA,
                                _ => ERROR_SCHEMA,
                            } - 1) as usize,
                            field,
                            Box::new(receiver.value),
                        ),
                    ));
                }
                let class = match receiver.ty {
                    Ty::Class(id) | Ty::Shared(id) => id,
                    _ => return Err(error("field receiver must be nominal")),
                };
                let (index, field) = self.declarations.classes[class]
                    .fields
                    .iter()
                    .enumerate()
                    .find(|(_, field)| field.name == *name)
                    .ok_or_else(|| error(format!("unknown field {name}")))?;
                if direct
                    .as_ref()
                    .is_some_and(|binding| binding.moved_fields.contains(&index))
                {
                    return Err(error("use after field move"));
                }
                if !field.public && self.signature.owner != Some(class) {
                    return Err(error("private field"));
                }
                if receiver.access == Access::Own && field.ty.owner() {
                    return Err(error(
                        "E_BORROW_AMBIGUOUS: loan from temporary record projection",
                    ));
                }
                let mut value = TypedValue::borrowed(
                    field.ty,
                    if field.ty == Ty::Text {
                        Value::TextField(class, index, Box::new(receiver.value))
                    } else {
                        Value::Field(class, index, Box::new(receiver.value))
                    },
                );
                if field.ty.owner() {
                    value.root = receiver.root;
                    value.place = receiver.place;
                    value.writable = receiver.writable
                        && field.writable_ref
                        && !matches!(field.ty, Ty::Shared(_));
                }
                value
            }
            Expr::Index(array, index) => {
                let array = self.expression(scope, array)?;
                if let Ty::Product(product) = array.ty {
                    let (element, count) = self.declarations.product_types.borrow()[product];
                    let index = self.expression(scope, index)?.expect(Ty::Int, false)?;
                    TypedValue::plain(
                        element,
                        Value::ProductIndex(
                            Declarations::product_schema(product),
                            count,
                            Box::new(array.value),
                            Box::new(index),
                        ),
                    )
                } else {
                    self.array_get(scope, array, index, true)?
                }
            }
            Expr::New(ty, arguments) => {
                let ty = self.declarations.resolve_type(self.signature.unit, ty)?;
                if matches!(ty, Ty::Array(_)) {
                    if !arguments.is_empty() {
                        return Err(error("Array constructor requires no arguments"));
                    }
                    self.uses_arrays = true;
                    return Ok(TypedValue::owned(ty, Value::ArrayNew(Vec::new())));
                }
                if ty == Ty::Error {
                    let [message] = arguments.as_slice() else {
                        return Err(error("Error constructor requires one String"));
                    };
                    let message = self.expression(scope, message)?.expect(Ty::Text, false)?;
                    return Ok(TypedValue::owned(
                        ty,
                        Value::Product(ERROR_SCHEMA, vec![Value::Int(0), message]),
                    ));
                }
                let Ty::Class(class) = ty else {
                    return Err(error("new requires nominal class"));
                };
                if let Some(constructor) = self.declarations.constructors.get(&class).copied() {
                    let signature = &self.declarations.functions[constructor];
                    if !signature.public && self.signature.owner != Some(class) {
                        return Err(error("private explicit constructor"));
                    }
                    if arguments.len() != signature.params.len() {
                        return Err(error("explicit constructor arity"));
                    }
                    let values = self.call_arguments(
                        scope,
                        arguments,
                        &signature.params,
                        false,
                        None,
                        true,
                    )?;
                    return Ok(TypedValue::owned(ty, Value::Call(constructor, values)));
                }
                let fields = self.declarations.classes[class].fields.clone();
                let expected = fields.iter().filter(|f| f.init.is_none()).count();
                if arguments.len() != expected {
                    return Err(error("constructor arity mismatch"));
                }
                let mut actuals = arguments.iter();
                let mut values = Vec::new();
                let mutable_mask = fields
                    .iter()
                    .enumerate()
                    .fold(0u64, |mask, (index, field)| {
                        if field.mutable {
                            mask | (1 << index)
                        } else {
                            mask
                        }
                    });
                for field in fields {
                    let value = if let Some(initial) = field.init {
                        match initial {
                            // Declaration checking has already resolved the element
                            // type in the owning class's module and checked arity.
                            // Re-resolving its syntax in the caller's module would
                            // incorrectly require imports of private element types.
                            Expr::New(..) if matches!(field.ty, Ty::Array(_)) => {
                                self.uses_arrays = true;
                                TypedValue::owned(field.ty, Value::ArrayNew(Vec::new()))
                            }
                            Expr::New(..) if matches!(field.ty, Ty::Class(_)) => {
                                self.expression(scope, &initial)?
                            }
                            Expr::Int(_) | Expr::Bool(_) | Expr::Text(_) | Expr::ChannelNew(..) => {
                                self.expression(scope, &initial)?
                            }
                            Expr::Prefix(ref op, ref operand)
                                if op == "-" && matches!(operand.as_ref(), Expr::Int(_)) =>
                            {
                                self.expression(scope, &initial)?
                            }
                            _ => return Err(error("unsupported default field initializer")),
                        }
                    } else {
                        self.expression_expected(
                            scope,
                            actuals.next().expect("checked arity"),
                            Some(field.ty),
                        )?
                    };
                    values.push(self.expect_value(value, field.ty, true)?);
                }
                TypedValue::owned(ty, Value::New(class, mutable_mask, values))
            }
            Expr::Prefix(op, operand) => match op.as_str() {
                "copy!!" => {
                    let Expr::Member(receiver, name) = operand.as_ref() else {
                        return Err(error("copy!! in native state requires a String field loan"));
                    };
                    let Some((index, Ty::Text, _)) = self.state_member(receiver, name)? else {
                        return Err(error("copy!! requires actor String state"));
                    };
                    self.http_value(
                        Ty::Text,
                        HttpOp::StateReadText,
                        vec![Value::Int(index as i64)],
                    )
                }
                "await" => return self.await_value(scope, operand),
                "readch" => return self.cli_read(scope, operand),
                "try readch" => return self.cli_try_read(scope, operand),
                "stop!" => return self.generic_stop(scope, operand),
                "trap!" => {
                    let value = self.expression(scope, operand)?;
                    if let Value::Cli(CliOp::ChannelTryRead(option), args) = value.value {
                        let ty = self.declarations.result_type(value.ty, Ty::Error);
                        return Ok(self.cli_value(
                            ty,
                            CliOp::ChannelTryReadResult(
                                option,
                                Declarations::sum_schema(ty).unwrap(),
                            ),
                            args,
                        ));
                    }
                    if let Value::Http(HttpOp::ClientTakeBody, args) = value.value {
                        let ty = self.declarations.result_type(Ty::HttpClientBody, Ty::Error);
                        return Ok(self.http_value(
                            ty,
                            HttpOp::ClientTakeBodyResult(Declarations::sum_schema(ty).unwrap()),
                            args,
                        ));
                    }
                    if matches!(&value.value, Value::Await(_, pending) if matches!(pending.as_ref(), Value::Cli(CliOp::ChannelRead | CliOp::ChannelWrite, _)))
                    {
                        self.uses_channel_probe = true;
                    }
                    if !matches!(value.value, Value::Await(..)) {
                        return Err(error("trap! requires awaited result"));
                    }
                    let ty = self.declarations.result_type(value.ty, Ty::Error);
                    return Ok(TypedValue::owned(
                        ty,
                        Value::TrapAwait(
                            Declarations::sum_schema(ty).unwrap(),
                            Box::new(value.value),
                        ),
                    ));
                }
                "take!" => {
                    if let Expr::Member(receiver, name) = operand.as_ref()
                        && let Some(value) = self.pipe_mail_member(scope, receiver, name, true)?
                    {
                        return Ok(value);
                    }

                    if let Expr::Member(receiver, field) = operand.as_ref()
                        && let Some((index, ty, mutable)) = self.state_member(receiver, field)?
                    {
                        return self.generic_state_take(index, ty, mutable);
                    }
                    if let Expr::Member(receiver, field) = operand.as_ref()
                        && let Expr::Name(name) = receiver.as_ref()
                        && field == "value"
                        && Self::local(scope, name)
                            .is_ok_and(|binding| binding.ty == Ty::SelectResult)
                    {
                        let selected = self.consume(scope, name)?;
                        let (result, _, _) = self.cli_line_type();
                        return Ok(TypedValue::owned(
                            result,
                            Value::Field(
                                (SELECT_RESULT_SCHEMA - 1) as usize,
                                1,
                                Box::new(selected.value),
                            ),
                        ));
                    }
                    if let Expr::Member(receiver, field) = operand.as_ref()
                        && let Expr::Name(name) = receiver.as_ref()
                        && let Ty::Class(class) = Self::local(scope, name)?.ty
                    {
                        let fields = &self.declarations.classes[class].fields;
                        let (index, field) = fields
                            .iter()
                            .enumerate()
                            .find(|(_, f)| f.name == *field)
                            .ok_or_else(|| error("unknown moved field"))?;
                        let binding = Self::local(scope, name)?;
                        if !field.ty.owner()
                            || (!field.public && self.signature.owner != Some(class))
                            || binding.access != Access::Own
                            || binding.moved_fields.contains(&index)
                            || self.temporary_loans.contains(&binding.index)
                            || self.temporary_exclusive.contains(&binding.index)
                            || self.temporary_field_loans.contains(&(binding.index, index))
                            || scope
                                .values()
                                .any(|other| other.loan_root == Some(binding.index))
                        {
                            return Err(error(
                                "field move requires exclusive disjoint owner projection",
                            ));
                        }
                        let ty = field.ty;
                        let owner = Value::Local(binding.index);
                        scope.get_mut(name).unwrap().moved_fields.insert(index);
                        self.record_exceptional_ownership(scope);
                        return Ok(TypedValue::owned(
                            ty,
                            Value::Field(class, index, Box::new(owner)),
                        ));
                    }
                    let Expr::Name(name) = operand.as_ref() else {
                        return Err(error("take requires a local owner place"));
                    };
                    self.consume(scope, name)?
                }
                "share!" => {
                    let mut inner = match operand.as_ref() {
                        Expr::Name(name)
                            if matches!(Self::local(scope, name)?.ty, Ty::Class(_)) =>
                        {
                            self.consume(scope, name)?
                        }
                        _ => self.expression(scope, operand)?,
                    };
                    let class = match inner.ty {
                        Ty::Shared(class) => class,
                        Ty::Class(class) => {
                            if inner.access != Access::Own {
                                let Expr::Name(name) = operand.as_ref() else {
                                    return Err(error("share requires a unique owner"));
                                };
                                inner = self.consume(scope, name)?;
                            }
                            class
                        }
                        _ => return Err(error("share requires a nominal object")),
                    };
                    if !self.declarations.frozen(class) {
                        return Err(error("Shared payload must be deeply immutable"));
                    }
                    TypedValue::owned(Ty::Shared(class), inner.value)
                }
                "borrow!" => {
                    let before = self.temporary_loans.clone();
                    let mut inner = self.expression(scope, operand)?;
                    if let Expr::Member(receiver, field) = operand.as_ref()
                        && let Expr::Name(name) = receiver.as_ref()
                        && let Ok(binding) = Self::local(scope, name)
                        && binding.access == Access::Own
                        && let Ty::Class(class) = binding.ty
                        && let Some(root) = inner.root
                        && let Some(index) = self.declarations.classes[class]
                            .fields
                            .iter()
                            .position(|f| f.name == *field)
                        && !before.contains(&root)
                    {
                        self.temporary_loans.remove(&root);
                        self.temporary_field_loans.insert((root, index));
                    }
                    if !inner.ty.owner() {
                        return Err(error("borrow requires an object"));
                    }
                    inner.access = Access::Read;
                    inner.writable = false;
                    inner
                }
                "borrow! mut" | "mut" => {
                    let before = self.temporary_loans.clone();
                    let inner = self.expression(scope, operand)?;
                    self.acquire_write(scope, inner, &before)?
                }
                "copy!" => {
                    let inner = self.expression(scope, operand)?;
                    if inner.ty.owner() {
                        return Err(error("object copy requires typed copy lowering"));
                    }
                    inner
                }
                "!" | "not" => TypedValue::plain(
                    Ty::Bool,
                    Value::Unary(
                        Unary::Not,
                        Box::new(self.expression(scope, operand)?.expect(Ty::Bool, false)?),
                    ),
                ),
                "-" => TypedValue::plain(
                    Ty::Int,
                    Value::Unary(
                        Unary::Negate,
                        Box::new(self.expression(scope, operand)?.expect(Ty::Int, false)?),
                    ),
                ),
                "~" => TypedValue::plain(
                    Ty::Int,
                    Value::Binary(
                        Binary::BitXor,
                        Box::new(self.expression(scope, operand)?.expect(Ty::Int, false)?),
                        Box::new(Value::Int(-1)),
                    ),
                ),
                _ => return Err(error("mutable loan or unsupported prefix")),
            },
            Expr::Binary(op, left, right) => {
                if op == "pipe" {
                    return self.actor_pipe_graph(scope, left, right);
                }
                if op == "|>" {
                    return self.stream_pipe(scope, left, right);
                }
                let short_circuit = matches!(op.as_str(), "&&" | "and" | "||" | "or");
                let before_reads = self.temporary_loans.clone();
                let before_writes = self.temporary_exclusive.clone();
                let lhs = self.expression(scope, left)?;
                if short_circuit && lhs.ty == Ty::Bool {
                    // A completed boolean arm cannot carry its call-scoped
                    // receiver loan into the later short-circuit arm. Keep
                    // only loans already held by the enclosing expression.
                    self.temporary_loans = before_reads;
                    self.temporary_exclusive = before_writes;
                }
                let before_right = scope.clone();
                let audit_paths = if matches!(op.as_str(), "&&" | "and" | "||" | "or") {
                    self.audit.as_mut().map(|audit| {
                        let (right, skip) = audit.split();
                        audit.enter(right);
                        skip
                    })
                } else {
                    None
                };
                let taken = self.state_taken.clone();
                let rhs = self.expression(scope, right)?;
                if short_circuit && self.state_taken != taken {
                    return Err(error(
                        "critical state take must agree on every continuing branch",
                    ));
                }
                if let (Some(audit), Some(skip)) = (&mut self.audit, audit_paths) {
                    let right = audit.leave_branch(scope, &before_right);
                    audit.enter(skip);
                    let skipped = audit.leave_branch(&before_right, &before_right);
                    audit.join(right, skipped);
                }
                if lhs.ty != rhs.ty {
                    return Err(error("binary operand type mismatch"));
                }
                if let ("==" | "eq" | "!=" | "neq", Ty::Data(id)) = (op.as_str(), lhs.ty) {
                    let equal = matches!(op.as_str(), "==" | "eq");
                    return self.enum_equality(id, equal, lhs.value, rhs.value);
                }
                let (operation, ty) = match (op.as_str(), lhs.ty) {
                    ("is", Ty::Shared(_)) => (Binary::Eq, Ty::Bool),
                    ("==" | "eq", Ty::Int | Ty::Bool | Ty::Enum(_)) => (Binary::Eq, Ty::Bool),
                    ("!=" | "neq", Ty::Int | Ty::Bool | Ty::Enum(_)) => (Binary::Ne, Ty::Bool),
                    ("==" | "eq", Ty::Text) => (Binary::TextEq, Ty::Bool),
                    ("!=" | "neq", Ty::Text) => (Binary::TextNe, Ty::Bool),
                    ("+", Ty::Text) => (Binary::Concat, Ty::Text),
                    ("+", Ty::Int) => (Binary::Add, Ty::Int),
                    ("-", Ty::Int) => (Binary::Sub, Ty::Int),
                    ("*", Ty::Int) => (Binary::Mul, Ty::Int),
                    ("/", Ty::Int) => (Binary::Div, Ty::Int),
                    ("&", Ty::Int) => (Binary::BitAnd, Ty::Int),
                    ("^^", Ty::Int) => (Binary::BitXor, Ty::Int),
                    ("<<<", Ty::Int) => (Binary::ShiftLeft, Ty::Int),
                    (">>>", Ty::Int) => (Binary::LogicalShiftRight, Ty::Int),
                    ("ashr", Ty::Int) => (Binary::ArithmeticShiftRight, Ty::Int),
                    ("<", Ty::Int) => (Binary::Lt, Ty::Bool),
                    ("<=", Ty::Int) => (Binary::Le, Ty::Bool),
                    (">", Ty::Int) => (Binary::Gt, Ty::Bool),
                    (">=", Ty::Int) => (Binary::Ge, Ty::Bool),
                    ("&&" | "and", Ty::Bool) => (Binary::And, Ty::Bool),
                    ("||" | "or", Ty::Bool) => (Binary::Or, Ty::Bool),
                    _ => return Err(error(format!("invalid operator {op} for {:?}", lhs.ty))),
                };
                if matches!(operation, Binary::And | Binary::Or) {
                    Self::merge_moves(scope, &before_right);
                }
                TypedValue::plain(
                    ty,
                    Value::Binary(operation, Box::new(lhs.value), Box::new(rhs.value)),
                )
            }
            Expr::Choose(condition, yes, no) => {
                self.choose_expected(scope, condition, yes, no, None)?
            }
            Expr::StateGuard(write, name, body, value) => {
                self.lower_state_guard(scope, *write, name, body, value.as_deref())?
            }
            Expr::Sleep(duration) => {
                if self.signature.actor.is_none()
                    || !self.can_suspend()
                    || self.state_guard.is_some()
                {
                    return Err(error(
                        "sleep requires a suspendable actor segment outside critical state",
                    ));
                }
                if self.mail_actor().is_some() {
                    self.mail_sleep(*duration)
                } else {
                    let future = self.declarations.future_type(Ty::Void);
                    self.http_value(future, HttpOp::Sleep, vec![Value::Int(*duration)])
                }
            }
            Expr::Call(callee, args) => {
                if matches!(callee.as_ref(), Expr::Name(name) if matches!(name.as_str(), "Some" | "Ok" | "Err"))
                {
                    return self.expression_expected(scope, expr, None);
                }
                self.call(scope, callee, args, immediately_awaited)?
            }
        };
        if result.ty == Ty::Text {
            self.uses_text = true;
        }
        if matches!(result.ty, Ty::Array(_)) {
            self.uses_arrays = true;
        }
        if let Ty::Shared(class) = result.ty
            && !self.declarations.frozen(class)
        {
            return Err(error("mutable Shared payload"));
        }
        Ok(result)
    }
    fn static_owner(&self, scope: &Scope, receiver: &Expr) -> Result<Option<usize>, String> {
        let current = self.signature.unit;
        match receiver {
            Expr::Name(name) if !scope.contains_key(name) => Ok(self
                .declarations
                .class_names
                .get(&(current, name.clone()))
                .copied()),
            Expr::Member(module, name) => {
                let Expr::Name(alias) = module.as_ref() else {
                    return Ok(None);
                };
                let Some(unit) = self.declarations.units[current].imports.get(alias) else {
                    return Ok(None);
                };
                let Some(class) = self
                    .declarations
                    .class_names
                    .get(&(*unit, name.clone()))
                    .copied()
                else {
                    return Ok(None);
                };
                if !self.declarations.classes[class].public {
                    return Err(error("private static class"));
                }
                Ok(Some(class))
            }
            _ => Ok(None),
        }
    }
    fn actor_member_call(
        &mut self,
        scope: &mut Scope,
        name: &str,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        let actor = self
            .signature
            .actor
            .ok_or_else(|| error("actor member outside actor"))?;
        let (member, effects) = self.declarations.actors[actor]
            .members
            .iter()
            .find(|(member, _)| member.name == name && member.params.len() == args.len())
            .cloned()
            .ok_or_else(|| error(format!("unknown actor member {name}")))?;
        if self.state_guard.is_some()
            || (member.suspends && !self.can_suspend())
            || self.actor_member_stack.iter().any(|entry| entry == name)
        {
            return Err(error(
                "actor member suspension or recursive call is not admitted",
            ));
        }
        let result_ty = self
            .declarations
            .resolve_type(self.signature.unit, &member.result)?;
        let generic = self.declarations.actors[actor].owned_state();
        if !generic && !matches!(result_ty, Ty::Void | Ty::Bool | Ty::Int | Ty::Text) {
            return Err(error(
                "native actor member currently requires scalar result",
            ));
        }
        let mut member_scope = Scope::new();
        let mut prefix = Vec::new();
        for (param, arg) in member.params.iter().zip(args) {
            let ty = self
                .declarations
                .resolve_type(self.signature.unit, &param.ty)?;
            if (!generic && ty.owner())
                || (param.loan != Loan::Default && (!generic || param.loan != Loan::Take))
            {
                return Err(error(
                    "native actor member currently requires scalar parameters",
                ));
            }
            let value = self
                .expression_expected(scope, arg, Some(ty))?
                .expect(ty, ty.owner())?;
            let slot = self.bind(
                &mut member_scope,
                param.name.clone(),
                ty,
                if ty.owner() {
                    Access::Own
                } else {
                    Access::Copy
                },
                BindingFlavor::Read,
                None,
            )?;
            prefix.push(Instruction::Let(slot, value));
        }
        self.actor_member_stack.push(name.to_owned());
        let previous_effects = self.member_effects.replace(effects);
        let previous_suspend = self.member_suspends.replace(member.suspends);
        let lowered = (|| {
            let mut body = member.body;
            let result = match body.last() {
                Some(Stmt::Return(_)) => match body.pop().unwrap() {
                    Stmt::Return(value) => value,
                    _ => unreachable!(),
                },
                _ => None,
            };
            let (mut instructions, returned) = self.statements(&mut member_scope, &body)?;
            if returned {
                return Err(error(
                    "actor member native profile requires terminal local return",
                ));
            }
            prefix.append(&mut instructions);
            let value = match result {
                Some(value) => self
                    .expression_expected(&mut member_scope, &value, Some(result_ty))?
                    .expect(result_ty, result_ty.owner())?,
                None if result_ty == Ty::Void => Value::Int(0),
                None => return Err(error("actor member missing return")),
            };
            let value = Value::ActorInline(prefix, Box::new(value));
            Ok(if result_ty.owner() {
                TypedValue::owned(result_ty, value)
            } else {
                TypedValue::plain(result_ty, value)
            })
        })();
        self.member_effects = previous_effects;
        self.member_suspends = previous_suspend;
        self.actor_member_stack.pop();
        if member.suspends {
            self.expire_local_loans(scope)?;
        }
        lowered
    }

    fn call(
        &mut self,
        scope: &mut Scope,
        callee: &Expr,
        args: &[Expr],
        immediately_awaited: bool,
    ) -> Result<TypedValue, String> {
        let unit = self.signature.unit;
        // A completed ordinary call cannot retain a caller-side argument loan.
        // Preserve any earlier enclosing-expression loans and only release
        // the new receiver/argument loans after a non-borrowed result.
        let enclosing_reads = self.temporary_loans.clone();
        let enclosing_fields = self.temporary_field_loans.clone();
        let enclosing_writes = self.temporary_exclusive.clone();
        if matches!(callee,Expr::Name(name) if name=="emit") {
            return self.pipe_emit(scope, args);
        }
        if let Some(value) = self.target_call(scope, callee, args)? {
            return Ok(value);
        }
        if let Some(value) = self.stream_global(scope, callee, args)? {
            return Ok(value);
        }
        if let Some(method) = self.mail_method_callee(callee, args.len())? {
            return self.call(scope, &method, args, immediately_awaited);
        }
        if let Expr::Name(name) = callee
            && let Some(actor) = self.signature.actor
            && self.declarations.actors[actor]
                .members
                .iter()
                .any(|(member, _)| member.name == *name && member.params.len() == args.len())
        {
            return self.actor_member_call(scope, name, args);
        }
        if let Some(value) = self.nio_global(scope, callee, args)? {
            return Ok(value);
        }
        if let Some(value) = self.cli_global(scope, callee, args)? {
            return Ok(value);
        }
        if matches!(callee, Expr::Name(name) if name == "tuple")
            || matches!(callee, Expr::Member(root,method) if matches!(root.as_ref(),Expr::Name(name) if name=="Tuple") && method=="of")
        {
            if args.is_empty() || args.len() > MAX_FIELDS {
                return Err(error("native Copy tuple arity"));
            }
            let mut values = Vec::new();
            let mut element = None;
            for arg in args {
                let value = self.expression(scope, arg)?;
                if !matches!(value.ty, Ty::Int | Ty::Bool | Ty::Text)
                    || element.is_some_and(|ty| ty != value.ty)
                {
                    return Err(error(
                        "native dynamic tuple indexing requires homogeneous Copy scalars",
                    ));
                }
                element = Some(value.ty);
                values.push(value.value);
            }
            let ty = self
                .declarations
                .product_type(element.unwrap(), values.len());
            let Ty::Product(product) = ty else {
                unreachable!()
            };
            return Ok(TypedValue::plain(
                ty,
                Value::Product(Declarations::product_schema(product), values),
            ));
        }
        if matches!(callee, Expr::Name(name) if name == "to_string") {
            if args.len() != 1 {
                return Err(error("to_string arity"));
            }
            let value = self.expression(scope, &args[0])?;
            if value.ty == Ty::Text {
                return Ok(value);
            }
            if !matches!(value.ty, Ty::Int | Ty::Bool) {
                return Err(error("to_string requires scalar value"));
            }
            self.uses_text = true;
            return Ok(TypedValue::plain(
                Ty::Text,
                Value::ToText(value.ty, Box::new(value.value)),
            ));
        }
        let mut actuals = Vec::new();
        let index = match callee {
            Expr::Name(name) => self
                .resolve_source_callable(scope, unit, name, args)?
                .ok_or_else(|| error(format!("unknown function or arity {name}")))?,
            Expr::Member(receiver, name) => {
                if matches!(receiver.as_ref(), Expr::Name(module) if module == "process")
                    && !scope.contains_key("process")
                    && !self.declarations.units[unit]
                        .imports
                        .contains_key("process")
                {
                    if !args.is_empty() || self.state_guard.is_some() {
                        return Err(error("process prelude arity or critical state loan"));
                    }
                    let (op, ty) = match name.as_str() {
                        "unique_id" => (ProcessOp::UniqueId, Ty::Text),
                        "monotonic_ns" => (ProcessOp::MonotonicNs, Ty::Int),
                        "unix_ms" => (ProcessOp::UnixMs, Ty::Int),
                        _ => return Err(error("unsupported process prelude operation")),
                    };
                    self.uses_process = true;
                    self.uses_text |= ty == Ty::Text;
                    return Ok(TypedValue::plain(ty, Value::Process(op)));
                }
                if matches!(receiver.as_ref(), Expr::Name(alias) if self.declarations.units[unit].imports.get(alias).is_some_and(|id|self.declarations.units[*id].provider == Some(cli::Provider::HttpClient)))
                {
                    return self.http_client_global(scope, name, args);
                }
                if matches!(receiver.as_ref(), Expr::Name(module) if module == "Integer")
                    && !scope.contains_key("Integer")
                    && !self.declarations.units[unit]
                        .imports
                        .contains_key("Integer")
                    && !self
                        .declarations
                        .class_names
                        .contains_key(&(unit, "Integer".into()))
                {
                    let op = match name.as_str() {
                        "div_trunc" => Binary::Div,
                        "rem" => Binary::Rem,
                        "mod" => Binary::Mod,
                        _ => return Err(error(format!("unsupported Integer.{name}"))),
                    };
                    let [left, right] = args else {
                        return Err(error(format!("Integer.{name} takes two arguments")));
                    };
                    let left = self.expression(scope, left)?.expect(Ty::Int, false)?;
                    let right = self.expression(scope, right)?.expect(Ty::Int, false)?;
                    return Ok(TypedValue::plain(
                        Ty::Int,
                        Value::Binary(op, Box::new(left), Box::new(right)),
                    ));
                }
                if matches!(receiver.as_ref(), Expr::Name(alias) if alias == "http") {
                    return self.http_global(scope, name, args);
                }
                if matches!(receiver.as_ref(), Expr::Name(alias) if alias == "self")
                    && name == "end"
                    && self.signature.actor.is_some()
                {
                    return self.actor_end(args);
                }
                if matches!(receiver.as_ref(), Expr::Name(alias) if alias == "self")
                    && self.signature.actor.is_some()
                {
                    return self.actor_member_call(scope, name, args);
                }
                if matches!(receiver.as_ref(), Expr::Name(alias) if alias == "stdio")
                    && matches!(name.as_str(), "println" | "log")
                {
                    if self.state_guard.is_some() {
                        return Err(error("stdio output cannot park while holding a state loan"));
                    }
                    let [arg] = args else {
                        return Err(error("stdio output arity"));
                    };
                    let value = self.expression(scope, arg)?;
                    if !matches!(value.ty, Ty::Int | Ty::Bool | Ty::Text) {
                        return Err(error("unsupported stdio output value"));
                    }
                    self.uses_stdout = true;
                    self.uses_text = true;
                    return Ok(TypedValue::plain(
                        Ty::Void,
                        Value::Print(value.ty, false, Box::new(value.value)),
                    ));
                }
                if matches!(receiver.as_ref(), Expr::Name(alias) if alias == "String")
                    && name == "from_codepoints"
                {
                    let [points] = args else {
                        return Err(error("String.from_codepoints arity"));
                    };
                    let points_ty = self.declarations.array_type(Ty::Int);
                    let points = self.expression(scope, points)?.expect(points_ty, false)?;
                    let result = self.declarations.result_type(Ty::Text, Ty::Error);
                    self.uses_codepoints = true;
                    self.uses_arrays = true;
                    self.uses_text = true;
                    return Ok(TypedValue::owned(
                        result,
                        Value::TextFromCodepoints(
                            Declarations::sum_schema(result).expect("Result schema"),
                            Box::new(points),
                        ),
                    ));
                }
                if matches!(receiver.as_ref(), Expr::Name(alias) if alias == "Array")
                    && name == "of"
                {
                    let mut values = Vec::new();
                    let mut element = None;
                    for arg in args {
                        let value = self.expression(scope, arg)?;
                        let ty = *element.get_or_insert(value.ty);
                        if ty == Ty::Void {
                            return Err(error("Array.of cannot contain void"));
                        }
                        values.push(value.expect(ty, ty.owner())?);
                    }
                    let element = element
                        .ok_or_else(|| error("empty Array.of requires explicit Array type"))?;
                    self.uses_arrays = true;
                    return Ok(TypedValue::owned(
                        self.declarations.array_type(element),
                        Value::ArrayNew(values),
                    ));
                }
                if let Some(class) = self.static_owner(scope, receiver)? {
                    let index = *self
                        .declarations
                        .static_names
                        .get(&(class, name.clone(), args.len()))
                        .ok_or_else(|| error(format!("unknown static method or arity {name}")))?;
                    if self.signature.owner != Some(class)
                        && !self.declarations.functions[index].public
                    {
                        return Err(error("private static method"));
                    }
                    index
                } else if let Expr::Name(alias) = receiver.as_ref()
                    && let Some(imported) = self.declarations.units[unit].imports.get(alias)
                {
                    let index = *self
                        .declarations
                        .function_names
                        .get(&(*imported, name.clone(), args.len()))
                        .ok_or_else(|| error("unknown imported member or arity"))?;
                    if !self.declarations.functions[index].public {
                        return Err(error("private imported function"));
                    }
                    index
                } else {
                    let previous_reads = self.temporary_loans.clone();
                    let mut receiver = if let Expr::Name(local) = receiver.as_ref()
                        && scope
                            .get(local)
                            .is_some_and(|binding| binding.ty.nio_receiver())
                        && matches!(name.as_str(), "split" | "close" | "close_async" | "take")
                    {
                        self.consume(scope, local)?
                    } else {
                        self.expression(scope, receiver)?
                    };
                    if receiver.ty.nio_receiver() {
                        return self.nio_method(scope, receiver, name, args);
                    }
                    if receiver.ty.http_receiver() {
                        return self.http_method(scope, receiver, name, args, &previous_reads);
                    }
                    if let Ty::Interface(interface) = receiver.ty {
                        let contract = self.declarations.interfaces[interface]
                            .methods
                            .get(&(name.clone(), args.len()))
                            .cloned()
                            .ok_or_else(|| error(format!("unknown interface method {name}")))?;
                        if contract.receiver_mut {
                            receiver = self.acquire_write(scope, receiver, &previous_reads)?;
                        }
                        let arguments =
                            self.call_arguments(scope, args, &contract.params, true, None, true)?;
                        let mut targets = self
                            .declarations
                            .implements
                            .iter()
                            .filter_map(|(class, implemented)| {
                                if *implemented == interface {
                                    Some((
                                        *class,
                                        self.declarations.method_names
                                            [&(*class, name.clone(), args.len())],
                                    ))
                                } else {
                                    None
                                }
                            })
                            .collect::<Vec<_>>();
                        targets.sort_unstable();
                        let ty = contract.result;
                        let value = Value::InterfaceCall(
                            interface,
                            targets,
                            Box::new(receiver.value),
                            arguments,
                        );
                        return Ok(if ty.owner() {
                            TypedValue::owned(ty, value)
                        } else {
                            TypedValue::plain(ty, value)
                        });
                    }
                    if matches!(
                        receiver.ty,
                        Ty::StreamPlan(_) | Ty::FlowSource | Ty::FlowSubscription | Ty::PipeGraph
                    ) {
                        return self.stream_method(scope, receiver, name, args);
                    }
                    if matches!(
                        receiver.ty,
                        Ty::ActorRef(_) | Ty::GenericMail(_) | Ty::UnionMail(_) | Ty::TaskFuture(_)
                    ) {
                        return self.generic_actor_method(scope, receiver, name, args);
                    }
                    if receiver.ty.cli_receiver() {
                        return self.cli_method(scope, receiver, name, args, &previous_reads);
                    }
                    if matches!(receiver.ty, Ty::Channel(_)) && name == "close" {
                        return self.cli_channel_close(receiver, args);
                    }
                    if let Some(schema) = Declarations::sum_schema(receiver.ty) {
                        if name == "unwrap_or" && matches!(receiver.ty, Ty::Option(_)) {
                            let [fallback] = args else {
                                return Err(error("Option.unwrap_or arity"));
                            };
                            let payload = self.declarations.sum_payload(receiver.ty, true)?;
                            if payload.owner() {
                                return Err(error(
                                    "Option.unwrap_or currently requires Copy payload",
                                ));
                            }
                            let fallback = self
                                .expression_expected(scope, fallback, Some(payload))?
                                .expect(payload, false)?;
                            return Ok(TypedValue::plain(
                                payload,
                                Value::SumUnwrapOr(
                                    schema,
                                    Box::new(receiver.value),
                                    Box::new(fallback),
                                ),
                            ));
                        }
                        if !args.is_empty() {
                            return Err(error("sum inspection arity"));
                        }
                        let option = matches!(receiver.ty, Ty::Option(_));
                        let success = match name.as_str() {
                            "is_some" if option => Some(true),
                            "is_none" if option => Some(false),
                            "is_ok" if !option => Some(true),
                            "is_err" if !option => Some(false),
                            _ => None,
                        };
                        if let Some(success) = success {
                            return Ok(TypedValue::plain(
                                Ty::Bool,
                                Value::SumTest(
                                    schema,
                                    i64::from(success),
                                    Box::new(receiver.value),
                                ),
                            ));
                        }
                        if name == "unwrap" {
                            let payload = self.declarations.sum_payload(receiver.ty, true)?;
                            if payload == Ty::Text {
                                self.uses_text = true;
                            }
                            let value = Value::SumUnwrap(schema, 1, Box::new(receiver.value));
                            return Ok(if payload.owner() {
                                if receiver.access == Access::Own {
                                    TypedValue::owned(payload, value)
                                } else {
                                    let mut result = TypedValue::borrowed(payload, value);
                                    result.root = receiver.root;
                                    result.place = receiver.place;
                                    result
                                }
                            } else {
                                TypedValue::plain(payload, value)
                            });
                        }
                        return Err(error("unsupported typed sum operation"));
                    }
                    if let Ty::Array(kind) = receiver.ty {
                        return match name.as_str() {
                            "pop" => {
                                if !args.is_empty() {
                                    return Err(error("Array.pop arity"));
                                }
                                let element = self.declarations.array_element(kind);
                                receiver = self.acquire_write(scope, receiver, &previous_reads)?;
                                let ty = self.declarations.option_type(element);
                                self.uses_arrays = true;
                                self.uses_pop = true;
                                let schema = Declarations::sum_schema(ty).expect("Option schema");
                                Ok(TypedValue::owned(
                                    ty,
                                    Value::ArrayPop(schema, Box::new(receiver.value)),
                                ))
                            }
                            "get_copy" => {
                                let [index] = args else {
                                    return Err(error("Array.get_copy arity"));
                                };
                                let element = self.declarations.array_element(kind);
                                if element.owner() {
                                    return Err(error("Array.get_copy requires Copy element"));
                                }
                                let index =
                                    self.expression(scope, index)?.expect(Ty::Int, false)?;
                                let option = self.declarations.option_type(element);
                                let schema =
                                    Declarations::sum_schema(option).expect("Option schema");
                                self.uses_arrays = true;
                                Ok(TypedValue::owned(
                                    option,
                                    Value::ArrayGetCopy(
                                        schema,
                                        Box::new(receiver.value),
                                        Box::new(index),
                                    ),
                                ))
                            }
                            "get" => {
                                let [index] = args else {
                                    return Err(error("Array.get arity"));
                                };
                                self.array_get(scope, receiver, index, false)
                            }
                            "set" => {
                                let [index, element] = args else {
                                    return Err(error("Array.set arity"));
                                };
                                let element_type = self.declarations.array_element(kind);
                                let index =
                                    self.expression(scope, index)?.expect(Ty::Int, false)?;
                                let element =
                                    self.expression_expected(scope, element, Some(element_type))?;
                                let element =
                                    self.expect_value(element, element_type, element_type.owner())?;
                                receiver = self.acquire_write(scope, receiver, &previous_reads)?;
                                self.uses_arrays = true;
                                self.uses_array_set = true;
                                Ok(TypedValue::plain(
                                    Ty::Void,
                                    if let Some(shape) = self.declarations.flat_shape(element_type)
                                    {
                                        Value::FlatArraySet(
                                            shape,
                                            Box::new(receiver.value),
                                            Box::new(index),
                                            Box::new(element),
                                        )
                                    } else {
                                        Value::ArraySet(
                                            Box::new(receiver.value),
                                            Box::new(index),
                                            Box::new(element),
                                            element_type,
                                        )
                                    },
                                ))
                            }
                            "add" => {
                                let [element] = args else {
                                    return Err(error("Array.add arity"));
                                };
                                let element_type = self.declarations.array_element(kind);
                                let element =
                                    self.expression_expected(scope, element, Some(element_type))?;
                                let element =
                                    self.expect_value(element, element_type, element_type.owner())?;
                                receiver = self.acquire_write(scope, receiver, &previous_reads)?;
                                self.uses_arrays = true;
                                Ok(TypedValue::plain(
                                    Ty::Void,
                                    if let Some(shape) = self.declarations.flat_shape(element_type)
                                    {
                                        Value::FlatArrayAdd(
                                            shape,
                                            Box::new(receiver.value),
                                            Box::new(element),
                                        )
                                    } else {
                                        Value::ArrayAdd(
                                            Box::new(receiver.value),
                                            Box::new(element),
                                            element_type.persistent_array_element(),
                                        )
                                    },
                                ))
                            }
                            _ => Err(error(format!("unsupported Array operation {name}"))),
                        };
                    }
                    if receiver.ty == Ty::Text && name == "codepoints" {
                        if !args.is_empty() {
                            return Err(error("String.codepoints arity"));
                        }
                        self.uses_codepoints = true;
                        self.uses_arrays = true;
                        self.uses_text = true;
                        return Ok(TypedValue::owned(
                            self.declarations.array_type(Ty::Int),
                            Value::TextCodepoints(Box::new(receiver.value)),
                        ));
                    }
                    if receiver.ty == Ty::Text && name == "starts_with" {
                        let [prefix] = args else {
                            return Err(error("starts_with arity"));
                        };
                        let prefix = self.expression(scope, prefix)?.expect(Ty::Text, false)?;
                        return Ok(TypedValue::plain(
                            Ty::Bool,
                            Value::StartsWith(Box::new(receiver.value), Box::new(prefix)),
                        ));
                    }
                    if receiver.ty == Ty::Text && name == "replace_literal" {
                        let [needle, replacement] = args else {
                            return Err(error("replace_literal arity"));
                        };
                        let needle = self.expression(scope, needle)?.expect(Ty::Text, false)?;
                        let replacement = self
                            .expression(scope, replacement)?
                            .expect(Ty::Text, false)?;
                        return Ok(TypedValue::plain(
                            Ty::Text,
                            Value::Replace(
                                Box::new(receiver.value),
                                Box::new(needle),
                                Box::new(replacement),
                            ),
                        ));
                    }
                    let class = match receiver.ty {
                        Ty::Class(id) | Ty::Shared(id) => id,
                        _ => return Err(error("method receiver must be a class")),
                    };
                    let index = *self
                        .declarations
                        .method_names
                        .get(&(class, name.clone(), args.len()))
                        .ok_or_else(|| error(format!("unknown method or arity {name}")))?;
                    if self.signature.owner != Some(class)
                        && !self.declarations.functions[index].public
                    {
                        return Err(error("private method"));
                    }
                    let signature = &self.declarations.functions[index];
                    if signature
                        .named_lifetime
                        .as_ref()
                        .is_some_and(|contract| contract.inferred_field.is_some())
                    {
                        let Expr::Member(source_receiver, _) = callee else {
                            unreachable!()
                        };
                        self.check_returned_loan_caller()?;
                        let root = self.stable_returned_loan_owner(
                            scope,
                            source_receiver,
                            signature.params[0].ty,
                        )?;
                        if !args.is_empty()
                            || receiver.root != Some(root)
                            || receiver.place != Some(root)
                            || receiver.access != Access::Read
                        {
                            return Err(error(
                                "E_LIFETIME: method result requires the exact checked self owner",
                            ));
                        }
                        return Ok(Self::borrowed_call_result(
                            signature,
                            index,
                            vec![receiver.value],
                            root,
                        ));
                    }
                    if signature.params[0].loan == Loan::BorrowMut {
                        receiver = self.acquire_write(scope, receiver, &previous_reads)?;
                    }
                    actuals.push(receiver.value);
                    index
                }
            }
            _ => return Err(error("unsupported callable expression")),
        };
        let signature = &self.declarations.functions[index];
        if let Some(contract) = &signature.named_lifetime {
            return self.returned_loan_call(scope, index, args, signature, contract);
        }
        if signature.suspends && self.state_guard.is_some() {
            return Err(error("suspending helper in state guard"));
        }
        if signature
            .params
            .iter()
            .any(|formal| formal.loan == Loan::BorrowMut)
        {
            // This bounded frontend does not prove exclusive loans remain
            // pinned and nonescaping throughout a suspending call frame
            // or a blocking routine's implicit park.
            if signature.suspends {
                return Err(error("exclusive call loan cannot cross suspension"));
            }
            if signature.routine {
                return Err(error(
                    "exclusive call loan requires proof of nonparking routine",
                ));
            }
        }
        if signature.suspends
            && !immediately_awaited
            && signature
                .params
                .iter()
                .any(|formal| formal.loan == Loan::Borrow && formal.ty.owner())
        {
            if let Some(audit) = &mut self.audit {
                audit.unsupported("source admission rejects a retained borrowed helper before ownership graph lowering");
            }
            return Err(error(
                "E_BORROW_SUSP_CALL_REQUIRES_IMMEDIATE_AWAIT: suspending call with borrowed arguments must be directly awaited",
            ));
        }
        if signature.routine && !self.signature.routine {
            return Err(error("fnc cannot call blocking routine"));
        }
        if actuals.len() + args.len() != signature.params.len() {
            return Err(error("call arity mismatch"));
        }
        let prior_loan = !actuals.is_empty();
        if args.iter().any(|arg| matches!(arg, Expr::NamedArg(..))) {
            if signature.suspends || signature.routine {
                return Err(error(
                    "named arguments require an ordinary synchronous call",
                ));
            }
            let offset = actuals.len();
            let formals = &signature.params[offset..];
            let plan = Self::named_argument_plan(args, formals)?;
            let slots = (0..offset)
                .chain(plan.iter().map(|(slot, _)| slot + offset))
                .collect::<Vec<_>>();
            actuals.extend(self.call_argument_plan(scope, &plan, formals, prior_loan, None, true)?);
            self.temporary_loans = enclosing_reads;
            self.temporary_field_loans = enclosing_fields;
            self.temporary_exclusive = enclosing_writes;
            let ty = signature.result;
            let value = Value::CallOrdered(index, actuals, slots);
            return Ok(if ty.owner() {
                TypedValue::owned(ty, value)
            } else {
                TypedValue::plain(ty, value)
            });
        }
        actuals.extend(self.call_arguments(
            scope,
            args,
            &signature.params[actuals.len()..],
            prior_loan,
            None,
            !signature.suspends && !signature.routine,
        )?);
        let ty = signature.result;
        if signature.suspends {
            if !self.can_suspend() {
                return Err(error("suspending call requires suspendable owner"));
            }
            let Ty::Future(id) = self.declarations.future_type(ty) else {
                unreachable!()
            };
            self.uses_cli = true;
            return Ok(TypedValue::owned(
                Ty::CallFuture(id),
                Value::SuspCall(index, actuals),
            ));
        }
        if !signature.routine {
            self.temporary_loans = enclosing_reads;
            self.temporary_field_loans = enclosing_fields;
            self.temporary_exclusive = enclosing_writes;
        }
        let value = Value::Call(index, actuals);
        Ok(if ty.owner() {
            TypedValue::owned(ty, value)
        } else {
            TypedValue::plain(ty, value)
        })
    }
    fn merge_moves(scope: &mut Scope, alternate: &Scope) {
        for (name, binding) in scope {
            if let Some(other) = alternate.get(name)
                && binding.index == other.index
            {
                binding.moved |= other.moved;
                binding
                    .moved_fields
                    .extend(other.moved_fields.iter().copied());
                binding.task_result_consumed |= other.task_result_consumed;
                Self::merge_loan_expiration(binding, other);
            }
        }
    }
    // An ordinary failure may occur after any ownership transfer in a try
    // body, including a terminating branch. Merge all observed moves into
    // each active handler's entry state, rather than using only fallthrough.
    fn record_exceptional_ownership(&mut self, scope: &Scope) {
        for handler in &mut self.exceptional_ownership {
            Self::merge_moves(handler, scope);
        }
    }
    fn enter_loop_edges(&mut self) {
        self.loop_edges.push(LoopOwnershipEdges {
            state_taken: self.state_taken.clone(),
            local_start: self.locals,
            ..LoopOwnershipEdges::default()
        });
    }
    fn leave_loop_edges(&mut self, body_terminates: bool) -> Result<LoopOwnershipEdges, String> {
        let edges = self.loop_edges.pop().expect("checked loop");
        if !body_terminates && self.state_taken != edges.state_taken {
            return Err(error(
                "critical state take must be reinitialized in its loop",
            ));
        }
        self.state_taken.clone_from(&edges.state_taken);
        Ok(edges)
    }
    // Join critical-state slots across two alternatives. A slot must be empty
    // on every continuing path or on none; otherwise a later set could write
    // an occupied slot, or a later read could find an empty one.
    fn join_state_taken(
        &mut self,
        left: HashSet<usize>,
        left_terminates: bool,
        right: HashSet<usize>,
        right_terminates: bool,
    ) -> Result<(), String> {
        if !left_terminates && !right_terminates && left != right {
            return Err(error(
                "critical state take must agree on every continuing branch",
            ));
        }
        self.state_taken = if left_terminates { right } else { left };
        Ok(())
    }
    fn record_loop_edge(&mut self, scope: &Scope, continuing: bool) -> Result<(), String> {
        let loop_edges = self
            .loop_edges
            .last_mut()
            .ok_or_else(|| error("loop control outside loop"))?;
        if self.state_taken != loop_edges.state_taken {
            return Err(error(
                "critical state take must be reinitialized in its loop",
            ));
        }
        Self::require_consumed_try_writes(scope, loop_edges.local_start)?;
        let edge = if continuing {
            &mut loop_edges.continues
        } else {
            &mut loop_edges.breaks
        };
        if let Some(recorded) = edge {
            Self::merge_moves(recorded, scope);
        } else {
            *edge = Some(scope.clone());
        }
        Ok(())
    }
    fn check_loop_backedge(before: &Scope, after: &Scope) -> Result<(), String> {
        for (name, original) in before {
            let Some(next) = after.get(name).filter(|next| next.index == original.index) else {
                continue;
            };
            Self::check_loop_loan(original, next)?;
            if original.ty.owner()
                && (next.moved != original.moved
                    || next.moved_fields != original.moved_fields
                    || next.task_result_consumed != original.task_result_consumed)
            {
                return Err(error("loop-carried owner move has no ownership join"));
            }
        }
        Ok(())
    }
    fn can_scope_channel_loop(
        &self,
        scope: &Scope,
        body: &[Instruction],
        start: usize,
        types: &[Ty],
    ) -> bool {
        // The independent byte registry and scalar/opaque-capability arrays
        // retain their owner across scratch retirement. Record fields must
        // themselves be stable, and only Copy scalar fields may be rebound.
        let stable = |ty| {
            match ty {
            Ty::Array(id) => self.declarations.array_element(id).persistent_array_element(),
            Ty::Class(id) => self.declarations.classes[id].fields.iter().all(|field| {
                matches!(field.ty, Ty::Int | Ty::Bool | Ty::Enum(_))
                    || (!field.mutable && (matches!(field.ty, Ty::Channel(_)) || matches!(field.ty, Ty::Array(array) if self.declarations.array_element(array).persistent_array_element())))
            }),
            Ty::Option(_) => self.declarations.byte_option_schema(ty).is_some(),
            Ty::Interface(_) | Ty::Shared(_) | Ty::Result(_) => false,
            _ => true,
        }
        };
        !scope.values().any(|binding| {
            !binding.moved
                && !stable(binding.ty)
                && (binding.access == Access::Write
                    || (binding.access == Access::Own && binding.flavor.writable()))
        }) && !cli::rebinds_outer_text(body, start, types)
    }
    // A request awaited on only one of two continuing paths would be marked
    // consumed while the other path abandons it.
    fn check_request_join(before: &Scope, left: &Scope, right: &Scope) -> Result<(), String> {
        if before.iter().any(|(name, binding)| {
            matches!(binding.ty, Ty::RequestFuture(_) | Ty::RequestFutureV2(_))
                && left[name].moved != right[name].moved
        }) {
            return Err(error(
                "unawaited actor request must be awaited on every continuing branch",
            ));
        }
        Ok(())
    }
    fn require_consumed_try_writes(scope: &Scope, minimum: usize) -> Result<(), String> {
        if scope.values().any(|binding| {
            binding.index >= minimum
                && matches!(binding.ty, Ty::RequestFuture(_) | Ty::RequestFutureV2(_))
                && binding.access == Access::Own
                && !binding.moved
        }) {
            // The runtime keeps an admitted request until its result is taken.
            return Err(error(
                "unawaited actor request must be awaited or transferred",
            ));
        }
        if scope.values().any(|binding| {
            binding.index >= minimum
                && matches!(binding.ty, Ty::TryWrite(_))
                && binding.access == Access::Own
                && !binding.moved
        }) {
            return Err(error(
                "immediate write outcome owner must be matched or explicitly transferred before scope exits",
            ));
        }
        Ok(())
    }
    fn numeric_continuation_operand(value: &Value) -> bool {
        match value {
            Value::Await(ty, _) => matches!(ty, Ty::Int | Ty::Bool),
            Value::Binary(
                Binary::Add
                | Binary::Sub
                | Binary::Mul
                | Binary::Div
                | Binary::BitAnd
                | Binary::LogicalShiftRight
                | Binary::Eq
                | Binary::Ne
                | Binary::Lt
                | Binary::Le
                | Binary::Gt
                | Binary::Ge,
                left,
                right,
            ) => {
                Self::numeric_continuation_operand(left)
                    || Self::numeric_continuation_operand(right)
            }
            _ => false,
        }
    }
    fn hoist_numeric_continuations(
        &mut self,
        value: Value,
        prefix: &mut Vec<Instruction>,
    ) -> Result<Value, String> {
        if !Self::numeric_continuation_operand(&value) {
            return Ok(value);
        }
        let Value::Binary(op, left, right) = value else {
            return Ok(value);
        };
        let left = self.hoist_numeric_continuations(*left, prefix)?;
        if self.locals + 2 > MAX_LOCALS {
            return Err(error("nested continuation local limit"));
        }
        // Capture the LHS before entering any right-hand suspension.
        let lhs = self.locals;
        self.locals += 1;
        self.local_types.push(Ty::Int);
        prefix.push(Instruction::Let(lhs, left));
        let right = self.hoist_numeric_continuations(*right, prefix)?;
        if self.locals >= MAX_LOCALS {
            return Err(error("nested continuation local limit"));
        }
        let rhs = self.locals;
        self.locals += 1;
        self.local_types.push(Ty::Int);
        prefix.push(Instruction::Let(rhs, right));
        Ok(Value::Binary(
            op,
            Box::new(Value::Local(lhs)),
            Box::new(Value::Local(rhs)),
        ))
    }
    fn check_returned_loan_caller(&self) -> Result<(), String> {
        // Until the checker can carry returned roots across arbitrary CFG
        // joins and parks, stored aliases are bounded to a straight-line
        // synchronous top-level caller.
        if self.signature.owner.is_some()
            || self.signature.actor.is_some()
            || self.signature.routine
            || self.can_suspend()
            || self.signature.named_lifetime.is_some()
            || !self.signature.body.iter().all(|stmt| {
                matches!(
                    stmt,
                    Stmt::Let(..) | Stmt::Set(..) | Stmt::Eval(..) | Stmt::Return(..)
                )
            })
        {
            return Err(error(
                "E_LIFETIME: stored returned loan requires a synchronous straight-line caller",
            ));
        }
        Ok(())
    }
    fn stable_returned_loan_owner(
        &mut self,
        scope: &Scope,
        expression: &Expr,
        expected: Ty,
    ) -> Result<usize, String> {
        let Expr::Name(local) = expression else {
            return Err(error(
                "E_LIFETIME: returned loan requires a bare stable owner",
            ));
        };
        if let (Some(audit), Some(binding)) = (&mut self.audit, scope.get(local))
            && (binding.moved || binding.loan_expired)
        {
            audit.read(binding);
        }
        let binding = Self::local(scope, local)?;
        if binding.ty != expected
            || binding.access != Access::Own
            || binding.loan_root.is_some()
            || !binding.moved_fields.is_empty()
        {
            return Err(error(
                "E_LIFETIME: returned loan requires the exact live input owner",
            ));
        }
        Ok(binding.index)
    }
    fn borrowed_call_result(
        signature: &Signature,
        index: usize,
        actuals: Vec<Value>,
        root: usize,
    ) -> TypedValue {
        let mut value = TypedValue::borrowed(signature.result, Value::Call(index, actuals));
        value.root = Some(root);
        value.place = Some(root);
        value
    }
    fn returned_loan_call(
        &mut self,
        scope: &mut Scope,
        index: usize,
        args: &[Expr],
        signature: &Signature,
        contract: &NamedLifetimeContract,
    ) -> Result<TypedValue, String> {
        self.check_returned_loan_caller()?;
        let mut result_root = None;
        let mut projection = Vec::new();
        for (arg, formal) in args.iter().zip(&contract.parameters) {
            if let Some(borrow) = formal {
                let root = self.stable_returned_loan_owner(scope, arg, borrow.ty)?;
                let selected = contract.inferred_field.is_some()
                    || (borrow.lifetime == contract.result.lifetime
                        && borrow.ty == contract.result.ty);
                projection.push(selected);
                if selected {
                    if result_root.is_some_and(|previous| previous != root) {
                        return Err(error(
                            "E_LIFETIME: stored returned loan requires one exact owner root",
                        ));
                    }
                    result_root = Some(root);
                }
            } else if !matches!(arg, Expr::Name(_) | Expr::Bool(_)) {
                return Err(error(
                    "E_LIFETIME: bool selectors must be literals or locals",
                ));
            }
        }
        let root = result_root.ok_or_else(|| error("E_LIFETIME: missing returned loan owner"))?;
        let actuals = self.call_arguments(
            scope,
            args,
            &signature.params,
            false,
            Some(&projection),
            true,
        )?;
        Ok(Self::borrowed_call_result(signature, index, actuals, root))
    }

    // Exact name use for the bounded straight-line callee profile. Any
    // expression outside this inventory conservatively keeps the loan live.
    fn expression_may_use(expression: &Expr, name: &str) -> bool {
        match expression {
            Expr::Name(local) => local == name,
            Expr::Int(_) | Expr::Bool(_) | Expr::Text(_) => false,
            Expr::Member(receiver, _) | Expr::Prefix(_, receiver) | Expr::NamedArg(_, receiver) => {
                Self::expression_may_use(receiver, name)
            }
            Expr::Index(left, right) | Expr::Binary(_, left, right) => {
                Self::expression_may_use(left, name) || Self::expression_may_use(right, name)
            }
            Expr::Call(callee, arguments) => {
                Self::expression_may_use(callee, name)
                    || arguments
                        .iter()
                        .any(|argument| Self::expression_may_use(argument, name))
            }
            Expr::New(_, arguments) | Expr::List(arguments) => arguments
                .iter()
                .any(|argument| Self::expression_may_use(argument, name)),
            Expr::Choose(condition, yes, no) => [condition, yes, no]
                .iter()
                .any(|part| Self::expression_may_use(part, name)),
            _ => true,
        }
    }
    fn statement_may_use(statement: &Stmt, name: &str) -> bool {
        match statement {
            Stmt::Let(_, _, expression, _)
            | Stmt::Eval(expression)
            | Stmt::Return(Some(expression)) => Self::expression_may_use(expression, name),
            Stmt::Set(target, expression) => {
                Self::expression_may_use(target, name) || Self::expression_may_use(expression, name)
            }
            Stmt::Return(None) => false,
            _ => true,
        }
    }
    fn end_unused_returned_read_loans(scope: &mut Scope, remaining: &[Stmt]) {
        for (name, binding) in scope.iter_mut() {
            if binding.returned_read_loan
                && binding.loan_root.is_some()
                && !remaining
                    .iter()
                    .any(|stmt| Self::statement_may_use(stmt, name))
            {
                binding.loan_root = None;
                // The alias cannot be read again after releasing the owner.
                binding.loan_expired = true;
            }
        }
    }

    fn statements(
        &mut self,
        scope: &mut Scope,
        body: &[Stmt],
    ) -> Result<(Vec<Instruction>, bool), String> {
        let block_local_start = self.locals;
        let mut result = Vec::new();
        let mut returned = false;
        let statement_count = body.len();
        for (statement_index, statement) in body.iter().enumerate() {
            Self::end_unused_returned_read_loans(scope, &body[statement_index..]);
            self.temporary_loans.clear();
            self.temporary_field_loans.clear();
            self.temporary_exclusive.clear();
            if returned {
                return Err(error("unreachable statement"));
            }
            if let Some(audit) = &mut self.audit {
                audit.source_node();
                if !matches!(
                    statement,
                    Stmt::Let(..)
                        | Stmt::If(..)
                        | Stmt::Return(..)
                        | Stmt::Loop(..)
                        | Stmt::Break
                        | Stmt::Continue
                        | Stmt::Try(..)
                        | Stmt::Throw(..)
                        | Stmt::Eval(..)
                ) {
                    audit.unsupported("statement outside bounded ownership observation");
                }
            }
            let early = self.early_statement(scope, statement, &mut result)?;
            let statement = early.as_ref().unwrap_or(statement);
            match statement {
                Stmt::TupleLet(names, value, flavor) => {
                    result.extend(self.nio_destructure(scope, names, value, *flavor)?)
                }
                Stmt::Let(name, annotation, expression, flavor) => {
                    let projected = matches!(expression, Expr::Member(..) | Expr::Index(..))
                        || matches!(expression, Expr::Call(callee, _) if matches!(callee.as_ref(), Expr::Member(_, method) if method == "get" || method == "unwrap"));
                    // An explicit shared borrow fixes the permission of a val even
                    // when its binding flavor would otherwise permit mutation.
                    let explicit_shared_loan = *flavor == BindingFlavor::MutableValue
                        && matches!(expression, Expr::Prefix(op, _) if op == "borrow!");
                    let annotation = annotation
                        .as_ref()
                        .map(|ty| self.declarations.resolve_type(self.signature.unit, ty))
                        .transpose()?;
                    let value = self.expression_expected(scope, expression, annotation)?;
                    let ty = annotation.unwrap_or(value.ty);
                    if ty == Ty::Void {
                        return Err(error("void binding"));
                    }
                    if matches!(
                        ty,
                        Ty::PipePlan(_) | Ty::PipeEmitFuture | Ty::NioFuture(_) | Ty::NioPair
                    ) {
                        return Err(error(
                            "incomplete pipe or deferred emit is outside the connected profile",
                        ));
                    }
                    let value = self.coerce(value, ty)?;
                    let returned_read_loan = matches!(&value.value, Value::Call(index, _)
                        if self.declarations.functions[*index].named_lifetime.is_some());
                    if returned_read_loan && flavor.rebinds() {
                        return Err(error(
                            "E_LIFETIME: returned field loan requires a fixed local binding",
                        ));
                    }
                    if matches!(ty, Ty::Future(_)) && value.access == Access::Read {
                        return Err(error("borrowed response Future cannot be stored"));
                    }
                    let (access, root) = if !ty.owner() {
                        (Access::Copy, None)
                    } else if value.access == Access::Own {
                        (Access::Own, None)
                    } else if value.access == Access::Write
                        && flavor.writable()
                        && value.root.is_some()
                    {
                        (Access::Write, value.root)
                    } else if value.access == Access::Read
                        && (*flavor == BindingFlavor::Read
                            || projected
                            || explicit_shared_loan
                            || returned_read_loan)
                        && value.root.is_some()
                    {
                        (Access::Read, value.root)
                    } else {
                        return Err(error(
                            "local object binding requires an owner or an admitted scoped loan",
                        ));
                    };
                    if let Some(audit) = &mut self.audit
                        && access == Access::Own
                        && let Value::Local(source) = &value.value
                    {
                        audit.next_bind_from = Some(*source);
                    }
                    let mut expression =
                        self.hoist_numeric_continuations(value.value, &mut result)?;
                    if flavor.rebinds()
                        && access == Access::Own
                        && let Some(schema) = self.declarations.byte_option_schema(ty)
                    {
                        self.uses_nio = true;
                        self.uses_cli = true;
                        expression = Value::Cli(CliOp::ByteOptionNew(schema), vec![expression]);
                    }
                    let index = self.bind(scope, name.clone(), ty, access, *flavor, root)?;
                    if returned_read_loan {
                        scope
                            .get_mut(name)
                            .expect("checked binding")
                            .returned_read_loan = true;
                    }
                    result.push(Instruction::Let(index, expression));
                }
                Stmt::Set(target, value) => match target {
                    Expr::Name(name) => {
                        let binding = scope
                            .get(name)
                            .ok_or_else(|| error(format!("unbound name {name}")))?
                            .clone();
                        if binding.flavor.rebinds()
                            && binding.access == Access::Own
                            && let Some(schema) = self.declarations.byte_option_schema(binding.ty)
                        {
                            if scope
                                .values()
                                .any(|other| other.loan_root == Some(binding.index))
                            {
                                return Err(error("byte option rebind conflicts with live loan"));
                            }
                            let rhs = self
                                .expression_expected(scope, value, Some(binding.ty))?
                                .expect(binding.ty, true)?;
                            result.push(Instruction::Eval(Value::Cli(
                                CliOp::ByteOptionSet(schema),
                                vec![Value::Local(binding.index), rhs],
                            )));
                            scope.get_mut(name).unwrap().moved = false;
                            self.uses_nio = true;
                            self.uses_cli = true;
                            continue;
                        }
                        if binding.ty == Ty::Bytes
                            && binding.flavor.rebinds()
                            && binding.access == Access::Own
                        {
                            if scope
                                .values()
                                .any(|other| other.loan_root == Some(binding.index))
                            {
                                return Err(error("byte owner rebind conflicts with live loan"));
                            }
                            let rhs = self
                                .expression_expected(scope, value, Some(Ty::Bytes))?
                                .expect(Ty::Bytes, true)?;
                            if self.locals >= MAX_LOCALS {
                                return Err(error("byte rebind local limit"));
                            }
                            let temp = self.locals;
                            self.locals += 1;
                            self.local_types.push(Ty::Bytes);
                            result.push(Instruction::Let(temp, rhs));
                            if !scope[name].moved {
                                result.push(Instruction::Eval(Value::Cli(
                                    CliOp::Bytes(BytesOp::Close, 0),
                                    vec![Value::Local(binding.index)],
                                )));
                            }
                            result.push(Instruction::Set(binding.index, Value::Local(temp)));
                            scope.get_mut(name).unwrap().moved = false;
                            self.uses_nio = true;
                            self.uses_cli = true;
                            continue;
                        }
                        if binding.moved || !binding.flavor.rebinds() || binding.ty.owner() {
                            return Err(error("set requires a rebindable scalar"));
                        }
                        let value = self.expression(scope, value)?.expect(binding.ty, false)?;
                        let value = self.hoist_numeric_continuations(value, &mut result)?;
                        result.push(Instruction::Set(binding.index, value));
                    }
                    Expr::Member(receiver, name) => {
                        if let Some((index, ty, mutable)) = self.state_member(receiver, name)? {
                            if !(mutable || self.initializes_state(index)?)
                                || !self.state_guard.as_ref().is_some_and(|(_, write)| *write)
                            {
                                return Err(error(
                                    "state write requires an exclusive critical-write loan",
                                ));
                            }
                            if self
                                .signature
                                .actor
                                .is_some_and(|id| self.declarations.actors[id].owned_state())
                            {
                                let rhs = self
                                    .expression_expected(scope, value, Some(ty))?
                                    .expect(ty, ty.owner())?;
                                result.push(Instruction::Eval(
                                    self.generic_state_set(index, ty, rhs)?.value,
                                ));
                                continue;
                            }
                            let rhs = self.expression(scope, value)?.expect(ty, false)?;
                            let op = if ty == Ty::Text {
                                HttpOp::StateWriteText
                            } else {
                                HttpOp::StateWriteScalar
                            };
                            result.push(Instruction::Eval(
                                self.http_value(Ty::Void, op, vec![Value::Int(index as i64), rhs])
                                    .value,
                            ));
                            continue;
                        }
                        let before = self.temporary_loans.clone();
                        let receiver = self.expression(scope, receiver)?;
                        let (class, index, ty) = self.mutable_field(&receiver, name)?;
                        // Evaluate the target once. A RHS may read the same
                        // receiver before the write, but cannot move it.
                        let rhs = self
                            .expression_expected(scope, value, Some(ty))?
                            .expect(ty, ty.owner())?;
                        let receiver = self.acquire_write(scope, receiver, &before)?;
                        result.push(Instruction::SetField(class, index, ty, receiver.value, rhs));
                    }
                    _ => return Err(error("set requires a mutable local or field place")),
                },
                Stmt::For(init, condition, step, body) => {
                    self.loan_control_depth += 1;
                    let mut loop_scope = scope.clone();
                    let (init, _) =
                        self.statements(&mut loop_scope, std::slice::from_ref(init.as_ref()))?;
                    Self::merge_moves(scope, &loop_scope);
                    self.temporary_loans.clear();
                    self.temporary_field_loans.clear();
                    self.temporary_exclusive.clear();
                    let before = loop_scope.clone();
                    let condition = self
                        .expression(&mut loop_scope, condition)?
                        .expect(Ty::Bool, false)?;
                    Self::check_loop_backedge(&before, &loop_scope)?;
                    let mut body_scope = loop_scope.clone();
                    let reads_before = self.tail_initial_reads;
                    let channel_reads_before = self.channel_reads;
                    let body_local_start = self.locals;
                    self.enter_loop_edges();
                    let (body, body_terminates) = self.statements(&mut body_scope, body)?;
                    let edges = self.leave_loop_edges(body_terminates)?;
                    if !body_terminates {
                        Self::check_loop_backedge(&before, &body_scope)?;
                    }
                    if let Some(continuing) = &edges.continues {
                        Self::check_loop_backedge(&before, continuing)?;
                    }
                    let scoped_ingress = if self.tail_initial_reads != reads_before {
                        LoopScratch::Tail
                    } else if self.channel_reads != channel_reads_before
                        && matches!(self.signature.result, Ty::Void | Ty::Int | Ty::Bool)
                        && self.can_scope_channel_loop(
                            &before,
                            &body,
                            body_local_start,
                            &self.local_types,
                        )
                    {
                        LoopScratch::Channel
                    } else {
                        LoopScratch::None
                    };
                    if scoped_ingress != LoopScratch::None
                        && cli::rebinds_outer_text(&body, body_local_start, &self.local_types)
                    {
                        return Err(error(
                            "tail snapshot iteration cannot retain transient text in outer local",
                        ));
                    }
                    let (step, _) =
                        self.statements(&mut loop_scope, std::slice::from_ref(step.as_ref()))?;
                    self.loan_control_depth -= 1;
                    // A backedge must preserve live outer owners. A break
                    // may consume one, so its state is joined at loop exit.
                    Self::check_loop_backedge(&before, &loop_scope)?;
                    if let Some(breaking) = &edges.breaks {
                        Self::merge_moves(scope, breaking);
                    }
                    result.push(Instruction::For(
                        init,
                        condition,
                        step,
                        body,
                        scoped_ingress,
                    ));
                }
                Stmt::ForEach(name, array, body) => {
                    self.loan_control_depth += 1;
                    let array = self.expression(scope, array)?;
                    let Ty::Array(kind) = array.ty else {
                        return Err(error("for-of requires Array"));
                    };
                    let element = self.declarations.array_element(kind);
                    let mut loop_scope = scope.clone();
                    let array_index = self.bind(
                        &mut loop_scope,
                        format!("$array{}", self.locals),
                        array.ty,
                        Access::Read,
                        BindingFlavor::Read,
                        array.root,
                    )?;
                    let root = array.root.unwrap_or(array_index);
                    let counter_index = self.bind(
                        &mut loop_scope,
                        format!("$index{}", self.locals),
                        Ty::Int,
                        Access::Copy,
                        BindingFlavor::Rebind,
                        None,
                    )?;
                    let element_index = self.bind(
                        &mut loop_scope,
                        name.clone(),
                        element,
                        if element.owner() {
                            Access::Read
                        } else {
                            Access::Copy
                        },
                        BindingFlavor::Read,
                        if element.owner() { Some(root) } else { None },
                    )?;
                    self.enter_loop_edges();
                    let (body, body_terminates) = self.statements(&mut loop_scope, body)?;
                    let edges = self.leave_loop_edges(body_terminates)?;
                    self.loan_control_depth -= 1;
                    if !body_terminates {
                        Self::check_loop_backedge(scope, &loop_scope)?;
                    }
                    if let Some(continuing) = &edges.continues {
                        Self::check_loop_backedge(scope, continuing)?;
                    }
                    if let Some(breaking) = &edges.breaks {
                        Self::merge_moves(scope, breaking);
                    }
                    self.uses_arrays = true;
                    result.push(Instruction::ForEach(
                        array_index,
                        counter_index,
                        element_index,
                        array.value,
                        body,
                    ));
                }
                Stmt::Loop(body) => {
                    self.loan_control_depth += 1;
                    if let Some(audit) = &mut self.audit {
                        audit.loop_enter(scope);
                    }
                    let mut inner = scope.clone();
                    let channel_reads_before = self.channel_reads;
                    let body_local_start = self.locals;
                    self.enter_loop_edges();
                    let (body, body_terminates) = self.statements(&mut inner, body)?;
                    if let Some(audit) = &mut self.audit {
                        audit.loop_exit(&inner);
                    }
                    let edges = self.leave_loop_edges(body_terminates)?;
                    self.loan_control_depth -= 1;
                    if !body_terminates {
                        Self::check_loop_backedge(scope, &inner)?;
                    }
                    if let Some(continuing) = &edges.continues {
                        Self::check_loop_backedge(scope, continuing)?;
                    }
                    if let Some(breaking) = &edges.breaks {
                        Self::merge_moves(scope, breaking);
                    }
                    returned = statement_index + 1 == statement_count && !loop_can_exit(&body);
                    let scoped = self.channel_reads != channel_reads_before
                        && matches!(self.signature.result, Ty::Void | Ty::Int | Ty::Bool)
                        && self.can_scope_channel_loop(
                            scope,
                            &body,
                            body_local_start,
                            &self.local_types,
                        );
                    result.push(Instruction::Loop(body, scoped));
                }
                Stmt::Continue => {
                    self.record_loop_edge(scope, true)?;
                    if let Some(audit) = &mut self.audit {
                        audit.loop_edge(scope, true);
                    }
                    result.push(Instruction::Continue);
                    returned = true;
                }
                Stmt::ActorMatch(target, arms) => {
                    let (code, terminates) = self.lower_actor_match(scope, target, arms)?;
                    result.extend(code);
                    returned = terminates;
                }
                Stmt::TryWriteMatch(target, arms) => {
                    let (code, terminates) = self.lower_try_write_match(scope, target, arms)?;
                    result.extend(code);
                    returned = terminates;
                }
                Stmt::EnumMatch(target, arms) => {
                    let (code, terminates) = self.enum_match(scope, target, arms)?;
                    result.extend(code);
                    returned = terminates;
                }
                Stmt::WriteChannel(channel, value) => {
                    result.push(Instruction::Eval(
                        self.cli_write_channel(scope, channel, value)?.value,
                    ));
                }
                Stmt::Break => {
                    self.record_loop_edge(scope, false)?;
                    if let Some(audit) = &mut self.audit {
                        audit.loop_edge(scope, false);
                    }
                    result.push(Instruction::Break);
                    returned = true;
                }
                Stmt::Try(body, failure, catch) => {
                    self.loan_control_depth += 1;
                    let mut normal = scope.clone();
                    self.exceptional_ownership.push(scope.clone());
                    if let Some(audit) = &mut self.audit {
                        audit.try_enter(scope);
                    }
                    let (body, body_returns) = self.statements(&mut normal, body)?;
                    let normal_end = self
                        .audit
                        .as_mut()
                        .and_then(|audit| audit.catch_enter(&normal));
                    let mut on_failure = self.exceptional_ownership.pop().expect("checked try");
                    Self::merge_moves(&mut on_failure, &normal);
                    let failure_slot = self.bind(
                        &mut on_failure,
                        failure.clone(),
                        Ty::Error,
                        Access::Own,
                        BindingFlavor::Read,
                        None,
                    )?;
                    let (catch, catch_returns) = self.statements(&mut on_failure, catch)?;
                    if let Some(audit) = &mut self.audit {
                        let catch_end = audit.leave_branch(&on_failure, scope);
                        audit.join(normal_end, catch_end);
                    }
                    self.loan_control_depth -= 1;
                    if !body_returns {
                        Self::merge_moves(scope, &normal);
                    }
                    if !catch_returns {
                        Self::merge_moves(scope, &on_failure);
                    }
                    returned = body_returns && catch_returns;
                    result.push(Instruction::Try(body, failure_slot, catch));
                }
                Stmt::Cooperate => {
                    if self.signature.actor.is_none()
                        || !self.can_suspend()
                        || self.state_guard.is_some()
                    {
                        return Err(error("rt cooperate requires a suspendable actor frame"));
                    }
                    self.expire_local_loans(scope)?;
                    self.uses_http = true;
                    result.push(Instruction::Eval(Value::Await(
                        Ty::Void,
                        Box::new(Value::Http(HttpOp::Cooperate, Vec::new())),
                    )));
                }
                Stmt::Panic(expression) | Stmt::Throw(expression) => {
                    // `Error("...")` and `new Error("...")` are the same value.
                    let (is_error, args) = match expression {
                        Expr::New(ty, args) => (
                            self.declarations.resolve_type(self.signature.unit, ty)? == Ty::Error,
                            args,
                        ),
                        Expr::Call(callee, args) => (
                            matches!(callee.as_ref(), Expr::Name(name) if name == "Error"),
                            args,
                        ),
                        _ => return Err(error("panic requires an Error")),
                    };
                    if !is_error || args.len() != 1 {
                        return Err(error("panic requires Error(String)"));
                    }
                    let message = self.expression(scope, &args[0])?.expect(Ty::Text, false)?;
                    if matches!(statement, Stmt::Throw(_))
                        && let Some(audit) = &mut self.audit
                    {
                        audit.throw_edge(scope);
                    }
                    result.push(if matches!(statement, Stmt::Throw(_)) {
                        Instruction::Throw(message)
                    } else {
                        Instruction::Panic(message)
                    });
                    returned = true;
                }
                Stmt::InitField(field, value) => {
                    // Once `self` exists, a `let` field that has a default is
                    // an ordinary mutable field.
                    if !(scope.contains_key("self") && self.has_mutable_default(field)) {
                        return Err(error("direct field initialization is constructor-only"));
                    }
                    let place = Expr::Member(Box::new(Expr::Name("self".into())), field.clone());
                    let (mut code, _) =
                        self.statements(scope, &[Stmt::Set(place, value.clone())])?;
                    result.append(&mut code);
                }
                Stmt::Return(value) => {
                    if !self.state_taken.is_empty() {
                        return Err(error("critical state take requires slot reinitialization"));
                    }
                    let expression = match value {
                        Some(value) if self.signature.named_lifetime.is_some() => {
                            let contract = self.signature.named_lifetime.as_ref().unwrap();
                            Some(self.named_lifetime_return(scope, value, contract)?)
                        }
                        Some(value) => {
                            let value = self.expression_expected(
                                scope,
                                value,
                                Some(self.signature.result),
                            )?;
                            Some(
                                self.share_copy_sum(value)
                                    .expect(self.signature.result, true)?,
                            )
                        }
                        None if self.signature.result == Ty::Void => None,
                        None => return Err(error("missing return value")),
                    };
                    let expression = expression
                        .map(|value| self.hoist_numeric_continuations(value, &mut result))
                        .transpose()?;
                    let mut leave = Vec::new();
                    self.drop_slots(scope, 0, &mut leave);
                    let expression = match expression {
                        Some(value) if !leave.is_empty() => {
                            let local = self.bind(
                                &mut Scope::new(),
                                format!("$leave{}", self.locals),
                                self.signature.result,
                                if self.signature.result.owner() {
                                    Access::Own
                                } else {
                                    Access::Copy
                                },
                                BindingFlavor::Read,
                                None,
                            )?;
                            result.push(Instruction::Let(local, value));
                            Some(Value::Local(local))
                        }
                        value => value,
                    };
                    result.extend(leave);
                    result.push(Instruction::Return(expression));
                    if let Some(audit) = &mut self.audit {
                        audit.return_scope(scope);
                    }
                    Self::require_consumed_try_writes(scope, 0)?;
                    returned = true;
                }
                Stmt::If(condition, yes, no) => {
                    let condition = self.expression(scope, condition)?.expect(Ty::Bool, false)?;
                    let condition = self.hoist_numeric_continuations(condition, &mut result)?;
                    let mut yes_scope = scope.clone();
                    let mut no_scope = scope.clone();
                    let reply_before = self.claimed_http;
                    let audit_no = self.audit.as_mut().map(|audit| {
                        // A move in the condition happens on both arms.
                        audit.statement_end();
                        let (yes, no) = audit.split();
                        audit.enter(yes);
                        no
                    });
                    let taken = self.state_taken.clone();
                    let (yes, yes_returns) = self.statements(&mut yes_scope, yes)?;
                    let yes_taken = std::mem::replace(&mut self.state_taken, taken);
                    let yes_claimed = self.claimed_http;
                    self.claimed_http = reply_before;
                    let yes_end = if let (Some(audit), Some(no)) = (&mut self.audit, audit_no) {
                        let end = audit.leave_branch(&yes_scope, scope);
                        audit.enter(no);
                        end
                    } else {
                        None
                    };
                    let (no, no_returns) = self.statements(&mut no_scope, no)?;
                    let no_taken = std::mem::take(&mut self.state_taken);
                    self.join_state_taken(yes_taken, yes_returns, no_taken, no_returns)?;
                    if let Some(audit) = &mut self.audit {
                        let no_end = audit.leave_branch(&no_scope, scope);
                        audit.join(yes_end, no_end);
                    }
                    self.claimed_http =
                        (!yes_returns && yes_claimed) || (!no_returns && self.claimed_http);
                    if !yes_returns && !no_returns {
                        Self::check_request_join(scope, &yes_scope, &no_scope)?;
                    }
                    for (name, binding) in scope.iter_mut() {
                        if matches!(binding.ty, Ty::TryWrite(_))
                            && !yes_returns
                            && !no_returns
                            && yes_scope[name].moved != no_scope[name].moved
                        {
                            return Err(error(
                                "immediate write outcome owner must be consumed on both continuing branches",
                            ));
                        }
                        if !yes_returns {
                            binding.moved |= yes_scope[name].moved;
                            binding
                                .moved_fields
                                .extend(yes_scope[name].moved_fields.iter().copied());
                            binding.task_result_consumed |= yes_scope[name].task_result_consumed;
                            Self::merge_loan_expiration(binding, &yes_scope[name]);
                        }
                        if !no_returns {
                            binding.moved |= no_scope[name].moved;
                            binding
                                .moved_fields
                                .extend(no_scope[name].moved_fields.iter().copied());
                            binding.task_result_consumed |= no_scope[name].task_result_consumed;
                            Self::merge_loan_expiration(binding, &no_scope[name]);
                        }
                    }
                    returned = yes_returns && no_returns;
                    result.push(Instruction::If(condition, yes, no));
                }
                Stmt::Eval(value) => {
                    let value = self.expression(scope, value)?;
                    if value.ty.owner()
                        && let Some(audit) = &mut self.audit
                    {
                        audit.unsupported(
                            "discarded owner outside observed local ownership profile",
                        );
                    }
                    if matches!(value.ty, Ty::TryWrite(_)) {
                        return Err(error("discarded immediate write outcome"));
                    }
                    if self.declarations.is_report(value.ty) {
                        return Err(error("E_UNUSED: a DeliveryReport must be used"));
                    }
                    if matches!(value.ty, Ty::NioFuture(_)) {
                        return Err(error("unawaited TCP operation"));
                    }
                    if matches!(value.ty, Ty::RequestFuture(_) | Ty::RequestFutureV2(_)) {
                        return Err(error(
                            "unawaited actor request must be awaited or transferred",
                        ));
                    }
                    if matches!(value.ty, Ty::TaskFuture(_)) {
                        self.uses_nio = true;
                        result.push(Instruction::Eval(Value::Cli(
                            CliOp::TaskDiscard,
                            vec![value.value],
                        )));
                        continue;
                    }
                    if matches!(value.ty, Ty::Future(_)) {
                        // Only the fresh synchronous response operation may
                        // discard its loan-bound result. A read loan of an
                        // already-owned Future grants no discard authority.
                        if value.access != Access::Own
                            && !matches!(
                                value.value,
                                Value::Http(HttpOp::Respond | HttpOp::RespondBytes, _)
                            )
                        {
                            return Err(error("cannot discard a borrowed Future"));
                        }
                        result.push(Instruction::Eval(
                            self.http_value(Ty::Void, HttpOp::FutureDiscard, vec![value.value])
                                .value,
                        ));
                    } else {
                        result.push(Instruction::Eval(value.value));
                    }
                }
            }
            if let Some(audit) = &mut self.audit {
                audit.statement_end();
            }
        }
        Self::require_consumed_try_writes(scope, block_local_start)?;
        if !returned {
            self.drop_slots(scope, block_local_start, &mut result);
        }
        Ok((result, returned))
    }
    /// `let T field = e;`: the one kind of initialized field that a constructor
    /// may assign again (atto-spec class-field-binding-defaults-v2).
    fn has_mutable_default(&self, name: &str) -> bool {
        self.signature.owner.is_some_and(|class| {
            self.declarations.classes[class]
                .fields
                .iter()
                .any(|field| field.name == name && field.mutable && field.init.is_some())
        })
    }
    /// Lowers a constructor. `self` exists only once every field has a value;
    /// from then on statements may read it and call its methods. A statement
    /// before that point, such as an argument check, cannot name it.
    fn constructor_body(
        &mut self,
        scope: &mut Scope,
        class: usize,
    ) -> Result<Vec<Instruction>, String> {
        let fields = self.declarations.classes[class].fields.clone();
        let mut initialized = vec![None; fields.len()];
        let mut body = Vec::new();
        let mask = fields
            .iter()
            .enumerate()
            .fold(0u64, |mask, (index, field)| {
                if field.mutable {
                    mask | (1 << index)
                } else {
                    mask
                }
            });
        for (index, field) in fields.iter().enumerate() {
            if let Some(initial) = &field.init {
                let value = self
                    .expression_expected(scope, initial, Some(field.ty))?
                    .expect(field.ty, true)?;
                let local = self.bind(
                    scope,
                    format!("$field{index}"),
                    field.ty,
                    if field.ty.owner() {
                        Access::Own
                    } else {
                        Access::Copy
                    },
                    BindingFlavor::Read,
                    None,
                )?;
                initialized[index] = Some(local);
                body.push(Instruction::Let(local, value));
            }
        }
        let mut object = None;
        for (at, stmt) in self.signature.body.iter().enumerate() {
            self.temporary_loans.clear();
            self.temporary_field_loans.clear();
            self.temporary_exclusive.clear();
            let last = at + 1 == self.signature.body.len();
            if object.is_none()
                && !(last && matches!(stmt, Stmt::Return(None)))
                && let Some(values) = initialized
                    .iter()
                    .map(|local| local.map(Value::Local))
                    .collect::<Option<Vec<_>>>()
            {
                let mut place = Scope::new();
                let local = self.bind(
                    &mut place,
                    "$object".into(),
                    Ty::Class(class),
                    Access::Own,
                    BindingFlavor::MutableValue,
                    None,
                )?;
                scope.extend(place.remove("$object").map(|own| ("self".into(), own)));
                body.push(Instruction::Let(local, Value::New(class, mask, values)));
                object = Some(local);
            }
            match stmt {
                Stmt::InitField(name, value) => {
                    let (index, field) = fields
                        .iter()
                        .enumerate()
                        .find(|(_, field)| &field.name == name)
                        .ok_or_else(|| error("unknown constructor field"))?;
                    if initialized[index].is_some() {
                        if !self.has_mutable_default(name) {
                            return Err(error("constructor field initialized twice"));
                        }
                        if object.is_some() {
                            let (mut code, _) =
                                self.statements(scope, std::slice::from_ref(stmt))?;
                            body.append(&mut code);
                            continue;
                        }
                        if field.ty.owner() {
                            return Err(error(
                                "a constructor can replace an owned default only once every field has a value",
                            ));
                        }
                        scope.remove(&format!("$field{index}"));
                    }
                    let value = self
                        .expression_expected(scope, value, Some(field.ty))?
                        .expect(field.ty, true)?;
                    let local = self.bind(
                        scope,
                        format!("$field{index}"),
                        field.ty,
                        if field.ty.owner() {
                            Access::Own
                        } else {
                            Access::Copy
                        },
                        BindingFlavor::Read,
                        None,
                    )?;
                    initialized[index] = Some(local);
                    body.push(Instruction::Let(local, value));
                }
                Stmt::Return(None) if last => {}
                _ if mail::contains_return(std::slice::from_ref(stmt)) => {
                    return Err(error("a constructor can return only at its end"));
                }
                _ => {
                    let (mut code, terminates) =
                        self.statements(scope, std::slice::from_ref(stmt))?;
                    if terminates {
                        return Err(error("constructor never completes"));
                    }
                    body.append(&mut code);
                }
            }
        }
        if let Some(local) = object {
            if scope["self"].moved || !scope["self"].moved_fields.is_empty() {
                return Err(error("constructor gives away the object it returns"));
            }
            body.push(Instruction::Return(Some(Value::Local(local))));
            return Ok(body);
        }
        let values = initialized
            .into_iter()
            .map(|local| {
                local
                    .map(Value::Local)
                    .ok_or_else(|| error("constructor field was never initialized"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        body.push(Instruction::Return(Some(Value::New(class, mask, values))));
        Ok(body)
    }
}

pub(crate) fn parse(source: &str, imports: &[LinkedUnit]) -> Result<Program, String> {
    checked(source, imports, true, None)?.ok_or_else(|| error("main is missing"))
}

/// Check a source library or actor-only unit through the same type and
/// ownership checker. This path cannot produce an executable graph without
/// an actual declared entry, nor silently accept an invalid main.
pub(crate) fn check(source: &str, imports: &[LinkedUnit]) -> Result<(), String> {
    checked(source, imports, false, None).map(|_| ())
}

struct BorrowReport<'a> {
    backend: &'a str,
    compiler_git_sha: &'a str,
    source_path: &'a str,
    source_sha256: &'a str,
    rows: Vec<String>,
}

/// Analyze the actual single-file nominal graph and export the ownership
/// effects observed at its checked semantic operations. Reporting never
/// publishes guest code. Pre-ownership failures do not invent an MIR.
pub(crate) fn borrow_report(
    source: &str,
    source_path: &str,
    source_sha256: &str,
    compiler_git_sha: &str,
    backend: &str,
) -> Result<String, String> {
    if compiler_git_sha.len() != 40
        || !compiler_git_sha.bytes().all(|b| b.is_ascii_hexdigit())
        || source_sha256.len() != 64
        || !source_sha256.bytes().all(|b| b.is_ascii_hexdigit())
        || !matches!(backend, "llvm" | "cranelift")
    {
        return Err(error("invalid borrow report identity"));
    }
    let mut report = BorrowReport {
        backend,
        compiler_git_sha,
        source_path,
        source_sha256,
        rows: Vec::new(),
    };
    let result = checked(source, &[], true, Some(&mut report));
    if report.rows.is_empty() {
        result?;
        return Err(error("no checked functions available for borrow report"));
    }
    Ok(report.rows.join("\n") + "\n")
}

fn checked(
    source: &str,
    imports: &[LinkedUnit],
    require_entry: bool,
    mut report: Option<&mut BorrowReport<'_>>,
) -> Result<Option<Program>, String> {
    let mut graph = ModuleGraph::default();
    let mut root = Parser::new(source)?.unit(false, !require_entry)?;
    let library_module = root.module.is_some();
    if !require_entry
        && !library_module
        && root.classes.is_empty()
        && root.interfaces.is_empty()
        && root.actors.is_empty()
        && root.functions.is_empty()
        && root.file_modules.is_empty()
    {
        return Err(error("source library has no declarations"));
    }
    targets::wrap_result_main(&mut root);
    root.imports = graph.imports(imports)?;
    let mut names: HashSet<&str> = root.imports.keys().map(String::as_str).collect();
    for module in &root.file_modules {
        if let Some((name, _)) = &module.module
            && !names.insert(name)
        {
            return Err(error("duplicate module binding"));
        }
    }
    let root_id = graph.add_root(root);
    graph.check_whole_namespaces(root_id)?;
    let declarations = Declarations::build(graph.units)?;
    let entry = if library_module {
        None
    } else {
        declarations
            .function_names
            .get(&(root_id, "main".into(), 0))
            .copied()
    };
    let root_suspends = if let Some(entry) = entry {
        let signature = &declarations.functions[entry];
        if !signature.public
            || !signature.params.is_empty()
            || !matches!(signature.result, Ty::Int | Ty::Void)
        {
            return Err(error("expected public int or void main without parameters"));
        }
        signature.suspends
    } else {
        if require_entry
            || !library_module
                && declarations
                    .function_names
                    .keys()
                    .any(|(unit, name, _)| *unit == root_id && name == "main")
        {
            return Err(error("expected public int or void main without parameters"));
        }
        false
    };
    let mut functions = Vec::new();
    let mut mail_tasks = HashMap::new();
    let mut uses_text = declarations
        .actors
        .iter()
        .any(|actor| actor.fields.iter().any(|field| field.ty == Ty::Text));
    let mut uses_arrays = false;
    let mut uses_stdout = false;
    let mut uses_process = false;
    let mut uses_http = false;
    let mut uses_cli = false;
    let mut uses_channel_probe = false;
    let mut uses_nio = false;
    let mut tasks = Vec::new();
    let mut uses_pop = false;
    let mut uses_codepoints = false;
    let mut uses_array_set = false;
    let mut serve_callbacks = HashSet::new();
    for (function_index, signature) in declarations.functions.iter().enumerate() {
        let mut checker = Checker {
            declarations: &declarations,
            signature,
            locals: 0,
            local_types: Vec::new(),
            uses_text: false,
            uses_arrays: false,
            uses_stdout: false,
            uses_process: false,
            uses_http: false,
            uses_cli: false,
            uses_channel_probe: false,
            uses_nio: false,
            tail_initial_reads: 0,
            channel_reads: 0,
            tasks: Vec::new(),
            stream_plans: vec![],
            pipe_plans: vec![],
            task_base: tasks.len(),
            capture_limit: None,
            external_reads: HashSet::new(),
            uses_pop: false,
            uses_codepoints: false,
            uses_array_set: false,
            serve_callbacks: HashSet::new(),
            claimed_http: false,
            reply_protocol: None,
            state_taken: HashSet::new(),
            state_initialized: HashSet::new(),
            in_init: false,
            state_guard: None,
            actor_member_stack: Vec::new(),
            member_effects: None,
            member_suspends: None,
            loop_edges: Vec::new(),
            exceptional_ownership: Vec::new(),
            loan_control_depth: 0,
            temporary_loans: HashSet::new(),
            temporary_field_loans: HashSet::new(),
            temporary_exclusive: HashSet::new(),
            suspension_count: 0,
            audit: report.as_ref().map(|_| Audit::new()),
        };
        if let Some(audit) = &mut checker.audit
            && (signature.routine
                || signature.name.contains('<')
                || signature.result.owner() && signature.named_lifetime.is_none()
                || declarations
                    .classes
                    .iter()
                    .any(|class| class.fields.iter().any(|field| field.ty.owner()))
                || !declarations.interfaces.is_empty()
                || signature.actor.is_some()
                || signature.owner.is_some()
                || signature.suspends
                    && signature
                        .params
                        .iter()
                        .any(|formal| formal.ty.owner() && formal.loan != Loan::Take))
        {
            audit.unsupported("callable ownership outside bounded source observation; pinned formal suspend proof unavailable");
        }
        let mut scope = Scope::new();
        let mut mail_task = None;
        let method_effects = declarations.mail_method_effects(function_index);
        checker.member_effects = method_effects;
        let checked_body = (|| -> Result<Vec<Instruction>, String> {
            for param in &signature.params {
                checker.bind(
                    &mut scope,
                    param.name.clone(),
                    param.ty,
                    if param.ty.owner() {
                        if param.loan == Loan::Take {
                            Access::Own
                        } else if param.loan == Loan::BorrowMut {
                            Access::Write
                        } else {
                            Access::Read
                        }
                    } else {
                        Access::Copy
                    },
                    if param.loan == Loan::BorrowMut || param.loan == Loan::Take {
                        BindingFlavor::MutableValue
                    } else {
                        BindingFlavor::Read
                    },
                    None,
                )?;
            }
            if checker.mail_actor().is_some() && method_effects.is_none() {
                mail_task = Some(checker.mail_callback(&mut scope)?);
                return Ok(vec![Instruction::Return(None)]);
            }
            let (mut body, returned) = if let Some(class) = signature.constructor {
                (
                    checker
                        .constructor_body(&mut scope, class)
                        .map_err(|err| format!("{err} in constructor"))?,
                    true,
                )
            } else {
                checker
                    .statements(&mut scope, &signature.body)
                    .map_err(|err| format!("{err} in callable {}", signature.name))?
            };
            if !returned {
                if signature.result != Ty::Void {
                    return Err(error("missing return on a control-flow path"));
                }
                body.push(Instruction::Return(None));
                if let Some(audit) = &mut checker.audit {
                    audit.return_scope(&scope);
                }
            }
            Checker::require_consumed_try_writes(&scope, 0)?;
            Ok(body)
        })();
        if let (Some(report), Some(audit)) = (&mut report, checker.audit.take()) {
            let local = checked_body.as_ref().map(|_| ()).map_err(Clone::clone);
            let row = audit.report(&signature.name, function_index + 1, report, &local);
            report.rows.push(row);
        }
        let body = checked_body?;
        functions.push(Function {
            routine: signature.routine,
            suspends: signature.suspends,
            spawns_tasks: !checker.tasks.is_empty(),
            actor: signature.actor.filter(|_| method_effects.is_none()),
            result: signature.result,
            parameters: signature.params.len(),
            locals: checker.locals,
            local_types: checker.local_types,
            body,
        });
        uses_text |= checker.uses_text;
        uses_arrays |= checker.uses_arrays;
        uses_stdout |= checker.uses_stdout;
        uses_process |= checker.uses_process;
        uses_http |= checker.uses_http;
        uses_cli |= checker.uses_cli;
        uses_channel_probe |= checker.uses_channel_probe;
        uses_nio |= checker.uses_nio;
        tasks.extend(checker.tasks);
        if let Some(task) = mail_task {
            mail_tasks.insert(function_index, tasks.len());
            tasks.push(task);
        }
        uses_pop |= checker.uses_pop;
        uses_codepoints |= checker.uses_codepoints;
        uses_array_set |= checker.uses_array_set;
        serve_callbacks.extend(checker.serve_callbacks);
    }
    purity::check(&declarations, &functions, &tasks)?;
    let channels = declarations
        .channel_types
        .borrow()
        .iter()
        .map(|ty| declarations.actor_value_layout(*ty))
        .collect::<Result<Vec<_>, _>>()?;
    uses_arrays |= declarations.actors.iter().any(ActorSignature::owned_state)
        || tasks.iter().any(|task| task.layout.is_some())
        || !channels.is_empty();
    if uses_http && !mail_tasks.is_empty() {
        return Err(error(
            "general actors are not available in an HTTP server program yet",
        ));
    }
    let mail_actors = declarations.mail_programs(&mail_tasks);
    Ok(entry.map(|entry| Program {
        mail_actors,
        functions,
        entry,
        uses_text,
        uses_arrays,
        uses_stdout,
        uses_process,
        root_suspends,
        uses_http,
        uses_cli,
        uses_channel_probe,
        uses_nio,
        uses_pop,
        uses_codepoints,
        uses_array_set,
        actors: declarations.actors,
        tasks,
        channels,
        serve_callbacks: {
            let mut callbacks: Vec<_> = serve_callbacks.into_iter().collect();
            callbacks.sort_unstable();
            callbacks
        },
    }))
}

#[cfg(test)]
mod library_checks {
    use super::*;

    const ACTOR: &str = r#"define actor Echo as
      susp receive(ActorMail<String> mail): void {
        val request = http.claim(mail.value);
        await request.respond(200, "text/plain", "echo");
        return;
      }
    end"#;

    #[test]
    fn spawn_supervisor_selection_is_explicit_and_authenticated() {
        let actor = r#"
          define class AddRequest implements UnaryRequest<int> as
            pub val int value;
          end
          define unary actor AddService receives AddRequest sends int as
            receive(ActorMail<AddRequest> mail): int { return mail.value.value; }
          end
        "#;
        let source = |body: &str| format!("{actor} pub susp fnc main(): int {{ {body} }}");
        for selection in ["under workers", "with { supervisor = workers; }"] {
            let body = format!(
                "val child = await spawn AddService() {selection}; stop! child; await child.get_done(); return 0;"
            );
            assert!(parse(&source(&body), &[]).is_ok(), "{selection}");
        }
        for body in [
            "val child = await spawn AddService() under root;",
            "val child = await spawn AddService() under workers with { supervisor = workers; };",
            "val child = await spawn AddService() with { supervisor = workers; supervisor = workers; };",
            "val workers = 42; val child = await spawn AddService() under workers;",
            "val pending = task<int> { val child = await spawn AddService() under workers; stop! child; await child.get_done(); return 0; }; return await pending;",
        ] {
            let failure = check(&source(body), &[]).unwrap_err();
            assert!(
                failure.contains("E_SUPERVISOR_SELECTION"),
                "{body}: {failure}"
            );
        }
        let helper = format!(
            "{actor} susp fnc make(): int {{ val child = await spawn AddService() under workers; stop! child; await child.get_done(); return 0; }} pub susp fnc main(): int {{ return await make(); }}"
        );
        let failure = check(&helper, &[]).unwrap_err();
        assert!(failure.contains("E_SUPERVISOR_SELECTION"), "{failure}");
    }

    #[test]
    fn critical_state_take_joins_every_control_edge() {
        let source = |body: &str| {
            format!(
                r#"
                define class Ask implements UnaryRequest<Rep> as pub val int n; end
                define class Rep as pub val int n; end
                define serial actor A receives Ask sends Rep as
                  state {{ let Array<int> x; }}
                  init(): void using state.read, state.write {{
                    self.handle_state(critical-write |s| -> {{ set s.x <- Array.of(1); }});
                    return;
                  }}
                  receive(ActorMail<Ask> mail): void using state.read, state.write {{
                    self.handle_state(critical-write |s| -> {{ {body} }});
                    return;
                  }}
                end
                pub fnc main(): int {{ return 0; }}
                "#
            )
        };
        for body in [
            "val y = take! s.x; set s.x <- Array.of(2);",
            "if mail.value.n > 0 do val y = take! s.x; set s.x <- Array.of(2); fi",
            "val y = take! s.x; if mail.value.n > 0 do set s.x <- Array.of(2); else set s.x <- Array.of(3); fi",
            "val y = take! s.x; if mail.value.n > 0 do throw! new Error(\"x\"); fi set s.x <- Array.of(2);",
            "for (let int i = 0; i < 3; set i <- i + 1) { val y = take! s.x; set s.x <- Array.of(i); }",
        ] {
            assert_eq!(check(&source(body), &[]), Ok(()), "{body}");
        }
        for body in [
            "val y = take! s.x;",
            "if mail.value.n > 0 do val y = take! s.x; else set s.x <- Array.of(2); fi",
            "if mail.value.n > 0 do val y = take! s.x; fi set s.x <- Array.of(2);",
            "val y = take! s.x; if mail.value.n > 0 do set s.x <- Array.of(2); fi",
            "for (let int i = 0; i < 3; set i <- i + 1) { val y = take! s.x; if i > 1 do break; fi set s.x <- Array.of(2); }",
            "for (let int i = 0; i < 3; set i <- i + 1) { val y = take! s.x; if i > 1 do continue; fi set s.x <- Array.of(2); }",
            "val y = take! s.x; for (let int i = 0; i < 1; set i <- i + 1) { set s.x <- Array.of(i); }",
        ] {
            let failure = check(&source(body), &[]).unwrap_err();
            assert!(failure.contains("critical state take"), "{body}: {failure}");
        }
    }

    #[test]
    fn actor_requests_cannot_be_abandoned() {
        let source = |body: &str| {
            format!(
                r#"
                define class Ask implements UnaryRequest<int> as pub val int value; end
                define unary actor Echo receives Ask sends int as
                  receive(ActorMail<Ask> mail): int {{ return mail.value.value; }}
                end
                pub susp fnc main(): int {{
                  val child = await spawn Echo() under workers;
                  {body}
                  stop! child;
                  await child.get_done();
                  return 0;
                }}
                "#
            )
        };
        for body in [
            "val reply = await child.request(new Ask(1));",
            "val pending = child.request(new Ask(1)); val reply = await pending;",
        ] {
            assert_eq!(check(&source(body), &[]), Ok(()), "{body}");
        }
        for body in [
            "child.request(new Ask(1));",
            "val pending = child.request(new Ask(1));",
            "val pending = child.request(new Ask(1)); if process.unix_ms() > 0 do val reply = await pending; fi",
            "for (let int i = 0; i < 300; set i <- i + 1) { child.request(new Ask(i)); }",
            "for (let int i = 0; i < 300; set i <- i + 1) { val pending = child.request(new Ask(i)); if i > 1 do break; fi val reply = await pending; }",
        ] {
            let failure = check(&source(body), &[]).unwrap_err();
            assert!(
                failure.contains("unawaited actor request"),
                "{body}: {failure}"
            );
        }
    }

    #[test]
    fn suspending_calls_cannot_defer_shared_loans() {
        let decl = r#"
          define class Parcel as pub val int value; end
          susp fnc read_later(Parcel p): int {
            await process.sleep_async(10);
            return p.value;
          }
          susp fnc take_later(take! Parcel p): int {
            await process.sleep_async(10);
            return p.value;
          }
          fnc combine(borrow! Parcel p, int n): int { return p.value + n; }
        "#;
        let main = |body: &str| format!("{decl} pub susp fnc main(): int {{ {body} }}");
        for body in [
            "val p = new Parcel(21); val pending = read_later(p); val moved = take! p; return await pending;",
            "val p = new Parcel(21); read_later(borrow! p); return 42;",
        ] {
            let src = main(body);
            for failure in [
                check(&src, &[]).unwrap_err(),
                parse(&src, &[]).err().unwrap(),
            ] {
                assert!(
                    failure.contains("E_BORROW_SUSP_CALL_REQUIRES_IMMEDIATE_AWAIT"),
                    "{failure}"
                );
            }
        }
        for body in [
            "val p = new Parcel(21); val n = await read_later(p); return n + p.value;",
            "val p = new Parcel(21); val n = await read_later(borrow! p); return n + p.value;",
            "val p = new Parcel(21); val n = await take_later(take! p); return n + n;",
        ] {
            let src = main(body);
            assert!(parse(&src, &[]).is_ok(), "{:?}", parse(&src, &[]).err());
        }
        let src = main("val p = new Parcel(21); return combine(p, await read_later(p));");
        let failure = check(&src, &[]).unwrap_err();
        assert!(failure.contains("earlier call argument loan"), "{failure}");
    }

    #[test]
    fn lexical_alias_expires_at_suspension_and_control_flow_joins() {
        let decl = "define class Parcel as pub val int value; end";
        let main = |body: &str| format!("{decl} pub susp fnc main(): int {{ {body} }}");
        for body in [
            "val p = new Parcel(21); const view = borrow! p; await process.sleep_async(1); return view.value;",
            "val p = new Parcel(21); const view = borrow! p; if (p.value == 21) { await process.sleep_async(1); } return view.value;",
            "val p = new Parcel(21); const view = borrow! p; loop { val n = view.value; await process.sleep_async(1); }",
            "val p = new Parcel(21); const view = borrow! p; val ch = Channel<int>.bounded(1); writech ch, 21; return view.value;",
        ] {
            let src = main(body);
            for failure in [
                check(&src, &[]).unwrap_err(),
                parse(&src, &[]).err().unwrap(),
            ] {
                assert!(
                    failure.contains("E_BORROW_ACROSS_SUSPENSION"),
                    "{body}: {failure}"
                );
            }
        }
        for body in [
            "val p = new Parcel(21); const view = borrow! p; val n = view.value; await process.sleep_async(1); return n+n;",
            "val p = new Parcel(21); const view = borrow! p; val n = view.value; await process.sleep_async(1); val moved = take! p; return moved.value+n;",
        ] {
            let src = main(body);
            assert!(parse(&src, &[]).is_ok(), "{:?}", parse(&src, &[]).err());
        }
    }

    #[test]
    fn borrow_report_observes_typed_moves_and_liveness_at_actual_park() {
        let source = |after: &str, before: &str| {
            format!(
                "define class Parcel as pub val int value; end pub susp fnc main(): int {{ val p = new Parcel(21); const view = borrow! p; {before} await process.sleep_async(1); {after} }}"
            )
        };
        let report = |source: &str| {
            borrow_report(
                source,
                "source.atto",
                &"a".repeat(64),
                &"b".repeat(40),
                "cranelift",
            )
            .unwrap()
        };
        let accepted = report(&source("return n + n;", "val n = view.value;"));
        assert!(accepted.contains(r#""verdict":"accept""#));
        assert!(
            accepted.find(r#""op":"EndBorrow""#).unwrap()
                < accepted.find(r#""op":"Suspend""#).unwrap()
        );
        let rejected = report(&source("return view.value;", ""));
        assert!(rejected.contains("E_LOAN_SUSPEND"));
        assert!(
            rejected.find(r#""op":"Suspend""#).unwrap()
                < rejected.find(r#""op":"ReadThrough""#).unwrap()
        );
        assert!(!rejected.contains(r#""op":"EndBorrow""#));
    }

    /// Every path of a graph, as the operations it performs in order.
    fn borrow_report_paths(report: &str, function: &str) -> Vec<String> {
        let row = report
            .lines()
            .find(|row| row.contains(&format!(r#""function":"{function}""#)))
            .expect("function report");
        assert!(!row.contains("mirUnavailable"), "{row}");
        let mut blocks = HashMap::new();
        for block in row.split(r#"{"id":"#).skip(1) {
            let (id, rest) = block.split_once(',').unwrap();
            let (ops, successors) = rest.split_once(r#"],"successors":["#).unwrap();
            let ops = ops
                .split(r#""op":{"op":""#)
                .skip(1)
                .map(|op| op.split('}').next().unwrap().replace('"', ""))
                .collect::<Vec<_>>()
                .join(";");
            let successors = successors
                .split(']')
                .next()
                .unwrap()
                .split(',')
                .filter_map(|id| id.trim().parse::<usize>().ok())
                .collect::<Vec<_>>();
            blocks.insert(id.parse::<usize>().unwrap(), (ops, successors));
        }
        let mut paths = Vec::new();
        let mut stack = vec![(0, String::new())];
        while let Some((id, mut path)) = stack.pop() {
            let (ops, successors) = &blocks[&id];
            path.push_str(ops);
            path.push(';');
            if successors.is_empty() {
                paths.push(path);
            } else {
                stack.extend(successors.iter().map(|next| (*next, path.clone())));
            }
        }
        paths
    }

    #[test]
    fn borrow_report_keeps_implicit_exception_edges_next_to_an_explicit_throw() {
        let report = |body: &str| {
            borrow_report(
                &format!(
                    "define class Parcel as pub val int value; end fnc eat(take! Parcel p): int {{ return p.value; }} fnc risky(): int {{ throw! new Error(\"x\"); }} pub susp fnc main(): int {{ {body} }}"
                ),
                "source.atto",
                &"a".repeat(64),
                &"b".repeat(40),
                "cranelift",
            )
            .unwrap()
        };
        // Reaching the handler after the move needs the edge of a throwing
        // call or await. The explicit throw comes before the move.
        for operation in ["val r = risky();", "await process.sleep_async(1);"] {
            let rejected = report(&format!(
                "val p = new Parcel(21); try {{ if p.value eq 1 do throw! new Error(\"first\"); fi val n = eat(take! p); {operation} }} catch (e) {{ return p.value; }} return 0;"
            ));
            assert!(rejected.contains("E_MOVED"), "{rejected}");
            assert!(
                borrow_report_paths(&rejected, "main")
                    .iter()
                    .any(|path| path
                        .split_once("Move,from:1,")
                        .is_some_and(|(_, after)| after.contains("Read,owner:1"))),
                "{operation}: {rejected}"
            );
        }
        // A handler that never touches the moved owner stays acceptable.
        let accepted = report(
            "val p = new Parcel(21); try { val n = eat(take! p); val r = risky(); return n + r; } catch (e) { return 7; }",
        );
        assert!(accepted.contains(r#""function":"main""#));
        assert!(borrow_report_paths(&accepted, "main").len() >= 3);
    }

    #[test]
    fn borrow_report_drops_condition_moves_on_both_arms() {
        let report = borrow_report(
            "define class Parcel as pub val int value; end fnc eat(take! Parcel p): bool { return p.value eq 21; } pub fnc main(): int { val p = new Parcel(21); if eat(take! p) do return 42; fi return 0; }",
            "source.atto",
            &"a".repeat(64),
            &"b".repeat(40),
            "cranelift",
        )
        .unwrap();
        let paths = borrow_report_paths(&report, "main");
        assert_eq!(paths.len(), 2, "{report}");
        for path in &paths {
            let into = path
                .split_once("Move,from:1,into:")
                .and_then(|(_, rest)| rest.split(';').next())
                .expect("condition move");
            assert!(
                path.contains(&format!("DropIfOwned,owner:{into};")),
                "{path}"
            );
        }
    }

    #[test]
    fn borrow_report_refuses_to_hide_a_loan_held_by_a_suspended_callee() {
        let report = borrow_report(
            "define class Parcel as pub val int value; end susp fnc later(Parcel p): int { await process.sleep_async(1); return p.value; } pub susp fnc main(): int { val p = new Parcel(21); val n = await later(p); return n; }",
            "source.atto",
            &"a".repeat(64),
            &"b".repeat(40),
            "cranelift",
        )
        .unwrap();
        let main = report
            .lines()
            .find(|row| row.contains(r#""function":"main""#))
            .unwrap();
        assert!(main.contains(r#""verdict":"accept""#), "{main}");
        assert!(
            main.contains("loan retained by a suspending callee"),
            "{main}"
        );
    }

    #[test]
    fn generic_borrow_specializations_instantiate_type_and_lifetime_origins() {
        let classes = r#"
          define class Left as pub let int value = 20; end
          define class Right as pub let int value = 22; end
        "#;
        let identity = "fnc identity<T, lifetime! a>(Borrow<T, lt=a> value): Borrow<T, lt=a> { return value; }";
        let valid = format!(
            "{classes}{identity} pub fnc main(): int {{ val x = new Left(); val y = new Right(); val a = identity(x); val b = identity(y); return a.value + b.value; }}"
        );
        assert!(parse(&valid, &[]).is_ok(), "{:?}", parse(&valid, &[]).err());
        let selector = "fnc choose<T, lt! a>(bool first, Borrow<T, lt=a> x, Borrow<T, lt=a> y): Borrow<T, lt=a> { if first do return x; fi return y; }";
        let valid = format!(
            "{classes}{selector} pub fnc main(): int {{ val x = new Left(); val y = new Left(); set y.value <- 22; return choose(true,x,y).value + choose(false,x,y).value; }}"
        );
        assert!(parse(&valid, &[]).is_ok(), "{:?}", parse(&valid, &[]).err());
        for body in [
            "val x = new Left(); val y = new Right(); return choose(true,x,y).value;",
            "val x = new Left(); val y = new Left(); val alias = choose(true,x,y); return alias.value;",
            "val x = new Left(); val alias = identity(x); set x.value <- 42; return alias.value;",
        ] {
            let source = format!("{classes}{identity}{selector} pub fnc main(): int {{ {body} }}");
            assert!(check(&source, &[]).is_err(), "{body}");
        }
        let invalid = format!(
            "{classes} fnc bad<T, lt! a, lt! b>(Borrow<T, lt=a> x, Borrow<T, lt=b> y): Borrow<T, lt=a> {{ return y; }} pub fnc main(): int {{ return 0; }}"
        );
        assert!(check(&invalid, &[]).unwrap_err().contains("E_LIFETIME"));
    }

    #[test]
    fn method_self_and_unique_named_results_bind_the_original_read_owner() {
        let declarations = r#"
          define class Child as pub let int value = 21; end
          define class Parent as
            pub val mut Child child = new Child();
            pub get_child(): Borrow<Child> { return self.child; }
          end
          fnc left<lt! a, lt! b>(Borrow<Child, lt=a> x, Borrow<Child, lt=b> y): Borrow<Child, lt=a> { return x; }
        "#;
        let source = |body: &str| format!("{declarations} pub fnc main(): int {{ {body} }}");
        for body in [
            "val p = new Parent(); val v = p.get_child(); return v.value + v.value;",
            "val x = new Child(); val y = new Child(); val v = left(x,y); set y.value <- 22; return v.value + y.value - 1;",
            "val p = new Parent(); val v = p.get_child(); val old = v.value; set p.child.value <- 22; return old + p.child.value - 1;",
        ] {
            assert!(
                parse(&source(body), &[]).is_ok(),
                "{body}: {:?}",
                parse(&source(body), &[]).err()
            );
        }
        for body in [
            "val p = new Parent(); val v = p.get_child(); set p.child.value <- 22; return v.value;",
            "val x = new Child(); val y = new Child(); val v = left(x,y); set x.value <- 42; return v.value;",
        ] {
            let failure = check(&source(body), &[]).unwrap_err();
            assert!(failure.contains("E_BORROW"), "{failure}");
        }
    }

    #[test]
    fn nominal_default_initializers_construct_fresh_acyclic_owners() {
        let positive = r#"
          define class Child as pub let int value = 21; end
          define class Parent as pub val mut Child child = new Child(); end
          define class Grandparent as pub val mut Parent parent = new Parent(); end
          pub fnc main(): int {
            val first = new Grandparent();
            val second = new Grandparent();
            set first.parent.child.value <- 22;
            return first.parent.child.value + second.parent.child.value - 1;
          }
        "#;
        assert!(
            parse(positive, &[]).is_ok(),
            "{:?}",
            parse(positive, &[]).err()
        );
        for negative in [
            "define class A as pub val A other = new A(); end",
            "define class A as pub val B other = new B(); end define class B as pub val A other = new A(); end",
            "define class A as pub val int required; end define class B as pub val A a = new A(); end",
        ] {
            let source = format!("{negative} pub fnc main(): int {{ return 0; }}");
            let failure = check(&source, &[]).unwrap_err();
            assert!(failure.contains("E_DEFAULT_INITIALIZER"), "{failure}");
        }
    }

    #[test]
    fn imported_default_array_element_type_is_resolved_in_the_declaration_module() {
        let imported = |element: &str| LinkedUnit {
            kind: LinkedImportKind::Module,
            exported_name: "library".into(),
            local_name: "library".into(),
            expected_namespace: None,
            compiler_owned: false,
            source: format!(
                r#"
                define pub module library as
                    define class Entry as pub val int value; end
                    pub define class Box as
                        val mut Array<Entry> rows = new Array<{element}>();
                        pub answer(): int {{ return self.rows.size + 42; }}
                    end
                end
            "#
            ),
            imports: vec![],
            source_identity: Some(PathBuf::from("/library.atto")),
        };
        let source = "pub fnc main(): int { val b = new library.Box(); return b.answer(); }";
        assert!(parse(source, &[imported("Entry")]).is_ok());
        assert!(
            check(source, &[imported("int")])
                .unwrap_err()
                .contains("initializer type mismatch")
        );
    }

    #[test]
    fn fresh_temporary_call_loan_does_not_implicitly_consume_or_project_an_owner() {
        let declarations = r#"
          define class Item as pub let int value = 42; end
          define class Holder as pub val Item item; end
          fnc make(): Item { return new Item(); }
          fnc make_holder(): Holder { return new Holder(new Item()); }
          fnc read(Item item): int { return item.value; }
        "#;
        let source = |body: &str| format!("{declarations} pub fnc main(): int {{ {body} }}");
        for body in [
            "return read(make());",
            "return read(borrow! make());",
            "return read(new Item());",
        ] {
            assert!(parse(&source(body), &[]).is_ok(), "{body}");
        }
        let projected = check(&source("return read(make_holder().item);"), &[]).unwrap_err();
        assert!(projected.contains("E_BORROW_AMBIGUOUS"), "{projected}");
        for body in [
            "val owner = make(); return read(take! owner);",
            "val owner = make(); return read(borrow! take! owner);",
        ] {
            assert!(
                check(&source(body), &[]).unwrap_err().contains("E_BORROW"),
                "{body}"
            );
        }
    }

    #[test]
    fn named_arguments_bind_resolved_formals_in_source_order() {
        let declarations = r#"
            define class Item as pub val int value; end
            fnc combine(int first, int second): int { return first*10+second; }
            fnc read(Item first, Item second): int { return first.value+second.value; }
            fnc consume(take! Item first, Item second): int { return first.value+second.value; }
        "#;
        let source = |body: &str| format!("{declarations} pub fnc main(): int {{ {body} }}");
        for body in [
            "return combine(second:2,first:4);",
            "return combine(4,second=2);",
            "val a=new Item(20); val b=new Item(22); return consume(second:b,first:take! a);",
        ] {
            assert!(parse(&source(body), &[]).is_ok(), "{body}");
        }
        let ordered_effects = r#"
            define class Counter as pub let int value=0; end
            fnc step(mut Counter c, int digit): int {
                set c.value <- c.value*10+digit;
                return c.value;
            }
            fnc combine(int first,int second):int { return first*2+second; }
            pub fnc main():int {
                val c=new Counter();
                return combine(second:step(borrow! c,2),first=step(borrow! c,0));
            }
        "#;
        assert!(parse(ordered_effects, &[]).is_ok());
        for (body, diagnostic) in [
            (
                "val a=new Item(21); return read(second:take! a,first:a);",
                "E_BORROW",
            ),
            (
                "val a=new Item(21); return consume(second:a,first:take! a);",
                "E_BORROW",
            ),
            (
                "val a=new Item(21); return consume(first:take! a,second:a);",
                "E_MOVED",
            ),
            ("return combine(first:4,first:2);", "duplicate"),
            ("return combine(second:2,4);", "positional argument"),
            (
                "return combine(unknown:4,second:2);",
                "unknown named argument",
            ),
        ] {
            let failure = check(&source(body), &[]).unwrap_err();
            assert!(failure.contains(diagnostic), "{body}: {failure}");
        }
    }

    #[test]
    fn class_field_rebinding_does_not_grant_referent_mutation() {
        let source = |modifier: &str| {
            format!(
                r#"
            define class Child as pub let int value = 21; end
            define class Parent as pub {modifier} Child child; end
            fnc update(mut Parent p): void {{ set p.child.value <- p.child.value + 1; return; }}
            pub fnc main(): int {{ val p = new Parent(new Child()); update(borrow! p); return p.child.value; }}
        "#
            )
        };
        for readonly in ["let", "val"] {
            let failure = check(&source(readonly), &[]).unwrap_err();
            assert!(failure.contains("E_MUTABILITY"), "{failure}");
        }
        for writable in ["let mut", "val mut"] {
            assert!(parse(&source(writable), &[]).is_ok(), "{writable}");
        }
    }

    #[test]
    fn inferred_field_result_preserves_parent_loan_until_its_last_use() {
        let declarations = r#"
          define class Child as pub let int value = 21; end
          define class Parent as pub let mut Child child; end
          fnc child(Parent p): Borrow<Child> { return p.child; }
          fnc update(mut Parent p): void { set p.child.value <- p.child.value + 1; return; }
        "#;
        let source = |body: &str| format!("{declarations} pub fnc main(): int {{ {body} }}");
        let positive = source(
            "val p = new Parent(new Child()); val view = child(p); val old = view.value; update(borrow! p); return old + p.child.value - 1;",
        );
        assert!(
            parse(&positive, &[]).is_ok(),
            "{:?}",
            parse(&positive, &[]).err()
        );
        let immediate = source(
            "val p = new Parent(new Child()); val old = child(p).value; update(borrow! p); return old + p.child.value - 1;",
        );
        assert!(
            parse(&immediate, &[]).is_ok(),
            "{:?}",
            parse(&immediate, &[]).err()
        );
        let negative = source(
            "val p = new Parent(new Child()); val view = child(p); update(borrow! p); return view.value;",
        );
        let failure = check(&negative, &[]).unwrap_err();
        assert!(failure.contains("E_BORROW"), "{failure}");
        for body in [
            "val p = new Parent(new Child()); val view = child(p); set view.value <- 42; return view.value;",
            "val p = new Parent(new Child()); val view = child(p); val moved = take! view; return moved.value;",
            "val p = new Parent(new Child()); val view = child(p); val moved = take! p; return view.value;",
            "val view = child(new Parent(new Child())); return view.value;",
            "val p = new Parent(new Child()); val view = child(p); if true do update(borrow! p); fi return view.value;",
        ] {
            assert!(check(&source(body), &[]).is_err(), "{body}");
        }
        for invalid in [
            "fnc wrong(Parent p, Parent q): Borrow<Child> { return p.child; }",
            "fnc wrong(mut Parent p): Borrow<Child> { return p.child; }",
            "fnc wrong(Parent p): Borrow<Child> { val local = new Child(); return local; }",
        ] {
            let source = format!("{declarations} {invalid} pub fnc main(): int {{ return 0; }}");
            assert!(
                check(&source, &[]).unwrap_err().contains("E_LIFETIME"),
                "{invalid}"
            );
        }
    }

    #[test]
    fn named_lifetime_returns_are_checked_input_loans_and_immediate_scalar_reads() {
        let item = "define class Item as pub val int value; end ";
        let same = "fnc pick<lt! a>(bool first, Borrow<Item, lt=a> left, Borrow<Item, lt=a> right): Borrow<Item, lt=a> { if first do return left; fi return right; }";
        let distinct = "fnc pick<lt! a, lifetime! b>(bool first, Borrow<Item, lt=a> left, Borrow<Item, lt=b> right): Borrow<Item, lt=a> { return left; }";
        let caller = |body: &str| {
            format!("pub fnc main(): int {{ val x = new Item(17); val y = new Item(25); {body} }}")
        };
        let valid = caller("return pick(true, x, y).value + pick(false, y, x).value;");
        for function in [same, distinct] {
            let source = format!("{item}{function}{valid}");
            assert!(check(&source, &[]).is_ok(), "{:?}", check(&source, &[]));
            assert!(
                parse(&source, &[]).is_ok(),
                "{:?}",
                parse(&source, &[]).err()
            );
        }

        for (marker, name) in [("lt!", "a"), ("lifetime!", "b")] {
            let original = format!("{marker} {name}");
            for separator in [" ", "\t", "\n", " /* comment */ ", " // comment\n"] {
                let function = distinct.replace(&original, &format!("{marker}{separator}{name}"));
                let source = format!("{item}{function}{valid}");
                assert!(
                    check(&source, &[]).is_ok(),
                    "{function}: {:?}",
                    check(&source, &[])
                );
                assert!(
                    parse(&source, &[]).is_ok(),
                    "{function}: {:?}",
                    parse(&source, &[]).err()
                );
            }
            for separator in ["", "/**/", "// comment\n"] {
                let function = distinct.replace(&original, &format!("{marker}{separator}{name}"));
                let source = format!("{item}{function}{valid}");
                for failure in [
                    check(&source, &[]).unwrap_err(),
                    parse(&source, &[]).err().unwrap(),
                ] {
                    assert!(
                        failure.contains("E_LIFETIME") && failure.contains("ASCII whitespace"),
                        "{function}: {failure}"
                    );
                }
            }
        }

        let failures = [
            distinct.replace("return left;", "return right;"),
            distinct.replace("return left;", "return new Item(7);"),
            distinct.replace("lifetime! b", "lifetime ! b"),
            distinct.replace("lifetime! b", "lt! a"),
            distinct.replace("lt=b", "lt=c"),
            distinct.replace("lt=b", "b"),
            distinct
                .replace("lt! a", "lt! static")
                .replace("lt=a", "lt=static"),
            distinct.replace("fnc pick", "pub fnc pick"),
            distinct.replace("fnc pick", "susp fnc pick"),
        ];
        for function in failures {
            let source = format!("{item}{function}{valid}");
            for failure in [
                check(&source, &[]).unwrap_err(),
                parse(&source, &[]).err().unwrap(),
            ] {
                assert!(failure.contains("E_LIFETIME"), "{function}: {failure}");
            }
        }
        for body in [
            "val view = pick(true, x, y); return view.value;",
            "return pick(true, new Item(17), y).value;",
            "const view = borrow! x; return pick(true, view, y).value;",
            "set pick(true, x, y).value <- 42; return 0;",
        ] {
            let source = format!("{item}{same}{}", caller(body));
            let failure = check(&source, &[]).unwrap_err();
            assert!(failure.contains("E_LIFETIME"), "{body}: {failure}");
        }
        let source = format!(
            "{item}{same}{}",
            caller("val q = take! x; return pick(true, x, y).value;")
        );
        let failure = check(&source, &[]).unwrap_err();
        assert!(failure.contains("use after move: x"), "{failure}");
        let unsupported_storage = format!(
            "{item} define class Holder as pub val Borrow<Item, lt=a> item; end pub fnc main(): int {{ return 42; }}"
        );
        let failure = check(&unsupported_storage, &[]).unwrap_err();
        assert!(failure.contains("E_LIFETIME"), "{failure}");
    }

    #[test]
    fn owner_moves_follow_break_continue_and_exception_edges() {
        let decl = "define class Parcel as pub val int value; end";
        let main = |body: &str| format!("{decl} pub fnc main(): int {{ {body} }}");
        for body in [
            "val p = new Parcel(21); loop { if p.value eq 21 do val q = take! p; break; fi } return p.value + p.value;",
            "val p = new Parcel(21); try { if p.value eq 21 do val q = take! p; throw! new Error(\"fail\"); fi } catch (e) { return p.value + p.value; } return 0;",
            "val p = new Parcel(21); try { val q = take! p; throw! new Error(\"fail\"); } catch (e) { return p.value + p.value; }",
            "val p = new Parcel(21); val values = Array.of(21); for (const item of values) { if item eq 21 do val q = take! p; break; fi } return p.value;",
        ] {
            let src = main(body);
            for failure in [
                check(&src, &[]).unwrap_err(),
                parse(&src, &[]).err().unwrap(),
            ] {
                assert!(failure.contains("use after move: p"), "{body}: {failure}");
            }
        }
        let continued = main(
            "val p = new Parcel(21); loop { if p.value eq 21 do val q = take! p; continue; fi break; } return 42;",
        );
        let failure = check(&continued, &[]).unwrap_err();
        assert!(failure.contains("loop-carried owner move"), "{failure}");
        for body in [
            "val p = new Parcel(21); loop { val local = new Parcel(p.value); val q = take! local; if q.value eq 21 do break; fi } return p.value + p.value;",
            "val p = new Parcel(21); try { val local = new Parcel(p.value); val q = take! local; if q.value eq 21 do throw! new Error(\"fail\"); fi } catch (e) { return p.value + p.value; } return 0;",
            "val p = new Parcel(21); loop { if p.value eq 21 do val q = take! p; break; fi } return 42;",
            "val p = new Parcel(21); loop { if p.value eq 21 do val q = take! p; return q.value + q.value; fi break; } return p.value + p.value;",
            "val p = new Parcel(21); try { if p.value eq 21 do val q = take! p; throw! new Error(\"fail\"); fi } catch (e) { return 42; } return 0;",
        ] {
            let src = main(body);
            assert!(
                parse(&src, &[]).is_ok(),
                "{body}: {:?}",
                parse(&src, &[]).err()
            );
        }
    }

    #[test]
    fn suspension_cannot_revive_loans_on_loop_or_exception_edges() {
        let decl = "define class Parcel as pub val int value; end";
        let main = |body: &str| format!("{decl} pub susp fnc main(): int {{ {body} }}");
        for body in [
            "val p = new Parcel(21); const view = borrow! p; loop { if p.value eq 21 do await process.sleep_async(1); break; fi } return view.value + view.value;",
            "val p = new Parcel(21); const view = borrow! p; loop { if p.value eq 21 do await process.sleep_async(1); continue; fi break; } return view.value + view.value;",
            "val p = new Parcel(21); const view = borrow! p; try { if p.value eq 21 do await process.sleep_async(1); return 42; fi } catch (e) { return view.value + view.value; } return 42;",
            "val p = new Parcel(21); const view = borrow! p; for (let i = 0; i < 1; set i <- i + 1) { await process.sleep_async(1); } return view.value + view.value;",
            "val p = new Parcel(21); const view = borrow! p; val values = Array.of(21); for (const item of values) { await process.sleep_async(1); } return view.value + view.value;",
        ] {
            let src = main(body);
            for failure in [
                check(&src, &[]).unwrap_err(),
                parse(&src, &[]).err().unwrap(),
            ] {
                assert!(
                    failure.contains("E_BORROW_ACROSS_SUSPENSION")
                        && failure.contains("control flow"),
                    "{body}: {failure}"
                );
            }
        }
        // A synchronous loop/try with a lexical read loan and a genuine
        // last use before a separate suspension still admit normally.
        for body in [
            "val p = new Parcel(21); const view = borrow! p; loop { val n = view.value; break; } return view.value + view.value;",
            "val p = new Parcel(21); const view = borrow! p; try { val n = view.value; } catch (e) { return view.value; } return view.value + view.value;",
            "val p = new Parcel(21); const view = borrow! p; val n = view.value; await process.sleep_async(1); loop { await process.sleep_async(1); break; } val owner = take! p; return owner.value + n;",
            "val p = new Parcel(21); loop { await process.sleep_async(1); break; } return p.value + p.value;",
        ] {
            let src = main(body);
            assert!(
                parse(&src, &[]).is_ok(),
                "{body}: {:?}",
                parse(&src, &[]).err()
            );
        }
    }

    #[test]
    fn mutable_formals_resolve_borrow_operator_without_forging_authority() {
        let declarations = r#"
          define class Cell as
            pub let int value = 0;
          end
          define interface Writer as
            pub write(mut Cell target): int;
          end
          define class SetWriter implements Writer as
            pub write(mut Cell target): int {
              set target.value <- 42;
              return target.value;
            }
          end
          define class CtorProbe as
            pub val int snapshot;
            pub constructor(mut Cell target) {
              self.snapshot = target.value;
            }
          end
          fnc change(mut Cell target): void {
            set target.value <- 42;
            return;
          }
          fnc inspect(borrow! Cell target): int { return target.value; }
          fnc conflict(mut Cell target, borrow! Cell other): int {
            return target.value + other.value;
          }
          fnc reverse(borrow! Cell other, mut Cell target): int {
            return target.value + other.value;
          }
        "#;
        let main = |body: &str| format!("{declarations} pub fnc main(): int {{ {body} }}");
        let positive = main(
            r#"
          val cell = new Cell();
          change(borrow! cell);
          val writer = new SetWriter();
          writer.write(borrow! cell);
          val Writer interface_writer = new SetWriter();
          interface_writer.write(borrow! cell);
          val probe = new CtorProbe(borrow! cell);
          val independent = new Cell();
          conflict(borrow! cell, borrow! independent);
          return inspect(borrow! cell);
        "#,
        );
        assert!(check(&positive, &[]).is_ok(), "{:?}", check(&positive, &[]));
        let legacy = main("val cell = new Cell(); change(borrow! mut cell); return cell.value;");
        assert!(check(&legacy, &[]).is_ok(), "{:?}", check(&legacy, &[]));
        for body in [
            "val cell = new Cell(); change(mut cell); return cell.value;",
            "val cell = new Cell(); conflict(mut cell, borrow! cell); return 0;",
        ] {
            let diagnostic = check(&main(body), &[]).unwrap_err();
            assert!(
                diagnostic.contains("E_CALLSITE_MUT_REQUIRES_BORROW"),
                "{diagnostic}"
            );
        }
        for body in [
            "val cell = new Cell(); change(cell); return cell.value;",
            "val cell = new Cell(); val view = borrow! cell; change(borrow! view); return 0;",
            "val cell = new Cell(); conflict(borrow! cell, borrow! cell); return 0;",
            "val cell = new Cell(); reverse(borrow! cell, borrow! cell); return 0;",
            "val cell = new Cell(); val view = borrow! cell; val Writer writer = new SetWriter(); writer.write(borrow! cell); return 0;",
            "val cell = new Cell(); val view = borrow! cell; val probe = new CtorProbe(borrow! cell); return 0;",
        ] {
            assert!(check(&main(body), &[]).is_err(), "{body}");
        }
        let escape = format!(
            "{declarations} fnc escape(mut Cell target): Cell {{ return target; }} pub fnc main(): int {{ return 0; }}"
        );
        assert!(check(&escape, &[]).is_err());
        let suspend = format!(
            "{declarations} susp fnc park(mut Cell target): int {{ await process.sleep_async(1); return target.value; }} pub susp fnc main(): int {{ val cell = new Cell(); return await park(borrow! cell); }}"
        );
        let diagnostic = check(&suspend, &[]).unwrap_err();
        assert!(
            diagnostic.contains("exclusive call loan cannot cross suspension"),
            "{diagnostic}"
        );
        let future = r#"
          fnc response(mut HttpExchange exchange): Future<void> {
            return exchange.respond(200, "text/plain", "ok");
          }
          define actor Echo as
            susp receive(ActorMail<String> mail): void {
              val exchange = http.claim(mail.value);
              await response(borrow! exchange);
              return;
            }
          end
        "#;
        let diagnostic = check(future, &[]).unwrap_err();
        assert!(
            diagnostic.contains("cannot consume a borrowed Future"),
            "{diagnostic}"
        );
        let discard = r#"
          fnc middleware(mut HttpExchange exchange): bool {
            exchange.respond(403, "text/plain", "denied");
            return false;
          }
        "#;
        assert!(check(discard, &[]).is_ok(), "{:?}", check(discard, &[]));
        let store = discard.replace("exchange.respond", "val pending = exchange.respond");
        assert!(
            check(&store, &[])
                .unwrap_err()
                .contains("borrowed response Future cannot be stored")
        );
        let independent_future = format!(
            r#"{declarations}
              fnc response(mut Cell target, take! HttpExchange mut exchange): Future<void> {{
                set target.value <- 42;
                return exchange.respond(200, "text/plain", "ok");
              }}
              define actor Echo as
                susp receive(ActorMail<String> mail): void {{
                  val exchange = http.claim(mail.value);
                  val cell = new Cell();
                  await response(borrow! cell, take! exchange);
                  return;
                }}
              end
            "#,
        );
        assert!(
            check(&independent_future, &[]).is_ok(),
            "{:?}",
            check(&independent_future, &[])
        );
        let routine = format!(
            "{declarations} routine log_value(mut Cell target): void {{ stdio.println(target.value); return; }} pub routine main(): int {{ val cell = new Cell(); log_value(borrow! cell); return 0; }}"
        );
        let diagnostic = check(&routine, &[]).unwrap_err();
        assert!(
            diagnostic.contains("exclusive call loan requires proof of nonparking routine"),
            "{diagnostic}"
        );
    }

    #[test]
    fn explicit_use_namespace_retains_the_file_namespace() {
        let canonical = "use namespace nats.core; pub fnc main(): int { return 0; }";
        let alternate = "namespace nats.core; pub fnc main(): int { return 0; }";
        for source in [canonical, alternate] {
            let unit = Parser::new(source).unwrap().unit(false, false).unwrap();
            assert_eq!(unit.namespace.as_deref(), Some("nats.core"));
            assert!(check(source, &[]).is_ok());
        }
        assert!(check("use module nats; pub fnc main(): int { return 0; }", &[]).is_err());
        assert!(
            check(
                "use namespace nats; namespace other; pub fnc main(): int { return 0; }",
                &[]
            )
            .is_err()
        );
    }
    #[test]
    fn check_library_validates_actor_without_fabricating_entry() {
        assert!(check(ACTOR, &[]).is_ok());
        assert!(parse(ACTOR, &[]).is_err());
        let invalid = ACTOR.replace("return;", "return 42;");
        assert!(check(&invalid, &[]).is_err());
    }

    #[test]
    fn check_library_distinguishes_invalid_main_and_module() {
        assert!(check("pub fnc main(int x): int { return x; }", &[]).is_err());
        assert!(check("fnc main(): int { return 42; }", &[]).is_err());
        assert!(check("", &[]).is_err());
        let module = "define pub module helper as pub fnc answer(): int { return 42; } end";
        assert!(check(module, &[]).is_ok());
        assert!(parse(module, &[]).is_err());
    }
    #[test]
    fn emitting_actor_mail_is_affine_and_cannot_be_aliased() {
        let source = |body: &str| {
            format!(
                r#"define class Row as pub val int n; end
            define serial actor Stage receives Row emits Row as
            susp receive(ActorMail<Row> mail):void {{ {body} }} end"#
            )
        };
        assert!(check(&source("await emit(take! mail.value);"), &[]).is_ok());
        for body in [
            "val alias = mail; await emit(take! mail.value);",
            "await emit(take! mail.value); await emit(take! mail.value);",
            "val borrowed = mail.value; await emit(take! mail.value);",
            "await emit(mail.value);",
        ] {
            assert!(check(&source(body), &[]).is_err(), "{body}");
        }
    }
    #[test]
    fn union_mail_type_patterns_borrow_the_narrowed_request() {
        let source = r#"define class Ping implements UnaryRequest<int> as
  pub val int n;
end
define class Probe implements UnaryRequest<bool> as
  pub val bool enabled;
end
define serial actor Reader receives Ping | Probe sends int | bool as
  state { let int count = 0; }
  init() using state.write {}
  receive(ActorMail<Ping | Probe> mail): void using state.read {
    do match mail.value over
      on is Ping as val request -> { mail.respond_with(request.n).unwrap(); }
      on is Probe as val request -> { mail.respond_with(request.enabled).unwrap(); }
    end
  }
end
pub susp fnc main() -> int {
  val reader = await spawn Reader();
  val first = await reader.request(new Ping(42));
  val second = await reader.request(new Probe(true));
  stop! reader;
  await reader.get_done();
  if !second.unwrap() do return 1; fi
  return first.unwrap();
}"#;
        assert!(check(source, &[]).is_ok(), "{:?}", check(source, &[]));
        let direct = source.replace("on is ", "is ").replace("as val ", "as ");
        assert!(check(&direct, &[]).is_ok());
        for (old, new, diagnostic) in [
            ("as val request", "as request", "expected val"),
            ("as val request", "as let request", "expected val"),
            ("on is Ping", "on is Probe", "duplicate actor message arm"),
            (
                "respond_with(request.n)",
                "respond_with(false)",
                "type mismatch",
            ),
            (
                "mail.respond_with(request.n)",
                "val stolen = take! request; mail.respond_with(stolen.n)",
                "take requires an owner",
            ),
        ] {
            let invalid = source.replacen(old, new, 1);
            let failure = check(&invalid, &[]).expect_err("invalid actor match");
            assert!(failure.contains(diagnostic), "{invalid}: {failure}");
        }
    }

    #[test]
    fn immediate_channel_write_is_an_exhaustive_affine_outcome() {
        let source = |payload: &str, action: &str| {
            format!(
                r#"pub susp fnc main(): int {{
                    val channel = Channel<Array<int>>.bounded(1);
                    val item = Array.of(42);
                    val receipt = try writech channel, {payload};
                    {action}
                    return 0;
                }}"#
            )
        };
        let exhaustive = r#"do match<void> receipt over
            on Accepted -> {},
            on Full(owner) -> { writech channel, take! owner; },
            on Closed(owner) -> { if owner.get(0) != 42 do return 1; fi }
        end"#;
        assert!(check(&source("take! item", exhaustive), &[]).is_ok());
        assert!(check(&source("item", exhaustive), &[]).is_err());
        assert!(check(&source("take! item", ""), &[]).is_err());
        assert!(check(&source("take! item", "return item.get(0);"), &[]).is_err());
        let missing = "do match<void> receipt over on Accepted -> {} end";
        assert!(check(&source("take! item", missing), &[]).is_err());
        let duplicated = exhaustive.replace("on Closed(owner)", "on Full(owner)");
        assert!(check(&source("take! item", &duplicated), &[]).is_err());
    }
    #[test]
    fn byte_option_rebind_requires_move_and_independent_slot() {
        let source = r#"pub susp fnc main(): int {
          let Option<Bytes> carry = None;
          set carry <- Some(Bytes.from_list([42]));
          val held = take! carry;
          set carry <- None;
          val original = (take! held).unwrap();
          if original.byte_at(0) != 42 do return 1; fi
          original.close();
          return 0;
        }"#;
        assert!(check(source, &[]).is_ok(), "{:?}", check(source, &[]));
        assert!(
            check(
                &source.replace("set carry <- None;", "carry.is_some();"),
                &[]
            )
            .is_err()
        );
        assert!(
            check(
                &source.replace("let Option<Bytes>", "val Option<Bytes>"),
                &[]
            )
            .is_err()
        );
    }
    #[test]
    fn byte_owners_and_socket_halves_do_not_alias() {
        let source = |body: &str| format!(r#"pub susp fnc main(): int {{ {body} return 0; }}"#);
        assert!(check(&source("val bytes = Bytes.from_list([0, 255]); val copy = bytes.copy(); bytes.close(); copy.close();"), &[]).is_ok());
        assert!(check(&source("val bytes = Bytes.empty(); val moved = bytes.take(); bytes.size(); moved.close();"), &[]).is_err());
        assert!(
            check(
                &source("val bytes = Bytes.empty(); bytes.close(); bytes.close();"),
                &[]
            )
            .is_err()
        );
        let split = r#"val listener = await network.listen_async("127.0.0.1", 0);
            val socket = await listener.accept_async();
            val (input, output) = socket.split();"#;
        let valid = format!(
            "{split} val read = task<int> {{ await input.close_async(); return 0; }}; await output.close_async(); await read;"
        );
        assert!(
            check(&source(&valid), &[]).is_ok(),
            "{:?}",
            check(&source(&valid), &[])
        );
        for invalid in [
            format!("{split} await socket.close_async();"),
            format!("{split} await input.write_owned_bytes_async(Bytes.empty());"),
            format!(
                "{split} val read = task<int> {{ await input.close_async(); return 0; }}; await input.close_async();"
            ),
            format!(
                "{split} val first = task<int> {{ await input.close_async(); return 0; }}; val second = task<int> {{ await input.close_async(); return 0; }};"
            ),
            "network.listen_async(\"127.0.0.1\", 0);".into(),
        ] {
            assert!(check(&source(&invalid), &[]).is_err(), "{invalid}");
        }
        assert!(
            check(
                "susp fnc bad(borrow! NioReader input): void { await input.close_async(); }",
                &[]
            )
            .is_err()
        );
    }
    #[test]
    fn explicit_shared_val_loans_keep_rooted_read_only_permission() {
        let declarations = "define class Meter as pub let int reading = 21; end";
        let program = |body: &str| format!("{declarations} pub fnc main(): int {{ {body} }}");
        let shared_loans = "val m = new Meter(); val Meter a = borrow! m; val b = borrow! a;";
        let positive = program(&format!("{shared_loans} return a.reading + b.reading;"));
        assert!(check(&positive, &[]).is_ok(), "{:?}", check(&positive, &[]));
        for tail in [
            "set a.reading <- 42; return b.reading;",
            "set m.reading <- 42; return b.reading;",
            "val moved = take! a; return moved.reading;",
            "val moved = take! m; return b.reading;",
            "val exclusive = borrow! mut a; return exclusive.reading;",
            "val exclusive = borrow! mut m; return exclusive.reading;",
        ] {
            let source = program(&format!("{shared_loans} {tail}"));
            assert!(check(&source, &[]).is_err(), "{tail}");
        }
        let implicit_alias = program("val m = new Meter(); val alias = m; return alias.reading;");
        assert!(check(&implicit_alias, &[]).is_err());

        let suspended = |tail: &str, before: &str| {
            format!(
                "{declarations} pub susp fnc main(): int {{ {shared_loans} {before} await process.sleep_async(1); {tail} }}"
            )
        };
        let last_use = suspended("return n;", "val n = a.reading + b.reading;");
        assert!(check(&last_use, &[]).is_ok(), "{:?}", check(&last_use, &[]));
        let live = suspended("return b.reading;", "");
        assert!(
            check(&live, &[])
                .unwrap_err()
                .contains("E_BORROW_ACROSS_SUSPENSION")
        );

        let report = borrow_report(
            &positive,
            "source.atto",
            &"a".repeat(64),
            &"b".repeat(40),
            "cranelift",
        )
        .unwrap();
        assert!(report.contains(r#""verdict":"accept""#));
        assert_eq!(report.matches(r#""op":"Borrow""#).count(), 2);
        assert!(report.matches(r#""op":"ReadThrough""#).count() >= 2);
        assert_eq!(report.matches(r#""op":"EndBorrow""#).count(), 2);
    }

    #[test]
    fn partial_move_does_not_bypass_persistent_projection_loan() {
        let source = r#"define class Pair as
          pub val mut Array<int> left;
          pub val mut Array<int> right;
        end
        pub fnc main(): int {
          val mut pair = new Pair(new Array<int>(), new Array<int>());
          val left = take! pair.left;
          val mut loan = borrow! mut pair.right;
          return pair.right.size;
        }"#;
        let positive = source.replace("return pair.right.size;", "return loan.size;");
        assert!(check(&positive, &[]).is_ok(), "{:?}", check(&positive, &[]));
        assert!(check(source, &[]).is_err());
    }
}
