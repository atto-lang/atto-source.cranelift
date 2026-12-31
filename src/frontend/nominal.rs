//! Typed nominal source frontend for native synchronous roots.
//! Owned record and shared-reference types retain their declaration identity.
//! All guest expressions are lowered to a typed graph before native emission.
use crate::functional_pipelines::{LinkedImportKind, LinkedUnit};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
#[path = "nominal_http.rs"]
mod http;
pub(crate) use http::HttpOp;
#[path = "nominal_cli.rs"]
mod cli;
#[path = "nominal_nio.rs"]
mod nio;
pub(crate) use cli::{CliOp, DB_ERROR_SCHEMA, IO_ERROR_SCHEMA, SELECT_RESULT_SCHEMA};
pub(crate) use nio::{BytesOp, NIO_PAIR_SCHEMA, NioOp};
#[path = "nominal_actor.rs"]
mod generic_actor;
#[path = "nominal_stream.rs"]
mod stream;
pub(crate) use generic_actor::{
    ActorProtocol, ActorValueLayout, ActorValueShape, GenericActorSignature, MAIL_SCHEMA,
    PIPE_ERROR_SCHEMA, PipeActorSignature, REPLY_ERROR_SCHEMA, REQUEST_ERROR_SCHEMA,
};
pub(crate) use stream::StreamStage;

const MAX_SOURCE: usize = 64 * 1024;
const MAX_TOKENS: usize = 32768;
const MAX_DEPTH: usize = 48;
const MAX_FIELDS: usize = 16;
const MAX_ARGUMENTS: usize = 128;
const MAX_FUNCTIONS: usize = 512;
const MAX_CLASSES: usize = 512;
const MAX_LOCALS: usize = 256;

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
            at = quoted_source::scan_quoted(source, at)?;
        } else if bytes[at].is_ascii_alphabetic() || bytes[at] == b'_' {
            at += 1;
            while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
                at += 1;
            }
            if matches!(
                &source[begin..at],
                "borrow" | "share" | "take" | "copy" | "stop" | "throw" | "trap"
            ) && bytes.get(at) == Some(&b'!')
                && bytes.get(at + 1) != Some(&b'=')
            {
                at += 1;
                if &source[begin..at] == "copy!" && bytes.get(at) == Some(&b'!') {
                    at += 1;
                }
            }
        } else if bytes[at].is_ascii_digit() {
            at += 1;
            while at < bytes.len() && (bytes[at].is_ascii_digit() || bytes[at] == b'_') {
                at += 1;
            }
        } else if source[at..].starts_with(">>>") {
            at += 3;
        } else if ["->", "<-", "==", "!=", "<=", ">=", "&&", "||", "++", "|>"]
            .iter()
            .any(|op| source[at..].starts_with(op))
        {
            at += 2;
        } else if b"(){}[]:;,<>.+-*/!?=^|&#".contains(&bytes[at]) {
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
    Spawn(TypeSyntax, Vec<Expr>, Option<i64>),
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
    WriteChannel(Expr, Expr),
    Cooperate,
    Try(Vec<Stmt>, String, Vec<Stmt>),
    Return(Option<Expr>),
    If(Expr, Vec<Stmt>, Vec<Stmt>),
    Eval(Expr),
}

struct RawUnit {
    namespace: Option<String>,
    module: Option<(String, bool)>,
    classes: Vec<RawClass>,
    interfaces: Vec<RawInterface>,
    actors: Vec<RawActor>,
    functions: Vec<RawFunction>,
    imports: HashMap<String, usize>,
    provider: Option<cli::Provider>,
}
struct Parser {
    tokens: Vec<String>,
    at: usize,
}
impl Parser {
    fn new(source: &str) -> Result<Self, String> {
        Ok(Self {
            tokens: lex(source)?,
            at: 0,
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
            });
        }
        let name = self.path()?;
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
        Ok(TypeSyntax { name, args })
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
                    .is_some_and(|token| token == ":")
                {
                    let name = self.name()?;
                    self.need(":")?;
                    args.push(Expr::NamedArg(name, Box::new(self.expr(0, depth + 1)?)));
                } else {
                    args.push(self.expr(0, depth + 1)?);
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
                let mut body = self.statements(&["}"], depth + 1)?;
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
            let mailbox_capacity = if self.eat("with") {
                self.need("{")?;
                self.need("resources")?;
                self.need("{")?;
                self.need("mailbox_capacity")?;
                self.need("=")?;
                let capacity = self.expr(0, depth + 1)?;
                self.need(";")?;
                self.need("}")?;
                self.need("}")?;
                let Expr::Int(capacity) = capacity else {
                    return Err(error("mailbox capacity must be a positive static integer"));
                };
                if !(1..=1024).contains(&capacity) {
                    return Err(error("mailbox capacity bound"));
                }
                Some(capacity)
            } else {
                None
            };
            Expr::Spawn(actor, args, mailbox_capacity)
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
        } else if self.eat("new") {
            let ty = self.ty(0)?;
            Expr::New(ty, self.arguments(depth + 1)?)
        } else if matches!(
            self.peek(),
            "!" | "not"
                | "-"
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
            Expr::Prefix(op, Box::new(self.expr(8, depth + 1)?))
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
            if precedence == 0 && self.eat("?") {
                let yes = self.expr(0, depth + 1)?;
                self.need(":")?;
                let no = self.expr(0, depth + 1)?;
                value = Expr::Choose(Box::new(value), Box::new(yes), Box::new(no));
                continue;
            }
            let level = match self.peek() {
                "||" | "or" | "|>" | "pipe" => 1,
                "&&" | "and" => 2,
                "==" | "!=" | "eq" | "neq" | "is" => 3,
                "<" | "<=" | ">" | ">=" => 4,
                "&" | ">>>" => 5,
                "+" | "-" => 6,
                "*" | "/" => 7,
                _ => break,
            };
            if level < precedence {
                break;
            }
            let op = self.peek().to_owned();
            self.at += 1;
            let rhs = self.expr(level + 1, depth + 1)?;
            value = Expr::Binary(op, Box::new(value), Box::new(rhs));
        }
        Ok(value)
    }
    fn branch(&mut self, depth: usize) -> Result<Stmt, String> {
        let condition = self.expr(0, 0)?;
        if self.eat("do") {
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
        self.need("set")?;
        let target = self.expr(8, 0)?;
        let value = if self.eat("++") {
            Expr::Binary("+".into(), Box::new(target.clone()), Box::new(Expr::Int(1)))
        } else {
            self.need("<-")?;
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
            self.need("{")?;
            let body = self.statements(&["}"], depth + 1)?;
            self.need("}")?;
            return Ok(Stmt::ForEach(name, array, body));
        }
        let init = self.binding_decl()?;
        self.need(";")?;
        let condition = self.expr(0, 0)?;
        self.need(";")?;
        let step = self.set_statement()?;
        self.need(")")?;
        self.need("{")?;
        let body = self.statements(&["}"], depth + 1)?;
        self.need("}")?;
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
                Stmt::InitField(field, value)
            } else if self.peek() == "set" {
                let stmt = self.set_statement()?;
                self.need(";")?;
                stmt
            } else if self.eat("for") {
                self.for_statement(depth)?
            } else if self.eat("while") {
                let condition = self.expr(0, 0)?;
                self.need("do")?;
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
                if self.eat("<") {
                    self.need("void")?;
                    self.need(">")?;
                }
                let target = self.expr(0, 0)?;
                self.need("over")?;
                if self.peek() == "on" {
                    let mut arms = Vec::new();
                    while !self.eat("end") {
                        self.need("on")?;
                        let tag = match self.peek() {
                            "Accepted" => 1,
                            "Full" => 2,
                            "Closed" => 3,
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
                    body.push(Stmt::TryWriteMatch(target, arms));
                    continue;
                }
                let mut arms = Vec::new();
                while !self.eat("end") {
                    self.need("is")?;
                    let ty = self.ty(0)?;
                    self.need("as")?;
                    let name = self.name()?;
                    self.need("->")?;
                    self.need("{")?;
                    let body = self.statements(&["}"], depth + 1)?;
                    self.need("}")?;
                    self.eat(",");
                    arms.push((ty, name, body));
                }
                self.need(";")?;
                Stmt::ActorMatch(target, arms)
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
            } else if self.eat("panic") {
                let failure = self.expr(0, 0)?;
                self.need(";")?;
                Stmt::Panic(failure)
            } else if self.eat("return") || self.eat("^") {
                let value = if self.peek() == ";" {
                    None
                } else {
                    Some(self.expr(0, 0)?)
                };
                self.need(";")?;
                Stmt::Return(value)
            } else if self.eat("if") {
                self.branch(depth)?
            } else {
                let expr = self.expr(0, 0)?;
                self.need(";")?;
                Stmt::Eval(expr)
            };
            body.push(statement);
        }
        Ok(body)
    }
    fn function(
        &mut self,
        name: String,
        public: bool,
        method: bool,
        routine: bool,
    ) -> Result<RawFunction, String> {
        let (params, receiver_mut) = self.parameters(method)?;
        if !self.eat(":") {
            self.need("->")?;
        }
        let result = self.ty(0)?;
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
            if matches!(self.peek(), "val" | "final" | "let") {
                let mutable = self.eat("let");
                let writable_ref = mutable || self.eat("val");
                if !writable_ref {
                    self.need("final")?;
                }
                if self.eat("mut") {
                    if !writable_ref {
                        return Err(error("final field cannot request mutable referent"));
                    }
                    eprintln!(
                        "warning[redundant_mut]: fixed val field already admits ownership-checked referent mutation"
                    );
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
                let body = self.statements(&["}"], 0)?;
                self.need("}")?;
                constructor = Some(RawConstructor {
                    public: member_public,
                    params,
                    body,
                });
            } else {
                let suspends = self.eat("susp") || self.eat("suspends");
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
        let received = if self.eat("receives") {
            Some(self.ty(0)?)
        } else {
            None
        };
        let sent = if self.eat("sends") {
            Some(self.ty(0)?)
        } else {
            None
        };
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
        if self.eat("state") {
            self.need("{")?;
            while !self.eat("}") {
                let mutable = if self.eat("let") {
                    true
                } else {
                    self.need("val")?;
                    false
                };
                let ty = self.ty(0)?;
                let name = self.name()?;
                let init = if self.eat("=") {
                    Some(self.expr(0, 0)?)
                } else {
                    None
                };
                self.need(";")?;
                if fields.len() == MAX_FIELDS
                    || fields.iter().any(|field: &RawField| field.name == name)
                {
                    return Err(error("duplicate or excessive actor state field"));
                }
                fields.push(RawField {
                    name,
                    ty,
                    public: false,
                    mutable,
                    writable_ref: false,
                    init,
                });
            }
        }
        let init = if self.eat("on_start") || self.eat("init") {
            let (params, _) = self.parameters(false)?;
            let result = if self.eat(":") {
                self.ty(0)?
            } else {
                TypeSyntax {
                    name: vec!["void".into()],
                    args: vec![],
                }
            };
            let effects = self.actor_effects()?;
            self.need("{")?;
            let body = self.statements(&["}"], 0)?;
            self.need("}")?;
            Some((
                RawFunction {
                    name: "$on_start".into(),
                    public: false,
                    receiver_mut: false,
                    routine: false,
                    suspends: false,
                    static_method: false,
                    params,
                    result,
                    body,
                },
                effects,
            ))
        } else {
            None
        };
        let mut members = Vec::new();
        let suspends = loop {
            let suspends = self.eat("susp") || self.eat("suspends");
            if self.eat("receive") {
                break suspends;
            }
            self.eat("private");
            self.eat("fnc");
            let name = self.name()?;
            let (params, _) = self.parameters(false)?;
            if !self.eat(":") {
                self.need("->")?;
            }
            let result = self.ty(0)?;
            let effects = self.actor_effects()?;
            self.need("{")?;
            let body = self.statements(&["}"], 0)?;
            self.need("}")?;
            if members.iter().any(|(member, _): &(RawFunction, _)| {
                member.name == name && member.params.len() == params.len()
            }) {
                return Err(error("duplicate actor member"));
            }
            members.push((
                RawFunction {
                    name,
                    public: false,
                    receiver_mut: false,
                    routine: false,
                    suspends,
                    static_method: false,
                    params,
                    result,
                    body,
                },
                effects,
            ));
        };
        let (params, _) = self.parameters(false)?;
        if !self.eat(":") {
            self.need("->")?;
        }
        let result = self.ty(0)?;
        let receive_effects = self.actor_effects()?;
        self.need("{")?;
        let body = self.statements(&["}"], 0)?;
        self.need("}")?;
        let retire = if self.eat("tear_down") {
            let (params, _) = self.parameters(false)?;
            self.need(":")?;
            let result = self.ty(0)?;
            let effects = self.actor_effects()?;
            self.need("{")?;
            let body = self.statements(&["}"], 0)?;
            self.need("}")?;
            Some((
                RawFunction {
                    name: "$tear_down".into(),
                    public: false,
                    receiver_mut: false,
                    routine: false,
                    suspends: false,
                    static_method: false,
                    params,
                    result,
                    body,
                },
                effects,
            ))
        } else {
            None
        };
        self.need("end")?;
        let receive = RawFunction {
            name: "$receive".into(),
            public: false,
            receiver_mut: false,
            routine: false,
            suspends,
            static_method: false,
            params,
            result,
            body,
        };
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
        let library_module = allow_library
            && self.peek() == "define"
            && (self
                .tokens
                .get(self.at + 1)
                .is_some_and(|word| word == "module")
                || (self
                    .tokens
                    .get(self.at + 1)
                    .is_some_and(|word| word == "pub")
                    && self
                        .tokens
                        .get(self.at + 2)
                        .is_some_and(|word| word == "module")));
        let module = if module || library_module {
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
        let mut actors = Vec::new();
        let mut functions = Vec::new();
        let terminator = if module.is_some() { "end" } else { "<eof>" };
        while self.peek() != terminator {
            let mut public = self.eat("pub");
            if self.eat("define") {
                public |= self.eat("pub");
                if self.eat("interface") {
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
                let suspends = self.eat("susp");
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
            if functions.len() + classes.len() + interfaces.len() + actors.len() > MAX_FUNCTIONS {
                return Err(error("declaration limit"));
            }
        }
        if module.is_some() {
            self.need("end")?;
        }
        self.need("<eof>")?;
        Ok(RawUnit {
            namespace,
            module,
            classes,
            interfaces,
            actors,
            functions,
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
    fn imported(&mut self, unit: &LinkedUnit) -> Result<usize, String> {
        if unit.kind != LinkedImportKind::Module {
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
        let mut parsed = Parser::new(&unit.source)?.unit(true, false)?;
        Self::validate_export(&parsed, unit)?;
        parsed.imports = self.imports(&unit.imports)?;
        let index = self.units.len();
        self.units.push(parsed);
        self.paths.insert(path.clone(), index);
        Ok(index)
    }
    fn validate_export(parsed: &RawUnit, unit: &LinkedUnit) -> Result<(), String> {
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
    BitAnd,
    LogicalShiftRight,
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
    ArrayPop(i64, Box<Value>),
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoopScratch {
    None,
    Tail,
    Channel,
}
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
        if self.ty != expected || (own && expected.owner() && self.access != Access::Own) {
            return Err(error(format!(
                "type/ownership mismatch: expected {expected:?}, found {:?}",
                self.ty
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
        self.pipe.is_some() || self.generic.as_ref().is_some_and(|g| g.v2)
    }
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
    unary_requests: HashMap<usize, Ty>,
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
                        Ty::Int | Ty::Bool | Ty::Text | Ty::Product(_) => true,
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
                        | Ty::ReplyError => false,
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
    fn register_function(
        &mut self,
        unit: usize,
        owner: Option<usize>,
        function: RawFunction,
    ) -> Result<(), String> {
        if self.functions.len() == MAX_FUNCTIONS {
            return Err(error("function graph limit"));
        }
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
        for param in function.params {
            let ty = self.resolve_type(unit, &param.ty)?;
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
        let result = self.resolve_type(unit, &function.result)?;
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
            body: function.body,
        });
        Ok(())
    }
    fn build(units: Vec<RawUnit>) -> Result<Self, String> {
        let mut result = Self {
            units,
            classes: Vec::new(),
            class_names: HashMap::new(),
            interfaces: Vec::new(),
            interface_names: HashMap::new(),
            implements: HashSet::new(),
            functions: Vec::new(),
            function_names: HashMap::new(),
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
            unary_requests: HashMap::new(),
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
                        Expr::ChannelNew(ty, capacity) if matches!(capacity.as_ref(), Expr::Int(value) if *value > 0) => {
                            result.resolve_type(class.unit, ty)?
                        }
                        Expr::New(ty, args) if args.is_empty() => {
                            let ty = result.resolve_type(class.unit, ty)?;
                            if !matches!(ty, Ty::Array(_)) {
                                return Err(error("unsupported default owner initializer"));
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
                            public: constructor.public,
                            receiver_mut: false,
                            routine: false,
                            suspends: false,
                            static_method: true,
                            params: constructor.params,
                            result: TypeSyntax {
                                name: vec![class.name.clone()],
                                args: Vec::new(),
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
}
type Scope = HashMap<String, Binding>;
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
    state_guard: Option<(String, bool)>,
    actor_member_stack: Vec<String>,
    member_effects: Option<(bool, bool)>,
    member_suspends: Option<bool>,
    loop_depth: usize,
    temporary_loans: HashSet<usize>,
    temporary_field_loans: HashSet<(usize, usize)>,
    temporary_exclusive: HashSet<usize>,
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
            },
        );
        Ok(index)
    }
    fn local<'a>(scope: &'a Scope, name: &str) -> Result<&'a Binding, String> {
        let binding = scope
            .get(name)
            .ok_or_else(|| error(format!("unbound name {name}")))?;
        if binding.moved {
            return Err(error(format!("use after move: {name}")));
        }
        Ok(binding)
    }
    fn consume(&mut self, scope: &mut Scope, name: &str) -> Result<TypedValue, String> {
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
            return Err(error("take requires an owner"));
        }
        if self
            .capture_limit
            .is_some_and(|limit| binding.index < limit)
        {
            self.external_reads.insert(binding.index);
        }
        scope.get_mut(name).expect("checked binding").moved = true;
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
            return Err(error("exclusive loan requires writable object authority"));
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
                return Err(error("conflicting rooted mutable loan"));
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
        let yes = self.expression_expected(scope, yes, expected)?;
        let no = self.expression_expected(&mut alternate, no, expected.or(Some(yes.ty)))?;
        if yes.ty != no.ty
            || yes.access != no.access
            || (yes.ty.owner() && yes.access != Access::Own && yes.root != no.root)
        {
            return Err(error("conditional expression type/ownership mismatch"));
        }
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
        let actor = self
            .signature
            .actor
            .ok_or_else(|| error("state guard outside actor"))?;
        let declared = &self.declarations.actors[actor];
        let effects = self.member_effects.unwrap_or_else(|| {
            if self.signature.name.starts_with("$actor_init_") {
                declared.init_effects
            } else if self.signature.name.starts_with("$actor_retire_") {
                declared.retire_effects
            } else {
                declared.receive_effects
            }
        });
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
                Ty::Void | Ty::Int | Ty::Bool | Ty::Text | Ty::ActorRef(_)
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

    fn expression(&mut self, scope: &mut Scope, expr: &Expr) -> Result<TypedValue, String> {
        let result = match expr {
            Expr::Int(n) => TypedValue::plain(Ty::Int, Value::Int(*n)),
            Expr::Bool(n) => TypedValue::plain(Ty::Bool, Value::Int(i64::from(*n))),
            Expr::Text(s) => TypedValue::plain(Ty::Text, Value::Text(s.clone())),
            Expr::Spawn(actor, args, capacity) => {
                return self.generic_spawn(scope, actor, args, *capacity);
            }
            Expr::PipeBuffer(..) => {
                return Err(error("buffer must be connected into a typed actor pipe"));
            }
            Expr::Task(ty, body) => return self.generic_task(scope, ty, body),
            Expr::ChannelNew(ty, capacity) => return self.cli_channel_new(scope, ty, capacity),
            Expr::TryChannelWrite(channel, value) => {
                return self.cli_try_channel_write(scope, channel, value);
            }
            Expr::List(_) => return Err(error("contextual descriptor list required")),
            Expr::Lambda(..) | Expr::NamedArg(..) | Expr::Symbol(..) => {
                return Err(error("contextual stream factory argument required"));
            }
            Expr::SelectPlan(plan) => return self.cli_select_plan(scope, plan),
            Expr::SelectStatic(ty, arms) => return self.cli_select_static(scope, ty, arms),
            Expr::Name(name) => {
                if name == "None" {
                    return Err(error("None requires contextual Option type"));
                }
                let local = Self::local(scope, name)?;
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
                if let Some(value) = self.pipe_mail_member(scope, receiver, name, false)? {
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
                if matches!(receiver.ty, Ty::Error | Ty::IoError | Ty::DbError) {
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
                    return Err(error("loan from temporary record"));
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
                    let mut values = Vec::new();
                    for (arg, formal) in arguments.iter().zip(&signature.params) {
                        let value = self.expression_expected(scope, arg, Some(formal.ty))?;
                        if formal.loan == Loan::BorrowMut && value.access != Access::Write {
                            return Err(error("constructor mutable formal requires explicit loan"));
                        }
                        values.push(self.expect_value(
                            value,
                            formal.ty,
                            formal.loan == Loan::Take,
                        )?);
                    }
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
                            Expr::New(_, _) if matches!(field.ty, Ty::Array(_)) => {
                                self.uses_arrays = true;
                                TypedValue::owned(field.ty, Value::ArrayNew(Vec::new()))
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
                let rhs = self.expression(scope, right)?;
                if lhs.ty != rhs.ty {
                    return Err(error("binary operand type mismatch"));
                }
                let (operation, ty) = match (op.as_str(), lhs.ty) {
                    ("is", Ty::Shared(_)) => (Binary::Eq, Ty::Bool),
                    ("==" | "eq", Ty::Int | Ty::Bool) => (Binary::Eq, Ty::Bool),
                    ("!=" | "neq", Ty::Int | Ty::Bool) => (Binary::Ne, Ty::Bool),
                    ("==" | "eq", Ty::Text) => (Binary::TextEq, Ty::Bool),
                    ("!=" | "neq", Ty::Text) => (Binary::TextNe, Ty::Bool),
                    ("+", Ty::Text) => (Binary::Concat, Ty::Text),
                    ("+", Ty::Int) => (Binary::Add, Ty::Int),
                    ("-", Ty::Int) => (Binary::Sub, Ty::Int),
                    ("*", Ty::Int) => (Binary::Mul, Ty::Int),
                    ("/", Ty::Int) => (Binary::Div, Ty::Int),
                    ("&", Ty::Int) => (Binary::BitAnd, Ty::Int),
                    (">>>", Ty::Int) => (Binary::LogicalShiftRight, Ty::Int),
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
                let future = self.declarations.future_type(Ty::Void);
                self.http_value(future, HttpOp::Sleep, vec![Value::Int(*duration)])
            }
            Expr::Call(callee, args) => {
                if matches!(callee.as_ref(), Expr::Name(name) if matches!(name.as_str(), "Some" | "Ok" | "Err"))
                {
                    return self.expression_expected(scope, expr, None);
                }
                self.call(scope, callee, args)?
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
        lowered
    }

    fn call(
        &mut self,
        scope: &mut Scope,
        callee: &Expr,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        let unit = self.signature.unit;
        if matches!(callee,Expr::Name(name) if name=="emit") {
            return self.pipe_emit(scope, args);
        }
        if let Some(value) = self.stream_global(scope, callee, args)? {
            return Ok(value);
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
            Expr::Name(name) => *self
                .declarations
                .function_names
                .get(&(unit, name.clone(), args.len()))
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
                        let mut arguments = Vec::new();
                        for (arg, formal) in args.iter().zip(&contract.params) {
                            let before = self.temporary_loans.clone();
                            let mut value =
                                self.expression_expected(scope, arg, Some(formal.ty))?;
                            if formal.loan == Loan::BorrowMut && value.access != Access::Write {
                                if matches!(arg, Expr::Name(name) if Self::local(scope, name)?.access == Access::Write)
                                {
                                    value = self.acquire_write(scope, value, &before)?;
                                } else {
                                    return Err(error(
                                        "mutable interface formal requires exclusive loan",
                                    ));
                                }
                            }
                            arguments.push(self.expect_value(
                                value,
                                formal.ty,
                                formal.loan == Loan::Take,
                            )?);
                        }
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
                    if self.declarations.functions[index].params[0].loan == Loan::BorrowMut {
                        receiver = self.acquire_write(scope, receiver, &previous_reads)?;
                    }
                    actuals.push(receiver.value);
                    index
                }
            }
            _ => return Err(error("unsupported callable expression")),
        };
        let signature = &self.declarations.functions[index];
        if signature.suspends && self.state_guard.is_some() {
            return Err(error("suspending helper in state guard"));
        }
        if signature.routine && !self.signature.routine {
            return Err(error("fnc cannot call blocking routine"));
        }
        if actuals.len() + args.len() != signature.params.len() {
            return Err(error("call arity mismatch"));
        }
        for (arg, formal) in args.iter().zip(&signature.params[actuals.len()..]) {
            let previous_reads = self.temporary_loans.clone();
            let mut value = self.expression_expected(scope, arg, Some(formal.ty))?;
            if formal.loan == Loan::BorrowMut && value.access != Access::Write {
                // A proven exclusive incoming loan can be forwarded to a
                // compatible exclusive formal. A bare owning value cannot
                // acquire a new mutable loan by this rule.
                if matches!(arg, Expr::Name(name) if Self::local(scope, name)?.access == Access::Write)
                {
                    value = self.acquire_write(scope, value, &previous_reads)?;
                } else {
                    return Err(error(format!(
                        "mutable formal {} requires explicit exclusive argument",
                        formal.name
                    )));
                }
            }
            if formal.loan != Loan::BorrowMut
                && value.access == Access::Write
                && formal.loan == Loan::Take
            {
                return Err(error("cannot consume an exclusive loan"));
            }
            actuals.push(self.expect_value(value, formal.ty, formal.loan == Loan::Take)?);
        }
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
        let value = Value::Call(index, actuals);
        Ok(if ty.owner() {
            TypedValue::owned(ty, value)
        } else {
            TypedValue::plain(ty, value)
        })
    }
    fn merge_moves(scope: &mut Scope, alternate: &Scope) {
        for (name, binding) in scope {
            if let Some(other) = alternate.get(name) {
                binding.moved |= other.moved;
                binding
                    .moved_fields
                    .extend(other.moved_fields.iter().copied());
                binding.task_result_consumed |= other.task_result_consumed;
            }
        }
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
                matches!(field.ty, Ty::Int | Ty::Bool)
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
    fn require_consumed_try_writes(scope: &Scope, minimum: usize) -> Result<(), String> {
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
            self.temporary_loans.clear();
            self.temporary_field_loans.clear();
            self.temporary_exclusive.clear();
            if returned {
                return Err(error("unreachable statement"));
            }
            match statement {
                Stmt::TupleLet(names, value, flavor) => {
                    result.extend(self.nio_destructure(scope, names, value, *flavor)?)
                }
                Stmt::Let(name, annotation, expression, flavor) => {
                    let projected = matches!(expression, Expr::Member(..) | Expr::Index(..))
                        || matches!(expression, Expr::Call(callee, _) if matches!(callee.as_ref(), Expr::Member(_, method) if method == "get" || method == "unwrap"));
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
                        && (*flavor == BindingFlavor::Read || projected)
                        && value.root.is_some()
                    {
                        (Access::Read, value.root)
                    } else {
                        return Err(error(
                            "local object binding requires an owner or an admitted scoped loan",
                        ));
                    };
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
                            if !mutable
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
                    let mut body_scope = loop_scope.clone();
                    let reads_before = self.tail_initial_reads;
                    let channel_reads_before = self.channel_reads;
                    let body_local_start = self.locals;
                    self.loop_depth += 1;
                    let (body, _) = self.statements(&mut body_scope, body)?;
                    self.loop_depth -= 1;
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
                    // The loop can repeat. No loop condition/body/step may
                    // consume an owner that survives from a previous iteration.
                    for (name, original) in before {
                        if original.ty.owner()
                            && (loop_scope[&name].moved != original.moved
                                || body_scope[&name].moved != original.moved
                                || body_scope[&name].moved_fields != original.moved_fields
                                || loop_scope[&name].moved_fields != original.moved_fields)
                        {
                            return Err(error("loop-carried owner move has no ownership join"));
                        }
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
                    let (body, _) = self.statements(&mut loop_scope, body)?;
                    for (name, original) in scope.iter() {
                        if original.ty.owner() && loop_scope[name].moved != original.moved {
                            return Err(error("for-of consumes a loop-carried owner"));
                        }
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
                    let mut inner = scope.clone();
                    let channel_reads_before = self.channel_reads;
                    let body_local_start = self.locals;
                    self.loop_depth += 1;
                    let (body, _) = self.statements(&mut inner, body)?;
                    self.loop_depth -= 1;
                    for (name, original) in scope.iter() {
                        if original.ty.owner()
                            && (inner[name].moved != original.moved
                                || inner[name].moved_fields != original.moved_fields)
                        {
                            return Err(error("loop-carried owner moved"));
                        }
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
                    if self.loop_depth == 0 {
                        return Err(error("continue outside loop"));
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
                Stmt::WriteChannel(channel, value) => {
                    result.push(Instruction::Eval(
                        self.cli_write_channel(scope, channel, value)?.value,
                    ));
                }
                Stmt::Break => {
                    if self.loop_depth == 0 {
                        return Err(error("break outside loop"));
                    }
                    result.push(Instruction::Break);
                    returned = true;
                }
                Stmt::Try(body, failure, catch) => {
                    let mut normal = scope.clone();
                    let mut on_failure = scope.clone();
                    let (body, body_returns) = self.statements(&mut normal, body)?;
                    let failure_slot = self.bind(
                        &mut on_failure,
                        failure.clone(),
                        Ty::Error,
                        Access::Own,
                        BindingFlavor::Read,
                        None,
                    )?;
                    let (catch, catch_returns) = self.statements(&mut on_failure, catch)?;
                    for (name, binding) in scope.iter_mut() {
                        if !body_returns {
                            binding.moved |= normal[name].moved;
                        }
                        if !catch_returns {
                            binding.moved |= on_failure[name].moved;
                        }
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
                    self.uses_http = true;
                    result.push(Instruction::Eval(Value::Await(
                        Ty::Void,
                        Box::new(Value::Http(HttpOp::Cooperate, Vec::new())),
                    )));
                }
                Stmt::Panic(expression) | Stmt::Throw(expression) => {
                    let Expr::New(ty, args) = expression else {
                        return Err(error("panic requires an Error"));
                    };
                    if self.declarations.resolve_type(self.signature.unit, ty)? != Ty::Error
                        || args.len() != 1
                    {
                        return Err(error("panic requires Error(String)"));
                    }
                    let message = self.expression(scope, &args[0])?.expect(Ty::Text, false)?;
                    result.push(if matches!(statement, Stmt::Throw(_)) {
                        Instruction::Throw(message)
                    } else {
                        Instruction::Panic(message)
                    });
                    returned = true;
                }
                Stmt::InitField(_, _) => {
                    return Err(error("direct field initialization is constructor-only"));
                }
                Stmt::Return(value) => {
                    let expression = match value {
                        Some(value) => Some(
                            self.expression_expected(scope, value, Some(self.signature.result))?
                                .expect(self.signature.result, true)?,
                        ),
                        None if self.signature.result == Ty::Void => None,
                        None => return Err(error("missing return value")),
                    };
                    let expression = expression
                        .map(|value| self.hoist_numeric_continuations(value, &mut result))
                        .transpose()?;
                    result.push(Instruction::Return(expression));
                    Self::require_consumed_try_writes(scope, 0)?;
                    returned = true;
                }
                Stmt::If(condition, yes, no) => {
                    let condition = self.expression(scope, condition)?.expect(Ty::Bool, false)?;
                    let condition = self.hoist_numeric_continuations(condition, &mut result)?;
                    let mut yes_scope = scope.clone();
                    let mut no_scope = scope.clone();
                    let reply_before = self.claimed_http;
                    let (yes, yes_returns) = self.statements(&mut yes_scope, yes)?;
                    let yes_claimed = self.claimed_http;
                    self.claimed_http = reply_before;
                    let (no, no_returns) = self.statements(&mut no_scope, no)?;
                    self.claimed_http =
                        (!yes_returns && yes_claimed) || (!no_returns && self.claimed_http);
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
                        }
                        if !no_returns {
                            binding.moved |= no_scope[name].moved;
                            binding
                                .moved_fields
                                .extend(no_scope[name].moved_fields.iter().copied());
                            binding.task_result_consumed |= no_scope[name].task_result_consumed;
                        }
                    }
                    returned = yes_returns && no_returns;
                    result.push(Instruction::If(condition, yes, no));
                }
                Stmt::Eval(value) => {
                    let value = self.expression(scope, value)?;
                    if matches!(value.ty, Ty::TryWrite(_)) {
                        return Err(error("discarded immediate write outcome"));
                    }
                    if matches!(value.ty, Ty::NioFuture(_)) {
                        return Err(error("unawaited TCP operation"));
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
                        result.push(Instruction::Eval(
                            self.http_value(Ty::Void, HttpOp::FutureDiscard, vec![value.value])
                                .value,
                        ));
                    } else {
                        result.push(Instruction::Eval(value.value));
                    }
                }
            }
        }
        Self::require_consumed_try_writes(scope, block_local_start)?;
        Ok((result, returned))
    }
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
        for (at, stmt) in self.signature.body.iter().enumerate() {
            self.temporary_loans.clear();
            self.temporary_field_loans.clear();
            self.temporary_exclusive.clear();
            match stmt {
                Stmt::InitField(name, value) => {
                    let (index, field) = fields
                        .iter()
                        .enumerate()
                        .find(|(_, field)| &field.name == name)
                        .ok_or_else(|| error("unknown constructor field"))?;
                    if initialized[index].is_some() {
                        return Err(error("constructor field initialized twice"));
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
                Stmt::Let(..) | Stmt::Eval(..) => {
                    let (mut prefix, returned) =
                        self.statements(scope, std::slice::from_ref(stmt))?;
                    if returned {
                        return Err(error(
                            "constructor cannot return before field initialization",
                        ));
                    }
                    body.append(&mut prefix);
                }
                Stmt::Return(None) if at + 1 == self.signature.body.len() => {}
                _ => {
                    return Err(error(
                        "constructor requires straight-line complete field initialization",
                    ));
                }
            }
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
    checked(source, imports, true)?.ok_or_else(|| error("main is missing"))
}

/// Check a source library or actor-only unit through the same type and
/// ownership checker. This path cannot produce an executable graph without
/// an actual declared entry, nor silently accept an invalid main.
pub(crate) fn check(source: &str, imports: &[LinkedUnit]) -> Result<(), String> {
    checked(source, imports, false).map(|_| ())
}

fn checked(
    source: &str,
    imports: &[LinkedUnit],
    require_entry: bool,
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
    {
        return Err(error("source library has no declarations"));
    }
    root.imports = graph.imports(imports)?;
    let root_id = graph.units.len();
    graph.units.push(root);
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
    for signature in &declarations.functions {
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
            state_guard: None,
            actor_member_stack: Vec::new(),
            member_effects: None,
            member_suspends: None,
            loop_depth: 0,
            temporary_loans: HashSet::new(),
            temporary_field_loans: HashSet::new(),
            temporary_exclusive: HashSet::new(),
        };
        let mut scope = Scope::new();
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
        }
        Checker::require_consumed_try_writes(&scope, 0)?;
        functions.push(Function {
            routine: signature.routine,
            suspends: signature.suspends,
            spawns_tasks: !checker.tasks.is_empty(),
            actor: signature.actor,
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
        uses_pop |= checker.uses_pop;
        uses_codepoints |= checker.uses_codepoints;
        uses_array_set |= checker.uses_array_set;
        serve_callbacks.extend(checker.serve_callbacks);
    }
    let channels = declarations
        .channel_types
        .borrow()
        .iter()
        .map(|ty| declarations.actor_value_layout(*ty))
        .collect::<Result<Vec<_>, _>>()?;
    uses_arrays |= declarations.actors.iter().any(ActorSignature::owned_state)
        || tasks.iter().any(|task| task.layout.is_some())
        || !channels.is_empty();
    Ok(entry.map(|entry| Program {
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
