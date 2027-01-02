//! Typed nominal source frontend for native synchronous roots.
//! Owned record and shared-reference types retain their declaration identity.
//! All guest expressions are lowered to a typed graph before native emission.
use crate::functional_pipelines::{LinkedImportKind, LinkedUnit};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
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
#[path = "nominal_coverage.rs"]
mod coverage;
pub(crate) use coverage::{
    CallTarget, Called, CoverCall, CoverGuard, CoverSite, Inventory, Says, actor_sites,
    named_values, parse_covered, parse_covered_files, parse_linked, placed_sites, resolved_calls,
};
pub(crate) use double::DoubleOp;
#[path = "nominal_nio.rs"]
mod nio;
#[path = "nominal_thread.rs"]
mod thread;
pub(crate) use cli::{CliOp, DB_ERROR_SCHEMA, IO_ERROR_SCHEMA, SELECT_RESULT_SCHEMA};
pub(crate) use nio::{BytesOp, NIO_PAIR_SCHEMA, NioOp};
pub(crate) use thread::ThreadEntry;
#[path = "nominal_alias.rs"]
mod alias;
#[path = "nominal_arrow.rs"]
mod arrow;
#[path = "nominal_try.rs"]
mod attempts;
#[path = "nominal_columns.rs"]
mod columns;
#[path = "nominal_const.rs"]
mod constant;
#[path = "nominal_double.rs"]
mod double;
#[path = "nominal_enum.rs"]
mod enums;
#[path = "nominal_error.rs"]
mod errors;
#[path = "nominal_function.rs"]
mod function;
#[path = "nominal_sort.rs"]
mod sort;
#[path = "nominal_started.rs"]
mod started;
pub(crate) use function::Targets;
#[allow(unused_imports)] // Used by the copy in atto-source.rs.
pub(crate) use interface::{ActorInterface, ActorKind, ActorType, Reference, Widths};
#[path = "nominal_export.rs"]
mod export;
#[path = "nominal_extension.rs"]
mod extension;
#[path = "nominal_actor.rs"]
mod generic_actor;
#[path = "nominal_generics.rs"]
mod generics;
#[path = "nominal_held.rs"]
mod held;
#[path = "nominal_inference.rs"]
mod inference;
#[allow(dead_code)]
#[path = "nominal_interface.rs"]
mod interface;
#[path = "nominal_inverted.rs"]
mod inverted;
#[path = "nominal_liveness.rs"]
mod liveness;
#[path = "nominal_mail.rs"]
mod mail;
#[path = "nominal_messages.rs"]
mod messages;
#[path = "nominal_migration.rs"]
mod migration;
#[path = "nominal_names.rs"]
mod names;
#[path = "nominal_namespace.rs"]
mod namespace;
pub(crate) use names::{CONSTANTS, Flow, FunctionValue, Place, Range, Use, WRITES};
pub(crate) use namespace::{published_names, shared_names};
#[path = "nominal_future.rs"]
mod future;
#[path = "nominal_members.rs"]
mod members;
#[path = "nominal_pair.rs"]
mod pair;
#[path = "nominal_protocol.rs"]
mod protocol;
#[path = "nominal_stream.rs"]
mod stream;
#[path = "nominal_targets.rs"]
mod targets;
#[path = "nominal_tuple.rs"]
mod tuple;
#[path = "nominal_waiting.rs"]
mod waiting;
#[path = "nominal_waits.rs"]
mod waits;
pub(crate) use errors::ERROR_HAS_FIELDS;
pub(crate) use generic_actor::{
    ActorProtocol, ActorValueLayout, ActorValueShape, GenericActorSignature, MAIL_SCHEMA,
    PIPE_ERROR_SCHEMA, PipeActorSignature, REPLY_ERROR_SCHEMA, REQUEST_ERROR_SCHEMA,
};
pub(crate) use mail::{MailActorProgram, MailActorSignature, SEND_ERROR_SCHEMA, STATE_TEXT_ARRAY};
#[allow(unused_imports)] // used by the CLI, not the library build
pub(crate) use messages::{actor_messages, actor_outside};
pub(crate) use migration::{MailDefault, MailField};
pub(crate) use stream::StreamStage;

const MAX_SOURCE: usize = 64 * 1024;
/// The prefix of a call that the compiler itself waits for. No source can write it.
const FINISH: &str = "finish the call";
const NEEDS_SUSP: &str = "E_AWAIT: a suspending call waits for its result, so only a susp function can make it; to start it here, write `task { return await ...; }`";
const MAX_TOKENS: usize = 32768;
const MAX_DEPTH: usize = 48;
const MAX_FIELDS: usize = 16;
const MAX_PARENTS: usize = 8;
const MAX_ARGUMENTS: usize = 128;
const MAX_FUNCTIONS: usize = 512;
const MAX_CLASSES: usize = 512;
const MAX_LOCALS: usize = 256;
const MAX_FILE_MODULES: usize = 64;

fn error(detail: impl std::fmt::Display) -> String {
    format!("E_NOMINAL_SOURCE: {detail}")
}

fn lex(source: &str) -> Result<Vec<String>, String> {
    lex_at(source).map(|(tokens, _)| tokens)
}
/// The tokens and the byte each one starts at.
fn lex_at(source: &str) -> Result<(Vec<String>, Vec<usize>), String> {
    use crate::frontend::{
        line_break_width, primitive_spelling::canonical_after, quoted_source, skip_block_comment,
    };
    if source.len() > MAX_SOURCE {
        return Err(error("source limit"));
    }
    crate::frontend::reject_source_unicode_controls(source)?;
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut starts = Vec::new();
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
                    | "nb"
                    | "stop"
                    | "throw"
                    | "raise"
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
                if &source[begin..at] == "trap!" && bytes.get(at) == Some(&b'?') {
                    at += 1;
                }
                if matches!(
                    &source[begin..at],
                    "throw!" | "raise!" | "panic!" | "trap!" | "trap!?"
                ) && !bytes
                    .get(at)
                    .is_some_and(|byte| byte.is_ascii_whitespace() || *byte == 0x0b)
                {
                    return Err(error(format!(
                        "E_BANG_KEYWORD_WHITESPACE: `{}` requires whitespace before its operand",
                        &source[begin..at]
                    )));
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
            if let Some(end) = double::fraction(bytes, at, tokens.last()) {
                at = end;
            }
        } else if source[at..].starts_with(">>>") || source[at..].starts_with("<<<") {
            at += 3;
        } else if [
            "->", "<-", "=>", "==", "!=", "<=", ">=", "&&", "||", "++", "|>", "^^", ":=",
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
        let word = &source[begin..at];
        starts.push(begin);
        if word == "else"
            && let Some(marker) = else_do(&bytes[at..])
        {
            at += marker;
            tokens.push("else do".into());
            continue;
        }
        let word = canonical_after(tokens.last().map(String::as_str), word);
        tokens.push(word.to_owned());
    }
    tokens.push("<eof>".into());
    starts.push(source.len());
    async_is_susp(&mut tokens)?;
    Ok((tokens, starts))
}

/// `async` is another spelling of `susp` (atto-spec decision 2026-12-31). Only the
/// modifier changes, so an error still shows a misplaced `async` as it was written.
fn async_is_susp(tokens: &mut [String]) -> Result<(), String> {
    for at in 0..tokens.len().saturating_sub(1) {
        let next = tokens[at + 1].as_str();
        let modifies = next.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            || matches!(next, "|" | "||" | "(");
        let named = at > 0 && matches!(tokens[at - 1].as_str(), "." | "fnc" | "mtd");
        if tokens[at] == "async" && modifies && !named {
            tokens[at] = "susp".into();
        }
        if at > 0 && tokens[at] == "susp" && tokens[at - 1] == "susp" {
            return Err(error(
                "E_CALLABLE_MODIFIERS: async and susp are one modifier; write it once",
            ));
        }
    }
    Ok(())
}

/// The length of a `do` that belongs to the `else` before it (atto-spec 27): on the
/// same line, and not the start of a nested `do if`, `do ifnot` or `do unless` there.
fn else_do(after: &[u8]) -> Option<usize> {
    let line = after.split(|&b| b == b'\n' || b == b'\r').next()?;
    let blank = |bytes: &[u8]| bytes.iter().take_while(|b| b.is_ascii_whitespace()).count();
    let word = |b: &u8| b.is_ascii_alphanumeric() || *b == b'_';
    let start = blank(line);
    let rest = line[start..].strip_prefix(b"do")?;
    if start == 0 || rest.first().is_some_and(word) {
        return None;
    }
    let next = &rest[blank(rest)..];
    let end = next.iter().take_while(|b| word(b)).count();
    (!matches!(&next[..end], b"if" | b"ifnot" | b"unless")).then_some(start + 2)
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
/// How a method declares the object it is called on. The receiver is never part
/// of the arity or the overload key.
#[derive(Clone)]
struct Receiver {
    name: String,
    mode: ReceiverMode,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum ReceiverMode {
    /// Nothing written: the body decides whether the method needs a writable
    /// object.
    Implicit,
    /// `(self)`: a checked promise that the method changes nothing.
    Read,
    /// `(mut self)`.
    Write,
}
impl Receiver {
    fn implicit() -> Self {
        Self {
            name: "self".into(),
            mode: ReceiverMode::Implicit,
        }
    }
}

#[derive(Clone)]
struct Parameter {
    name: String,
    ty: TypeSyntax,
    loan: Loan,
    rebind: bool,
}

#[derive(Clone)]
struct RawField {
    name: String,
    ty: TypeSyntax,
    public: Visibility,
    mutable: bool,
    writable_ref: bool,
    init: Option<Expr>,
}
#[derive(Clone)]
struct RawClass {
    name: String,
    /// Not empty only for a generic class; `generics::expand` removes those.
    type_parameters: Vec<generics::TypeParameter>,
    /// A concrete copy of a generic class.
    copy: bool,
    public: Visibility,
    /// Declared as a struct: built by a field literal, never by `new`.
    value_type: bool,
    /// Declared `inverted`: collections of it are stored in columns.
    inverted: bool,
    fields: Vec<RawField>,
    methods: Vec<RawFunction>,
    constructor: Option<RawConstructor>,
    implements: Vec<TypeSyntax>,
    extends: Option<TypeSyntax>,
}
#[derive(Clone)]
struct RawInterface {
    name: String,
    /// Not empty only for a generic interface, like `RawClass::type_parameters`.
    type_parameters: Vec<generics::TypeParameter>,
    public: Visibility,
    parents: Vec<TypeSyntax>,
    methods: Vec<RawInterfaceMethod>,
}
#[derive(Clone)]
struct RawInterfaceMethod {
    name: String,
    suspends: bool,
    receiver_mut: bool,
    params: Vec<Parameter>,
    result: TypeSyntax,
}
#[derive(Clone)]
struct RawConstructor {
    public: Visibility,
    /// Written `private`: only the class itself may call it.
    class_only: bool,
    params: Vec<Parameter>,
    body: Vec<Stmt>,
}
#[derive(Clone)]
struct RawFunction {
    name: String,
    /// Not empty only for a generic function, like `RawClass::type_parameters`.
    type_parameters: Vec<generics::TypeParameter>,
    /// A concrete copy of a generic function, or a method of a copied class.
    copy: bool,
    type_parameter: Option<String>,
    lifetimes: Vec<String>,
    public: Visibility,
    receiver: Receiver,
    routine: bool,
    suspends: bool,
    static_method: bool,
    params: Vec<Parameter>,
    result: TypeSyntax,
    body: Vec<Stmt>,
}

/// Loans of an expression around a call: of objects, of fields, and exclusive.
type EnclosingLoans = (HashSet<usize>, HashSet<(usize, usize)>, ExclusiveLoans);
/// Objects lent for writing: all of one, or only the field with this index.
type ExclusiveLoans = HashSet<(usize, Option<usize>)>;

#[derive(Clone)]
struct RawActor {
    mailbox_capacity: Option<u32>,
    name: String,
    public: Visibility,
    contract: Option<(TypeSyntax, TypeSyntax)>,
    pipe_contract: Option<(TypeSyntax, TypeSyntax)>,
    isolated: bool,
    serial: bool,
    unary: bool,
    /// The host stores its state; nothing but the host starts it.
    durable: bool,
    /// Implements a protocol.
    converses: bool,
    /// Calls `self.send`, which only a host can take.
    outputs: bool,
    has_state: bool,
    receive: RawFunction,
    fields: Vec<RawField>,
    receive_effects: (bool, bool),
    init: Option<(RawFunction, (bool, bool))>,
    // Present only beside init(...); a lone on_start is `init`.
    on_start: Option<(RawFunction, (bool, bool))>,
    init_written: bool,
    retire: Option<(RawFunction, (bool, bool))>,
    members: Vec<(RawFunction, (bool, bool))>,
    migrations: Vec<migration::RawMigration>,
}

#[derive(Clone, Debug)]
enum Expr {
    Int(i64),
    /// The bits of a `double` literal.
    Double(i64),
    Bool(bool),
    Text(String),
    Name(String),
    Member(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>),
    /// The callee `name<int>` of a call, until `generics::expand`.
    Generic(Box<Expr>, Vec<TypeSyntax>),
    New(TypeSyntax, Vec<Expr>),
    Prefix(String, Box<Expr>),
    Binary(String, Box<Expr>, Box<Expr>),
    Choose(Box<Expr>, Box<Expr>, Box<Expr>),
    StateGuard(bool, String, Vec<Stmt>, Option<Box<Expr>>),
    Sleep(i64),
    Spawn(TypeSyntax, Vec<Expr>, Option<i64>, SupervisorSelection),
    PipeBuffer(TypeSyntax, Box<Expr>),
    /// Without a type, the result comes from where the task is used.
    Task(Option<TypeSyntax>, Vec<Stmt>),
    List(Vec<Expr>),
    /// One untyped parameter and an expression; also a stage of a stream.
    Lambda(String, bool, Box<Expr>),
    Function(Box<function::LambdaSyntax>),
    NamedArg(String, Box<Expr>),
    Symbol(String),
    SelectPlan(Box<Expr>),
    SelectStatic(TypeSyntax, Vec<SelectArmSyntax>),
    ChannelNew(TypeSyntax, Box<Expr>),
    TryChannelWrite(Box<Expr>, Box<Expr>),
    /// `nb writech ch, v`. `nb readch ch` is a prefix.
    StartChannelWrite(Box<Expr>, Box<Expr>),
    Variant(Box<Expr>, Vec<(String, Expr)>),
    /// `ActorTargets<T>` or `ActorSlot<A>` before `.`.
    Type(TypeSyntax),
    /// Postfix `?`.
    Early(Box<Expr>),
    Match(Option<TypeSyntax>, Box<Expr>, Vec<(enums::Pattern, Expr)>),
    /// Whether a caught error is of a class, and that error as the class.
    IsError(String, TypeSyntax),
    Caught(String, Option<TypeSyntax>),
    /// The value of a match arm, after its coverage counter.
    Cover(u32, Box<Expr>),
    /// The value of an `if` arm, after the arm's own bindings and discarded values.
    Arm(Vec<Stmt>, Box<Expr>),
    /// `try … end`: one `try` statement whose bodies end in `Stmt::Give`.
    Try(Vec<Stmt>),
}
/// Hosted migration profile: selection is resolved authority, not a value
/// that the guest can fabricate or send through a DATA channel.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) enum SupervisorSelection {
    InheritedLegacy,
    Workers,
}

/// One arm of a channel write or `Result` match: tag, binding and body.
type OutcomeArm = (i64, Option<String>, Vec<Stmt>);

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
    // The step is one statement, after its counter in a coverage build.
    For(Box<Stmt>, Expr, Vec<Stmt>, Vec<Stmt>),
    /// The flag is set for `borrow! mut`, which may change each element.
    ForEach(String, bool, Expr, Vec<Stmt>),
    Loop(Vec<Stmt>),
    Break,
    Continue,
    Panic(Expr),
    Throw(Expr),
    Raise(Expr),
    /// The rest of a block after `defer`, or a `try` with a `finally`.
    Protect(Vec<Stmt>, Cleanup),
    /// `task scope { }`: waits for the tasks that its body starts.
    TaskScope(Vec<Stmt>),
    ActorMatch(Expr, Vec<(TypeSyntax, String, Vec<Stmt>)>),
    TryWriteMatch(Expr, Vec<OutcomeArm>),
    EnumMatch(Expr, Vec<(enums::Pattern, Vec<Stmt>)>),
    WriteChannel(Expr, Expr),
    Cooperate,
    Try(Vec<Stmt>, String, Vec<Stmt>),
    Return(Option<Expr>),
    /// The value of a body of `Expr::Try`.
    Give(Expr),
    If(Expr, Vec<Stmt>, Vec<Stmt>),
    Eval(Expr),
    /// Counts one coverage site. Only a coverage build has these.
    Cover(u32),
}

/// Code that runs once on every exit from its protected statements.
#[derive(Clone, Debug)]
struct Cleanup {
    /// Factory arguments, evaluated once at registration and visible only
    /// in the cleanup.
    captures: Vec<(String, TypeSyntax, Expr)>,
    body: Vec<Stmt>,
    /// A braced `defer` may not suspend. `susp defer`, a delayed statement
    /// with its own `await`, and `finally` may.
    suspends: bool,
    /// `finally`, whose error goes on as an error. One of `defer` is a panic.
    finally: bool,
}
/// Whether every path through a guard failure block leaves the guard. A jump that
/// ends the block acts on a loop around the guard; an inner loop keeps its own.
fn leaves_guard(body: &[Stmt]) -> bool {
    match body.last() {
        Some(Stmt::Return(_) | Stmt::Break | Stmt::Continue) => true,
        Some(Stmt::If(_, yes, no)) => leaves_guard(yes) && leaves_guard(no),
        Some(Stmt::Protect(body, _) | Stmt::TaskScope(body)) => leaves_guard(body),
        _ => false,
    }
}
const IN_TASK_SCOPE: &str = "E_TASK_OWNER: a `task scope` waits for its tasks before it ends, so a Future cannot leave it; return the Future after the block";
fn task_as_future(found: Ty, expected: Ty) -> bool {
    matches!((found, expected), (Ty::TaskFuture(at), Ty::Future(wanted)) if at == wanted)
}
/// Whether a task that starts here is given to a `Future` of its result.
fn fresh_task_as_future(value: &TypedValue, expected: Ty) -> bool {
    task_as_future(value.ty, expected)
        && matches!(
            value.value,
            Value::TaskSpawn(..) | Value::TaskSpawnV2(..) | Value::TaskSpawnV3(..)
        )
}
/// Whether a block returns a value. Tasks and lambdas inside it return their own.
fn returns_value(body: &[Stmt]) -> bool {
    body.iter().any(|statement| match statement {
        Stmt::Return(value) => value.is_some(),
        Stmt::If(_, yes, no) | Stmt::Try(yes, _, no) => returns_value(yes) || returns_value(no),
        Stmt::For(_, _, _, body)
        | Stmt::ForEach(_, _, _, body)
        | Stmt::Loop(body)
        | Stmt::Protect(body, _)
        | Stmt::TaskScope(body) => returns_value(body),
        Stmt::ActorMatch(_, arms) => arms.iter().any(|arm| returns_value(&arm.2)),
        Stmt::TryWriteMatch(_, arms) => arms.iter().any(|arm| returns_value(&arm.2)),
        Stmt::EnumMatch(_, arms) => arms.iter().any(|arm| returns_value(&arm.1)),
        _ => false,
    })
}
/// Whether a statement can leave the block by failing, which is not a guard exit.
fn fails(statement: &Stmt) -> bool {
    match statement {
        Stmt::Throw(_) | Stmt::Raise(_) | Stmt::Panic(_) => true,
        Stmt::If(_, yes, no) => yes.iter().chain(no).any(fails),
        Stmt::Loop(body) | Stmt::For(_, _, _, body) | Stmt::ForEach(_, _, _, body) => {
            body.iter().any(fails)
        }
        Stmt::ActorMatch(_, arms) => arms.iter().any(|arm| arm.2.iter().any(fails)),
        Stmt::TryWriteMatch(_, arms) => arms.iter().any(|arm| arm.2.iter().any(fails)),
        Stmt::EnumMatch(_, arms) => arms.iter().any(|arm| arm.1.iter().any(fails)),
        // The body's own `throw!` is caught.
        Stmt::Try(_, _, catch) => catch.iter().any(fails),
        Stmt::Protect(body, _) | Stmt::TaskScope(body) => body.iter().any(fails),
        _ => false,
    }
}

/// Who may use a declaration or a member, besides its own file or class.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Visibility {
    /// No keyword: for a top-level declaration, the files of the namespace.
    Private,
    /// `pub[pkg]`: the files of the package.
    Package,
    /// `pub`.
    Public,
}

/// Which other files of its namespace may use a file's declarations.
#[derive(Clone, Default)]
struct Reach {
    /// The namespace with its package. `None` is a file on its own.
    scope: Option<String>,
    package: Option<String>,
    /// The members of a module need `pub`, whoever asks.
    module: bool,
    /// Top-level declarations written `internal`.
    internal: HashSet<String>,
}
impl Reach {
    /// Whether `name`, which is not `pub`, can be used from another file
    /// (atto-spec 2026-12-31-same-namespace-access).
    fn shares(&self, name: &str, with: &Reach) -> bool {
        // `Box<int>` is a copy of the declared `Box`.
        let name = name.split('<').next().unwrap_or(name);
        !self.module
            && self.scope.is_some()
            && self.scope == with.scope
            && !self.internal.contains(name)
    }
    /// Whether `user` may use the top-level `name` of this file.
    fn admits(&self, name: &str, visibility: Visibility, user: &Reach) -> bool {
        self.opens(visibility, user) || self.shares(name, user)
    }
    /// Whether `visibility` opens a declaration of this file to `user`.
    fn opens(&self, visibility: Visibility, user: &Reach) -> bool {
        match visibility {
            Visibility::Private => false,
            Visibility::Package => self.package.is_some() && self.package == user.package,
            Visibility::Public => true,
        }
    }
}

#[derive(Clone, Default)]
struct RawUnit {
    reach: Reach,
    namespace: Option<String>,
    module: Option<(String, bool)>,
    /// Whether the module is `internal` to its file.
    internal_module: bool,
    // Modules declared in the file, in source order.
    file_modules: Vec<RawUnit>,
    classes: Vec<RawClass>,
    interfaces: Vec<RawInterface>,
    actors: Vec<RawActor>,
    functions: Vec<RawFunction>,
    enums: Vec<enums::RawEnum>,
    errors: Vec<errors::RawError>,
    /// `T` of every written `ActorTargets<T>`.
    targets: Vec<TypeSyntax>,
    /// `T` of every written `InvertedArray<T>`.
    stores: Vec<TypeSyntax>,
    /// Whether the file may sort rows.
    sorts: bool,
    /// Type aliases and whether each is public, until `alias::expand`.
    aliases: Vec<(String, TypeSyntax, Visibility)>,
    /// Top-level constants, until `constant::expand`.
    consts: Vec<constant::Constant>,
    imports: HashMap<String, usize>,
    /// Imports of one declaration.
    named: namespace::Named,
    /// What the file publishes from other files.
    reexports: Vec<export::Reexport>,
    /// An imported namespace, which holds only names that its importer may use:
    /// declarations of files in `named`, and no own ones.
    facade: bool,
    pairs: pair::Use,
    /// Whether the file may call a method whose body is a shared function.
    calls_members: bool,
    calls_futures: bool,
    /// Brought along by the compiler. It does not count as a file of the program.
    built_in: bool,
    /// Holds the methods of `Option` or `Result` that are shared functions.
    members_of: Option<members::Of>,
    /// The words of the source, until its imports are bound.
    words: HashSet<String>,
    provider: Option<cli::Provider>,
    /// The name of a file that comes with the compiler, such as `atto.std/fs`.
    library: Option<String>,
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
        "|" => 12,
        "^^" | "xor" => 13,
        "&" => 14,
        "==" | "!=" | "eq" | "neq" | "is" => 15,
        "<" | "<=" | ">" | ">=" => 16,
        "<<<" | ">>>" | "ashr" => 17,
        "+" | "-" => 18,
        "*" | "/" => 19,
        _ => return None,
    })
}
struct Parser {
    words: HashSet<String>,
    tokens: Vec<String>,
    at: usize,
    /// Names that the bodies parsed so far return or take.
    guard_binding: Option<String>,
    /// The next list of statements ends in the value of a `try`.
    gives_value: bool,
    targets: Vec<TypeSyntax>,
    stores: Vec<TypeSyntax>,
    named_signature: bool,
    /// Reading the type after a result `:`, where `(A, B) ->` starts a body.
    result_position: bool,
    elided_borrow_result: bool,
    in_constructor: bool,
    /// Token of the last expression's outermost operator, or its first token.
    root: usize,
    cover: Option<coverage::Plan>,
    protocols: protocol::Protocols,
    /// Reads declarations of the compiler, whose names may contain `$`.
    generated: bool,
}
/// Whether a token is 2^63, which is an int only after a minus sign.
fn is_minimum_magnitude(token: &str) -> bool {
    token.starts_with(|c: char| c.is_ascii_digit())
        && crate::frontend::integer_digits(token)
            .is_ok_and(|digits| digits.parse() == Ok(i64::MIN.unsigned_abs()))
}

/// The ownership operator that starts here, and the declaration to write in its
/// place on a parameter. Operators are written at call sites only (atto-spec,
/// decision of 2026-12-31).
fn signature_operator(token: &str, next: Option<&str>) -> Option<(&'static str, &'static str)> {
    const TAKEN: &str = "'rebind T x', or 'mut T x' to write through it";
    Some(match (token, next) {
        ("borrow!", Some("mut")) => ("borrow! mut", "'mut T x'"),
        ("borrow!", _) => ("borrow!", "'T x'"),
        ("take!", _) => ("take!", TAKEN),
        ("move", Some("!")) => ("move!", TAKEN),
        ("share!", _) => ("share!", "'Shared<T> x'"),
        ("copy!", _) => ("copy!", "'T x' and copy at the call"),
        ("copy!!", _) => ("copy!!", "'T x' and copy at the call"),
        _ => return None,
    })
}
/// `on Ok(Some(v))` is read as an arm of an ordinary match.
fn nested_arm() -> String {
    error("an immediate write outcome holds no pattern")
}

impl Parser {
    fn new(source: &str, imports: &[LinkedUnit]) -> Result<Self, String> {
        Self::with_modules(source, imports, std::iter::empty())
    }
    /// `shared` are the dotted modules of other files seen without an import.
    fn with_modules<'a>(
        source: &str,
        imports: &'a [LinkedUnit],
        shared: impl Iterator<Item = &'a str>,
    ) -> Result<Self, String> {
        let members = namespace::members(imports);
        let modules = imports
            .iter()
            .filter(|unit| {
                matches!(
                    unit.kind,
                    LinkedImportKind::Module | LinkedImportKind::Namespace
                )
            })
            .map(|unit| unit.local_name.as_str())
            .chain(shared)
            .map(str::to_owned)
            .chain(members);
        let modules: Vec<String> = modules.collect();
        let modules = modules.iter().map(String::as_str);
        let tokens = lex(source)?;
        // Only a namespace import asks which of its names the file uses.
        let namespaces = imports
            .iter()
            .any(|unit| unit.kind == LinkedImportKind::Namespace);
        let words = if namespaces {
            namespace::words(&tokens)
        } else {
            HashSet::new()
        };
        let mut parser = Self {
            words,
            tokens: crate::module_names::normalize(tokens, modules).map_err(error)?,
            ..Self::empty()
        };
        parser.find_protocols()?;
        Ok(parser)
    }
    fn empty() -> Self {
        Self {
            words: HashSet::new(),
            tokens: Vec::new(),
            at: 0,
            guard_binding: None,
            gives_value: false,
            targets: Vec::new(),
            stores: Vec::new(),
            named_signature: false,
            result_position: false,
            elided_borrow_result: false,
            in_constructor: false,
            root: 0,
            cover: None,
            protocols: protocol::Protocols::default(),
            generated: false,
        }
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
        // `done(` names a function. `shared` and `untrusted` are words of an actor header
        // only. After a dot, the reader of the member reports a name that nothing can have.
        let allowed = self.generated
            || matches!(value, "self" | "void" | "shared" | "untrusted")
            || matches!(value, "do" | "done")
                && self
                    .tokens
                    .get(self.at + 1)
                    .is_some_and(|next| matches!(next.as_str(), "(" | "<"))
            || self.at > 0 && self.tokens[self.at - 1] == ".";
        if !allowed && crate::module_names::reserved(value) {
            return Err(error(format!(
                "E_RESERVED: expected identifier, found {value}, which is a reserved word"
            )));
        }
        if !value.as_bytes().first().is_some_and(|c| {
            c.is_ascii_alphabetic() || *c == b'_' || (self.generated && *c == b'$')
        }) || !value.bytes().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.') || (self.generated && c == b'$')
        }) || matches!(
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
                | "ifnot"
                | "unless"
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
        ) {
            return Err(error(format!("expected identifier, found {value}")));
        }
        let result = value.to_owned();
        self.at += 1;
        Ok(result)
    }
    /// `true` and `false` can name the functions of a module, as in
    /// `assert.true(x)` (atto-spec standard-assert-module-v1).
    fn boolean_name(&mut self) -> Option<String> {
        let name = self.peek();
        let name = matches!(name, "true" | "false").then(|| name.to_owned())?;
        self.at += 1;
        Some(name)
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
        if let ([name], [row]) = (first.name.as_slice(), first.args.as_slice())
            && name == "InvertedArray"
        {
            self.stores.push(row.clone());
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
        if let Some(ty) = self.function_or_tuple_type(depth)? {
            return Ok(ty);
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
                args.push(self.type_argument(depth + 1)?);
                if !self.eat(",") {
                    break;
                }
            }
            self.need(">")?;
        }
        if let Some(ty) = function::sendable(&name, &args) {
            return Ok(ty);
        }
        protocol::kept(name.last().map_or("", String::as_str), &args)?;
        self.protocol_handle(TypeSyntax {
            name,
            args,
            lifetime: None,
        })
    }
    /// `Type name` or `name: Type`. Both declare the same parameter.
    fn typed_name(&mut self) -> Result<(TypeSyntax, String), String> {
        if self.tokens.get(self.at + 1).is_some_and(|next| next == ":") {
            let name = self.name()?;
            self.need(":")?;
            return Ok((self.ty(0)?, name));
        }
        let ty = self.ty(0)?;
        if self.peek() == "mut" {
            return Err(error("write mut before the parameter type"));
        }
        Ok((ty, self.name()?))
    }
    /// The receiver may have its own list, `(mut this)(int n)`, where it can
    /// take any name, or lead the argument list as `(mut self, int n)`. There
    /// only `self` is a receiver, because another name would be a parameter
    /// without a type.
    fn parameters(&mut self, method: bool) -> Result<(Vec<Parameter>, Receiver), String> {
        self.need("(")?;
        let mut receiver = Receiver::implicit();
        fn token(parser: &Parser, offset: usize) -> Option<&str> {
            parser.tokens.get(parser.at + offset).map(String::as_str)
        }
        let named = usize::from(self.peek() == "mut");
        let own_list = token(self, named + 1) == Some(")") && token(self, named + 2) == Some("(");
        if method && (own_list || token(self, named) == Some("self")) {
            receiver.mode = if self.eat("mut") {
                ReceiverMode::Write
            } else {
                ReceiverMode::Read
            };
            receiver.name = self.name()?;
            if self.eat(")") {
                let params = if self.peek() == "(" {
                    self.parameters(false)?.0
                } else {
                    Vec::new()
                };
                return Ok((params, receiver));
            }
            self.need(",")?;
        }
        let mut params = Vec::new();
        if self.peek() != ")" {
            loop {
                // `rebind` is a type name when only a parameter name follows it,
                // and a parameter name when a `:` does.
                let rebind = self.peek() == "rebind"
                    && token(self, 1) != Some(":")
                    && !matches!(token(self, 2), Some("," | ")") | None);
                self.at += usize::from(rebind);
                // `take! T x`, `take! x: T` and `x: take! T`.
                let typed = 2 * usize::from(token(self, 1) == Some(":"));
                let at = token(self, typed).unwrap_or_default();
                if let Some((operator, instead)) = signature_operator(at, token(self, typed + 1)) {
                    return Err(error(format!(
                        "E_SIGNATURE: {operator} belongs at the call, not on a parameter; write {instead}"
                    )));
                }
                let loan = if self.eat("mut") {
                    Loan::BorrowMut
                } else {
                    Loan::Default
                };
                let (ty, name) = self.typed_name()?;
                params.push(Parameter {
                    name,
                    ty,
                    loan,
                    rebind,
                });
                if params.len() > MAX_FIELDS {
                    return Err(error("parameter limit"));
                }
                if !self.eat(",") {
                    break;
                }
            }
        }
        self.need(")")?;
        Ok((params, receiver))
    }
    /// The capacity of a new channel, after any spelling of its type.
    fn channel_of(
        &mut self,
        channel: TypeSyntax,
        written: &str,
        depth: usize,
    ) -> Result<Expr, String> {
        let mut args = self.arguments(depth + 1)?;
        match (args.pop(), args.is_empty()) {
            (Some(capacity), true) => Ok(Expr::ChannelNew(channel, Box::new(capacity))),
            _ => Err(error(format!("{written} takes one argument, its capacity"))),
        }
    }
    fn arguments(&mut self, depth: usize) -> Result<Vec<Expr>, String> {
        self.need("(")?;
        let mut args = Vec::new();
        let mut places = Vec::new();
        if self.peek() != ")" {
            loop {
                let mut label = None;
                let mut start = self.at;
                // `|| : int -> 1` has no parameters and is not an argument called `||`.
                // `twice::compose inc` starts with a function, not with a label.
                if !self.at_lambda()
                    && !self.at_tokens_after(1, &[":", ":"])
                    && self
                        .tokens
                        .get(self.at + 1)
                        .is_some_and(|token| token == ":" || token == "=")
                {
                    let name = self.name()?;
                    if !self.eat(":") {
                        self.need("=")?;
                    }
                    start = self.at;
                    label = Some(name.clone());
                    args.push(Expr::NamedArg(name, Box::new(self.expr(0, depth + 1)?)));
                } else {
                    args.push(self.expr(0, depth + 1)?);
                }
                places.push(((start, self.at), label));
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
        self.cover_arguments(places);
        Ok(args)
    }
    fn at_tokens(&self, expected: &[&str]) -> bool {
        self.at_tokens_after(0, expected)
    }
    fn at_tokens_after(&self, skipped: usize, expected: &[&str]) -> bool {
        let at = self.at + skipped;
        self.tokens
            .get(at..at + expected.len())
            .is_some_and(|tokens| {
                tokens
                    .iter()
                    .zip(expected)
                    .all(|(token, text)| token == text)
            })
    }
    /// At `sleep(5ms)`. A plain `sleep(milliseconds)` is read as a call.
    fn at_timer(&self) -> bool {
        let token = |ahead: usize| self.tokens.get(self.at + ahead).map(String::as_str);
        token(0) == Some("sleep")
            && token(1) == Some("(")
            && token(2).is_some_and(|text| text.starts_with(|first: char| first.is_ascii_digit()))
            && token(3).is_some_and(|text| text.starts_with(|first: char| first.is_alphabetic()))
    }
    fn expr(&mut self, precedence: u8, depth: usize) -> Result<Expr, String> {
        if depth > MAX_DEPTH {
            return Err(error("expression nesting limit"));
        }
        if precedence == 0 && self.at_pair() {
            return self.pair(depth);
        }
        let start = self.at;
        let mut root = start;
        // `handle_state(...)` and `self.handle_state(...)` are one intrinsic.
        let guard = if self.at_tokens(&["self", ".", "handle_state"]) {
            3
        } else if self.at_tokens(&["handle_state", "(", "critical", "-"]) {
            1
        } else {
            0
        };
        let mut value = if guard != 0 {
            self.at += guard;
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
            let names = self.names_begin();
            self.names_state(&binding);
            let block = (self.peek() == "{").then_some(self.at);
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
            self.names_state_end(names, block);
            self.need(")")?;
            Expr::StateGuard(write, binding, body, result)
        } else if self.at_timer() {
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
        } else if self.at_lambda() {
            self.lambda(depth)?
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
                    let source = self.at;
                    let endpoint = self.expr(0, depth + 1)?;
                    let until = self.at;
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
                    let names = self.names_begin();
                    self.names_selected(&binding, (source, until));
                    self.need("->")?;
                    let arm = self.expr(0, depth + 1)?;
                    self.names_end(names);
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
                    // A comma can follow the last element too.
                    if !self.eat(",") || self.peek() == "]" {
                        break;
                    }
                }
                self.need("]")?;
            }
            Expr::List(values)
        } else if self.eat("(") {
            let first = self.expr(0, depth + 1)?;
            if self.peek() == "," {
                // `(a, b)` is `tuple(a, b)`.
                let mut values = vec![first];
                while self.eat(",") {
                    values.push(self.expr(0, depth + 1)?);
                }
                self.need(")")?;
                Expr::Call(Box::new(Expr::Name("tuple".into())), values)
            } else {
                self.need(")")?;
                first
            }
        } else if self.peek() == "Channel"
            && self
                .tokens
                .get(self.at + 1)
                .is_some_and(|token| token == "<")
        {
            let channel = self.ty(0)?;
            self.need(".")?;
            self.need("bounded")?;
            self.channel_of(channel, "Channel.bounded", depth)?
        } else if self.peek() == "Channel"
            && self
                .tokens
                .get(self.at + 1)
                .is_some_and(|token| token == ".")
            && self
                .tokens
                .get(self.at + 2)
                .is_some_and(|token| token == "new")
        {
            // `Channel.new<T>(n)` is `Channel<T>.bounded(n)`.
            self.at += 3;
            self.need("<")
                .map_err(|_| error("Channel.new needs its element type: Channel.new<T>(n)"))?;
            let element = self.ty(1)?;
            self.need(">")?;
            let channel = TypeSyntax {
                name: vec!["Channel".into()],
                args: vec![element],
                lifetime: None,
            };
            self.channel_of(channel, "Channel.new", depth)?
        } else if self.target_type_name() || self.store_type_name() {
            Expr::Type(self.ty(0)?)
        } else if self.peek() == "task" && self.tokens.get(self.at + 1).is_none_or(|v| v != ".") {
            // `task.can_admit(...)` reads what `import task from std.task;` binds.
            self.at += 1;
            let result = if self.eat("<") {
                let result = self.ty(0)?;
                self.need(">")?;
                Some(result)
            } else {
                None
            };
            let (names, block) = (self.names_begin(), self.at);
            self.names_task();
            self.need("{")?;
            let body = self.statements(&["}"], depth + 1)?;
            self.need("}")?;
            self.names_state_end(names, Some(block));
            Expr::Task(result, body)
        } else if let Some(started) = self.started_operation(depth)? {
            started
        } else if self.peek() == "try" {
            self.one_channel_word()?;
            self.at += 1;
            if !matches!(self.peek(), "readch" | "writech" | "select") {
                self.try_value(depth)?
            } else if self.eat("writech") {
                let start = self.at;
                let channel = self.expr(0, depth + 1)?;
                self.need(",")?;
                let middle = self.at;
                let value = self.expr(0, depth + 1)?;
                self.names_written(start, middle);
                Expr::TryChannelWrite(Box::new(channel), Box::new(value))
            } else {
                self.need("readch")?;
                Expr::Prefix("try readch".into(), Box::new(self.expr(8, depth + 1)?))
            }
        } else if self.eat("spawn") {
            let token = self.at - 1;
            let actor = self.ty(0)?;
            let args = self.arguments(depth + 1)?;
            let written = format!("spawn {}", actor.name.join("."));
            self.cover_call(token, token, written, args.len());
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
            match self.protocol_start(&actor) {
                Some(start)
                    if mailbox_capacity.is_none()
                        && selection == SupervisorSelection::InheritedLegacy =>
                {
                    Expr::Call(Box::new(start), args)
                }
                Some(_) => {
                    return Err(error(
                        "E_PROTOCOL_SPAWN: an actor with a protocol is spawned without options",
                    ));
                }
                None => Expr::Spawn(actor, args, mailbox_capacity, selection),
            }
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
        } else if let Some(negated) = self.conditional_head() {
            self.value_if(negated, depth)?
        } else if self.eat("new") {
            let token = self.at - 1;
            let ty = self.ty(0)?;
            if ty.name.as_slice() == ["Channel"] {
                self.channel_of(ty, "new Channel", depth)?
            } else {
                let args = self.arguments(depth + 1)?;
                let written = format!("{}.constructor/{}", ty.name.join("."), args.len());
                self.cover_call(token, token, written, args.len());
                Expr::New(ty, args)
            }
        } else if self.peek() == "-"
            && self
                .tokens
                .get(self.at + 1)
                .is_some_and(|token| is_minimum_magnitude(token))
        {
            // The magnitude alone does not fit in an int; with its sign it does.
            self.at += 2;
            Expr::Int(i64::MIN)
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
                | "trap!?"
                | "trap"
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
            let token = self.peek();
            let value = if token.contains('.') {
                Expr::Double(double::literal(token)?)
            } else {
                let text = crate::frontend::integer_digits(token)?;
                Expr::Int(text.parse().map_err(|_| error("integer literal"))?)
            };
            self.at += 1;
            value
        } else {
            let name = self.name()?;
            self.names_read();
            Expr::Name(name)
        };
        let mut chain = 0;
        loop {
            chain += 1;
            if chain > MAX_DEPTH {
                return Err(error("expression chain limit"));
            }
            if self.at_function_method() {
                value = self.function_method(value, depth)?;
                continue;
            }
            if self.eat(".") {
                root = self.at - 1;
                let member = if self.eat("end") {
                    "end".into()
                } else if let Some(name) = self.boolean_name() {
                    name
                } else {
                    self.name()?
                };
                self.names_member(&value, &member, root);
                value = Expr::Member(Box::new(value), member);
                continue;
            }
            if self.eat("[") {
                let index = self.expr(0, depth + 1)?;
                self.need("]")?;
                value = Expr::Index(Box::new(value), Box::new(index));
                continue;
            }
            if let Some(owner) = self.variant_owner(&value) {
                value = owner;
                continue;
            }
            if self.variant_clause(&mut value)? {
                continue;
            }
            let after = self.at;
            if let Some(arguments) = self.call_type_arguments(&value) {
                value = Expr::Generic(Box::new(value), arguments);
            }
            if self.braced_case(&value) {
                self.at += 1;
                value = self
                    .variant_fields(value, depth)?
                    .map_err(|_| error("enum fields"))?;
                self.need(")")?;
                continue;
            }
            if self.peek() == "(" {
                let mut args = self.arguments(depth + 1)?;
                let called = match &value {
                    Expr::Generic(called, _) => called,
                    called => called,
                };
                // A method is reported at its dot.
                let (token, name) = match called {
                    Expr::Name(name) => (after - 1, name.as_str()),
                    Expr::Member(_, name) => (after - 2, name.as_str()),
                    _ => (after, ""),
                };
                let written = format!("{name}/{}", args.len());
                if matches!(called, Expr::Member(..)) {
                    self.names_called(token);
                }
                self.cover_call(start, token, written, args.len());
                self.thread_options(&value, &mut args, depth)?;
                future::takes_argument(&value, &mut args);
                value = Expr::Call(Box::new(value), args);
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
                root = self.at - 1;
                let yes = self.expr(0, depth + 1)?;
                self.need(":")?;
                let no = self.expr(0, depth + 1)?;
                self.names_choice();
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
            root = self.at;
            self.at += 1;
            let rhs = self.expr(level + 1, depth + 1)?;
            value = future::compared(&op, value, rhs);
        }
        self.root = root;
        Ok(value)
    }
    /// `if c then a elif d then b else c fi` as a value (atto-spec chapter 27).
    fn value_if(&mut self, negated: bool, depth: usize) -> Result<Expr, String> {
        self.names_choice();
        let mut condition = self.expr(0, depth + 1)?;
        if negated {
            condition = Expr::Prefix("!".into(), Box::new(condition));
        }
        self.need("then")?;
        let yes = self.value_arm(depth + 1)?;
        let no = if self.eat("elif") {
            self.value_if(false, depth + 1)?
        } else {
            self.need("else")?;
            let no = self.value_arm(depth + 1)?;
            self.need("fi")?;
            no
        };
        Ok(Expr::Choose(
            Box::new(condition),
            Box::new(yes),
            Box::new(no),
        ))
    }
    /// One arm of a value `if`: immutable bindings and expressions, separated by `;` or
    /// `,`. The last expression is the value, and a `;` after it changes nothing.
    fn value_arm(&mut self, depth: usize) -> Result<Expr, String> {
        let names = self.names_begin();
        let mut before = Vec::new();
        loop {
            if before.len() >= MAX_LOCALS {
                return Err(error("statement limit"));
            }
            if matches!(self.peek(), "val" | "const") {
                before.push(self.binding_decl()?);
                self.need(";")?;
                continue;
            }
            let value = self.expr(0, depth + 1)?;
            let comma = self.eat(",");
            let more = comma || self.eat(";");
            if !more || (!comma && matches!(self.peek(), "elif" | "else" | "fi")) {
                self.names_end(names);
                return Ok(if before.is_empty() {
                    value
                } else {
                    Expr::Arm(before, Box::new(value))
                });
            }
            before.push(Stmt::Eval(value));
        }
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
    /// A conditional statement after its first word: `if c { ... }`, `if c do ... fi` or
    /// `do if c then ... fi`. `marker` is the word that opens the arms, once known.
    /// `head` is the token of the outermost `if` that this branch belongs to.
    fn branch(
        &mut self,
        negated: bool,
        marker: Option<&str>,
        depth: usize,
        head: usize,
        previous: Option<usize>,
    ) -> Result<Stmt, String> {
        let start = self.at;
        let mut condition = self.expr(0, 0)?;
        let arm = if negated {
            head
        } else {
            self.cover_condition(start)
        };
        let guard = match previous {
            Some(previous) => self.cover_next_arm(previous, "elif", arm, start),
            // `ifnot c` and `unless c` keep the word that negates.
            None => self.cover_guard("if", arm, start - usize::from(negated)),
        };
        if negated {
            condition = Expr::Prefix("!".into(), Box::new(condition));
        }
        let marker = match marker {
            Some("then") => {
                self.need("then")?;
                "then"
            }
            _ if self.block_do()? => "do",
            Some(word) => return Err(self.need(word).unwrap_err()),
            None => {
                self.need("{")?;
                let mut yes = self.statements(&["}"], depth + 1)?;
                self.cover_arm(guard, arm, &mut yes);
                self.need("}")?;
                let no = if self.eat("else") {
                    self.need("{")?;
                    let guard = self.cover_next_arm(guard, "else", head, head);
                    let mut no = self.statements(&["}"], depth + 1)?;
                    self.cover_arm(guard, head, &mut no);
                    self.need("}")?;
                    no
                } else {
                    self.cover_missing_else(head)
                };
                return Ok(Stmt::If(condition, yes, no));
            }
        };
        let mut yes = self.statements(&["elif", "else", "else do", "fi"], depth + 1)?;
        self.cover_arm(guard, arm, &mut yes);
        let no = if self.eat("elif") {
            vec![self.branch(false, Some(marker), depth + 1, head, Some(guard))?]
        } else {
            let no = if self.eat("else") || (marker == "do" && self.eat("else do")) {
                let guard = self.cover_next_arm(guard, "else", head, head);
                let mut no = self.statements(&["fi"], depth + 1)?;
                self.cover_arm(guard, head, &mut no);
                no
            } else {
                self.cover_missing_else(head)
            };
            self.need("fi")?;
            no
        };
        Ok(Stmt::If(condition, yes, no))
    }
    /// Whether the head of a conditional comes next, and whether it negates.
    fn conditional_head(&mut self) -> Option<bool> {
        if self.eat("if") {
            return Some(false);
        }
        (self.eat("ifnot") || self.eat("unless")).then_some(true)
    }
    /// `guard test, test { ... }` or `guard test, test else ... end`: an `if` on the
    /// failed tests whose block leaves on every path (atto-spec 29).
    fn guard_statement(&mut self, depth: usize) -> Result<Stmt, String> {
        let head = self.at - 1;
        let mut test = self.expr(0, 0)?;
        while self.eat(",") {
            test = Expr::Binary("&&".into(), Box::new(test), Box::new(self.expr(0, 0)?));
        }
        let guard = self.cover_guard("if", head, head);
        let end = if self.eat("else") {
            "end"
        } else {
            self.need("{")?;
            "}"
        };
        let mut failure = self.statements(&[end], depth + 1)?;
        self.cover_arm(guard, head, &mut failure);
        self.need(end)?;
        if !leaves_guard(&failure) || failure.iter().any(fails) {
            return Err(error(
                "E_GUARD: every path of a guard failure block must end with return, or with break or continue for a loop around the guard",
            ));
        }
        Ok(Stmt::If(
            Expr::Prefix("!".into(), Box::new(test)),
            failure,
            self.cover_missing_else(head),
        ))
    }
    /// Whether the parentheses here hold names, as in `val (a, b) = pair`, and
    /// not a type, as in `val (fnc(int) => int) f = g`.
    fn tuple_pattern(&self) -> bool {
        let mut depth = 0usize;
        for (offset, token) in self.tokens[self.at..].iter().enumerate() {
            match token.as_str() {
                "(" => depth += 1,
                ")" if depth == 1 => return self.tokens[self.at + offset + 1] == "=",
                ")" => depth -= 1,
                "<eof>" => break,
                _ => {}
            }
        }
        true
    }
    fn binding_decl(&mut self) -> Result<Stmt, String> {
        let head = self.at;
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
        if self.peek() == "(" && self.tuple_pattern() {
            self.at += 1;
            let mut names = vec![self.name()?];
            while self.eat(",") {
                names.push(self.name()?);
            }
            self.need(")")?;
            self.need("=")?;
            let start = self.at;
            let value = self.expr(0, 0)?;
            self.names_let(head, &names, start, flavor);
            return Ok(Stmt::TupleLet(names, value, flavor));
        }
        if self.at_pair() {
            let name = self.name()?;
            let start = self.at + 1;
            let value = self.pair_value(name.clone(), 0)?;
            self.names_let(head, std::slice::from_ref(&name), start, flavor);
            return Ok(Stmt::Let(name, None, value, flavor));
        }
        let annotation = self.tokens.get(self.at + 1).map(String::as_str);
        let (name, ty) = match annotation {
            Some("=" | "<-") => (self.name()?, None),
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
        // `let a <- b` lends an object, where `let a = b` asks for an owner.
        if flavor.rebinds() && self.eat("<-") {
            let start = self.at;
            let value = self.expr(0, 0)?;
            self.names_let(head, std::slice::from_ref(&name), start, flavor);
            return Ok(Stmt::Let(name, ty, arrow::source(value), flavor));
        }
        self.need("=")?;
        let start = self.at;
        let value = self.expr(0, 0)?;
        self.names_let(head, std::slice::from_ref(&name), start, flavor);
        Ok(Stmt::Let(name, ty, value, flavor))
    }
    fn set_statement(&mut self) -> Result<Stmt, String> {
        // `x++` means `set x++`. Fields and elements also take `=`; a variable does not.
        let head = self.at;
        let arrow = self.eat("set");
        let start = self.at;
        let target = self.expr(OPERAND, 0)?;
        let end = self.at;
        let step = self.eat("++");
        let value = if step {
            if inverted::calls(&target) {
                return Err(error(
                    "E_INCREMENT: bind the call to a local first; `++` reads and writes its target",
                ));
            }
            Expr::Binary("+".into(), Box::new(target.clone()), Box::new(Expr::Int(1)))
        } else {
            if self.peek() == "="
                && let Expr::Name(name) = &target
            {
                return Err(error(format!(
                    "E_ASSIGN_NEEDS_ARROW: write `set {name} <- value` to give a variable a new value"
                )));
            }
            if !(arrow && self.eat("<-")) {
                self.need("=")?;
            }
            self.expr(0, 0)?
        };
        self.names_set(head, (start, end), &target, step);
        Ok(Stmt::Set(target, value))
    }
    /// `before` gets the counter of the init clause, which runs once.
    fn for_statement(&mut self, depth: usize, before: &mut Vec<Stmt>) -> Result<Stmt, String> {
        let header = self.at;
        let names = self.names_begin();
        // `for const x of xs {` needs no parentheses.
        let bare = matches!(self.peek(), "const" | "val" | "let");
        if !bare {
            self.need("(")?;
        }
        if let Some((name, exclusive)) = self.element_loop()? {
            let source = self.at;
            let array = self.expr(0, 0)?;
            self.cover_guard("for-in", header - 1, source);
            self.names_element(&name, header, source);
            if !bare {
                self.need(")")?;
            }
            let body = self.loop_body(depth)?;
            self.names_end(names);
            self.cover_close();
            return Ok(Stmt::ForEach(name, exclusive, array, body));
        }
        if bare {
            return Err(error("a loop with a counter needs parentheses"));
        }
        before.extend(self.cover_statement(self.at));
        let init = self.binding_decl()?;
        self.need(";")?;
        let start = self.at;
        let condition = self.expr(0, 0)?;
        let test = self.cover_condition(start);
        self.need(";")?;
        let step_at = self.at;
        let step = self.set_statement()?;
        self.need(")")?;
        self.cover_guard("for", test, header);
        let body = self.loop_body(depth)?;
        self.names_end(names);
        self.cover_close();
        // The step is numbered after the body it precedes.
        let step = self
            .cover_statement(step_at)
            .into_iter()
            .chain([step])
            .collect();
        Ok(Stmt::For(Box::new(init), condition, step, body))
    }
    fn statements(&mut self, terminators: &[&str], depth: usize) -> Result<Vec<Stmt>, String> {
        if depth > MAX_DEPTH {
            return Err(error("statement nesting limit"));
        }
        let gives_value = std::mem::take(&mut self.gives_value);
        let mut body = Vec::new();
        let names = self.names_begin();
        let enclosing = self.cover_current();
        // A counter can precede each statement, and a `for` has two.
        let limit = if self.cover.is_some() {
            3 * MAX_LOCALS
        } else {
            MAX_LOCALS
        };
        while !terminators.contains(&self.peek()) {
            if body.len() >= limit {
                return Err(error("statement limit"));
            }
            let head = self.cover_head();
            body.extend(self.cover_statement(head));
            if gives_value && let Some(value) = self.closing_value(terminators, depth)? {
                body.push(value);
                continue;
            }
            let statement = if matches!(self.peek(), "val" | "const" | "let") {
                self.cover_binds(head);
                let stmt = self.binding_decl()?;
                self.need(";")?;
                match self.cover_bound(head) {
                    Some((before, after)) => {
                        body.extend([before, stmt]);
                        after
                    }
                    None => stmt,
                }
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
                let start = self.at;
                let value = self.expr(0, 0)?;
                self.names_field(head, &field, start, false);
                self.need(";")?;
                // Only a constructor initializes. Elsewhere this is an ordinary
                // write, with the ownership and actor state rules of `set`.
                if self.in_constructor {
                    Stmt::InitField(field, value)
                } else {
                    let place = Expr::Member(Box::new(Expr::Name("self".into())), field);
                    Stmt::Set(place, value)
                }
            } else if self.peek() == "set" || self.at_assignment() {
                let stmt = self.set_statement()?;
                self.need(";")?;
                stmt
            } else if self.eat("for") {
                self.for_statement(depth, &mut body)?
            } else if self.eat("while") {
                let start = self.at;
                let condition = self.expr(0, 0)?;
                self.cover_guard("while", self.cover_condition(start), start);
                let end = if self.eat("{") {
                    "}"
                } else {
                    if !self.block_do()? {
                        self.need("do")?;
                    }
                    "done"
                };
                let body = self.statements(&[end], depth + 1)?;
                self.cover_close();
                self.need(end)?;
                let mut loop_body = Vec::new();
                // `while true` only ends with break or return, as `loop` does.
                if !matches!(condition, Expr::Bool(true)) {
                    loop_body.push(Stmt::If(
                        Expr::Prefix("!".into(), Box::new(condition)),
                        vec![Stmt::Break],
                        Vec::new(),
                    ));
                }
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
            } else if self.eat("throw!") || self.eat("throw") {
                let value = self.expr(0, 0)?;
                self.need(";")?;
                Stmt::Throw(value)
            } else if self.eat("raise!") || self.eat("raise") {
                let value = self.expr(0, 0)?;
                self.need(";")?;
                Stmt::Raise(value)
            } else if self.peek() == "defer"
                || (self.peek() == "susp"
                    && self.tokens.get(self.at + 1).is_some_and(|v| v == "defer"))
            {
                let suspends = self.eat("susp");
                self.need("defer")?;
                let cleanup = self.deferred(suspends, head, depth)?;
                // The cleanup covers everything after its registration, so a
                // later `defer` nests inside and runs first.
                self.gives_value = gives_value;
                let rest = self.statements(terminators, depth + 1)?;
                body.push(Stmt::Protect(rest, cleanup));
                break;
            } else if self.eat("writech") {
                self.write_channel()?
            } else if self.peek() == "do" {
                self.one_channel_word()?;
                self.at += 1;
                if let Some(negated) = self.conditional_head() {
                    body.push(self.branch(negated, Some("then"), depth, head, None)?);
                    continue;
                }
                if self.peek() == "task" {
                    let task = self.expr(0, depth + 1)?;
                    self.need(";")?;
                    body.push(Stmt::Eval(task));
                    continue;
                }
                if self.peek() == "try" {
                    body.push(self.do_try(head, depth)?);
                    continue;
                }
                // Waits, and `do readch ch;` drops the message that it takes.
                if self.peek() == "readch" {
                    let message = self.expr(0, depth + 1)?;
                    self.need(";")?;
                    body.push(Stmt::Eval(message));
                    continue;
                }
                if self.eat("writech") {
                    body.push(self.write_channel()?);
                    continue;
                }
                self.need("match")?;
                self.match_statement(depth)?
            } else if self.peek() == "match" {
                self.at += 1;
                self.match_statement(depth)?
            } else if self.peek() == "task"
                && self.tokens.get(self.at + 1).is_some_and(|v| v == "scope")
            {
                self.at += 2;
                if matches!(self.peek(), "supervise" | "deadline") {
                    return Err(error(
                        "E_TASK_SCOPE: only a plain task scope is supported here",
                    ));
                }
                self.need("{")?;
                let body = self.statements(&["}"], depth + 1)?;
                self.need("}")?;
                Stmt::TaskScope(body)
            } else if self.at_attempt() {
                return Err(error(
                    "E_UNUSED: an attempt gives what came of it; use it, as in 'match try writech ch, v over'",
                ));
            } else if self.bare_try() {
                return Err(error(
                    "E_TRY_VALUE: 'try … end' gives a value; write 'do try … end' for the statement",
                ));
            } else if self.eat("try") {
                self.attempt(attempts::Form::Braces, head, depth)?
            } else if self.eat("rt") {
                self.need("cooperate")?;
                self.need(";")?;
                Stmt::Cooperate
            } else if self.eat("panic") || self.eat("panic!") {
                let failure = self.expr(0, 0)?;
                self.need(";")?;
                Stmt::Panic(failure)
            } else if let Some(statement) = self.return_match_blocks(depth)? {
                statement
            } else if self.eat("return") || self.eat("^") {
                let void = self.eat("void");
                let value = if void || self.peek() == ";" {
                    None
                } else {
                    let start = self.at;
                    let value = self.expr(0, 0)?;
                    // The arms of a match return its values.
                    if !matches!(value, Expr::Match(..)) {
                        self.names_return(head, start);
                    }
                    Some(value)
                };
                // `return match ... end` is closed by its own `end`.
                if !self.eat(";")
                    && !matches!(value, Some(Expr::Match(..)))
                    && !(void && terminators.contains(&self.peek()))
                {
                    self.need(";")?;
                }
                Stmt::Return(value)
            } else if let Some(negated) = self.conditional_head() {
                self.branch(negated, None, depth, head, None)?
            } else if self.eat("guard") {
                self.guard_statement(depth)?
            } else {
                let expr = self.expr(0, 0)?;
                self.cover_expression(head);
                if !(gives_value && terminators.contains(&self.peek())) {
                    self.need(";")?;
                }
                Stmt::Eval(expr)
            };
            body.push(statement);
        }
        self.names_end(names);
        self.cover_resume(enclosing);
        if gives_value {
            Self::end_in_value(&mut body)?;
        }
        Ok(body)
    }
    /// After the word `writech`.
    fn write_channel(&mut self) -> Result<Stmt, String> {
        let start = self.at;
        let channel = self.expr(0, 0)?;
        self.need(",")?;
        let middle = self.at;
        let value = self.expr(0, 0)?;
        self.names_written(start, middle);
        self.need(";")?;
        Ok(Stmt::WriteChannel(channel, value))
    }
    /// `defer statement;`, `defer { .. };`, `defer || -> { .. };` and the
    /// capturing `defer (|int x| -> || -> { .. })(value);`.
    fn deferred(&mut self, suspends: bool, head: usize, depth: usize) -> Result<Cleanup, String> {
        let names = self.names_begin();
        let mut captures = Vec::new();
        let mut captured = Vec::new();
        let factory = self.peek() == "(" && self.tokens.get(self.at + 1).is_some_and(|v| v == "|");
        if factory {
            self.need("(")?;
            self.need("|")?;
            while !self.eat("|") {
                if !captures.is_empty() {
                    self.need(",")?;
                }
                let ty = self.ty(0)?;
                let at = self.at;
                let name = self.name()?;
                captured.push(self.names_captured(at, &name));
                captures.push((name, ty));
            }
            self.need("->")?;
        }
        let lambda = if self.eat("||") {
            true
        } else if self.peek() == "_" && self.tokens.get(self.at + 1).is_some_and(|v| v == "->") {
            self.at += 1;
            true
        } else {
            false
        };
        if lambda {
            self.need("->")?;
        } else if factory {
            return Err(error(
                "a defer factory returns a cleanup without parameters",
            ));
        }
        if !lambda && self.peek() != "{" {
            // One delayed statement. An `await` it writes itself is explicit.
            let start = self.at;
            let mut end = start;
            while !matches!(self.tokens[end].as_str(), ";" | "<eof>") {
                end += 1;
            }
            let suspends = suspends || self.tokens[start..end].iter().any(|v| v == "await");
            let enclosing = self.cover_current();
            let mut body: Vec<_> = self.cover_statement(start).into_iter().collect();
            let expression = self.peek() != "set";
            body.push(if expression {
                let value = self.expr(0, 0)?;
                self.cover_expression(start);
                Stmt::Eval(value)
            } else {
                self.set_statement()?
            });
            self.cover_resume(enclosing);
            self.cover_block("cleanup", head, &mut body);
            self.need(";")?;
            return Ok(Cleanup {
                captures: Vec::new(),
                body,
                suspends,
                finally: false,
            });
        }
        self.need("{")?;
        let mut body = self.statements(&["}"], depth + 1)?;
        self.need("}")?;
        self.names_end(names);
        self.cover_block("cleanup", head, &mut body);
        let mut arguments = Vec::new();
        if factory {
            self.need(")")?;
            arguments = self.arguments(depth + 1)?;
            if arguments.len() != captures.len() {
                return Err(error("defer factory argument count"));
            }
            self.names_capture(head, &captured);
        }
        self.need(";")?;
        Ok(Cleanup {
            captures: captures
                .into_iter()
                .zip(arguments)
                .map(|((name, ty), value)| (name, ty, value))
                .collect(),
            body,
            suspends,
            finally: false,
        })
    }
    /// The arms of a channel write outcome or a `Result`.
    fn outcome_arms(&mut self, depth: usize) -> Result<Vec<OutcomeArm>, String> {
        let result_arms = self
            .tokens
            .get(self.at + 1)
            .is_some_and(|v| v == "Ok" || v == "Err");
        let mut arms = Vec::new();
        while !self.eat("end") {
            let names = self.names_begin();
            let arm = self.at;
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
                if self.at_nested_pattern() {
                    return Err(nested_arm());
                }
                let name = self.name()?;
                self.need(")")?;
                Some(name)
            } else {
                None
            };
            self.need("->")?;
            self.need("{")?;
            self.names_pattern(arm, binding.as_deref().into_iter());
            let body = self.statements(&["}"], depth + 1)?;
            self.names_end(names);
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
    /// `return match v over on P -> { return a; } ... end`. Every arm leaves the
    /// function with its own `return`, so this is the statement match. The
    /// first arm decides: `None` leaves any other statement unread.
    fn return_match_blocks(&mut self, depth: usize) -> Result<Option<Stmt>, String> {
        let start = self.at;
        if !matches!(self.peek(), "return" | "^")
            || self
                .tokens
                .get(start + 1)
                .is_none_or(|token| token != "match")
        {
            return Ok(None);
        }
        let mark = self.cover_mark();
        self.at += 2;
        let block = self.expr(0, 0).is_ok()
            && self.eat("over")
            && matches!(self.peek(), "on" | "default")
            && self.pattern().is_ok()
            && self.peek() == "{";
        self.at = start;
        self.cover_rewind(mark);
        if !block {
            return Ok(None);
        }
        self.at += 2;
        let statement = self.match_statement(depth)?;
        let bodies: Vec<&Vec<Stmt>> = match &statement {
            Stmt::TryWriteMatch(_, arms) => arms.iter().map(|arm| &arm.2).collect(),
            Stmt::EnumMatch(_, arms) => arms.iter().map(|arm| &arm.1).collect(),
            _ => Vec::new(),
        };
        if bodies.is_empty()
            || !bodies
                .iter()
                .all(|body| matches!(body.last(), Some(Stmt::Return(Some(_)))))
        {
            return Err(error(
                "each block arm of a returned match must end with return and a value",
            ));
        }
        Ok(Some(statement))
    }
    /// A statement match, after the word `match`.
    fn match_statement(&mut self, depth: usize) -> Result<Stmt, String> {
        let head = self.at - 1;
        if self.eat("<") {
            self.need("void")?;
            self.need(">")?;
        }
        let subject = self.at;
        let reported = self.cover_binding(head);
        let target = self.expr(0, 0)?;
        self.cover_match(reported, subject);
        let statement = self.match_arms(target, depth)?;
        self.cover_close();
        Ok(statement)
    }
    fn match_arms(&mut self, target: Expr, depth: usize) -> Result<Stmt, String> {
        self.need("over")?;
        // Channel receipts and typed mail both have an `on` introducer.
        // Only the type pattern narrows a borrowed message payload.
        if self.peek() == "default"
            || self.peek() == "on" && !self.tokens.get(self.at + 1).is_some_and(|v| v == "is")
        {
            let start = self.at;
            let mark = self.cover_mark();
            return match self.outcome_arms(depth) {
                Ok(arms) => Ok(Stmt::TryWriteMatch(target, arms)),
                // An enum may reuse an outcome name for one of its variants.
                Err(failure) => {
                    let outcome = matches!(
                        self.tokens.get(start + 1).map(String::as_str),
                        Some("Accepted" | "Full" | "Closed" | "Ok" | "Err")
                    );
                    self.at = start;
                    self.cover_rewind(mark);
                    match self.enum_arms(depth) {
                        Ok(arms) => Ok(Stmt::EnumMatch(target, arms)),
                        Err(_) if outcome && failure != nested_arm() => Err(failure),
                        Err(other) => Err(other),
                    }
                }
            };
        }
        let mut arms = Vec::new();
        while !self.eat("end") {
            let names = self.names_begin();
            let arm = self.at;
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
            self.names_pattern(arm, std::iter::once(name.as_str()));
            let body = self.statements(&["}"], depth + 1)?;
            self.names_end(names);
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
        public: Visibility,
        method: bool,
        routine: bool,
    ) -> Result<RawFunction, String> {
        let name_at = self.at - 1;
        let mut lifetimes = Vec::new();
        let mut type_parameter = None;
        let targets = self.targets.len();
        // `<T, lt! a>` is a borrow signature, `<T>` a generic function.
        let token = |at: usize| self.tokens.get(self.at + at).map(String::as_str);
        let is_lifetime = |token| matches!(token, Some("lt!" | "lifetime!"));
        let type_parameters = if token(0) != Some("<")
            || is_lifetime(token(1))
            || (token(2) == Some(",") && is_lifetime(token(3)))
        {
            Vec::new()
        } else {
            self.type_parameters()?
        };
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
                let lifetime = self
                    .name()
                    .map_err(|_| error("E_LIFETIME: invalid lifetime name"))?;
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
        let (params, receiver) = self.parameters(method)?;
        let entry = self.cover_entry(&name, params.len(), name_at);
        if !self.eat(":") {
            self.need("->")?;
        }
        self.elided_borrow_result = lifetimes.is_empty();
        let result = self.result_ty()?;
        self.named_signature = false;
        self.elided_borrow_result = false;
        self.cover_signature(method.then_some(&receiver), &params, Some(&result));
        let mut body = if self.eat("{") {
            let body = self.statements(&["}"], 0)?;
            self.need("}")?;
            body
        } else {
            self.need("->")?;
            let start = self.at;
            let site = self.cover_statement(start);
            let value = self.expr(0, 0)?;
            self.names_return(start, start);
            self.need(";")?;
            site.into_iter()
                .chain([Stmt::Return(Some(value))])
                .collect()
        };
        self.cover_end();
        body.splice(0..0, entry);
        if !type_parameters.is_empty() {
            self.cover_generic();
            self.no_targets_since(targets)?;
        }
        Ok(RawFunction {
            name,
            type_parameters,
            copy: false,
            type_parameter,
            lifetimes,
            public,
            receiver,
            routine,
            suspends: false,
            static_method: false,
            params,
            result,
            body,
        })
    }
    fn class(&mut self, public: Visibility) -> Result<RawClass, String> {
        let name = self.name()?;
        errors::reserved(&name)?;
        self.cover_type(Some(("class", &name)));
        let targets = self.targets.len();
        let type_parameters = self.type_parameters()?;
        if !type_parameters.is_empty() {
            self.cover_generic_owner();
        }
        let extends = if self.eat("extends") {
            Some(self.ty(0)?)
        } else {
            None
        };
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
            let member = self.at;
            let member_public = self.visibility()?;
            let class_only = member_public == Visibility::Private && self.eat("private");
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
                self.names_declares(&name, &field);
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
            } else if let Some((ty, field)) = self.plain_field(true) {
                self.names_declares(&name, &field);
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
                    mutable: false,
                    writable_ref: false,
                    init,
                });
            } else if self.eat("constructor") {
                if constructor.is_some() {
                    return Err(error(
                        "multiple explicit constructors require overload lowering",
                    ));
                }
                let (params, _) = self.parameters(false)?;
                let entry = self.cover_entry("constructor", params.len(), member);
                self.cover_signature(Some(&Receiver::implicit()), &params, None);
                self.need("{")?;
                self.in_constructor = true;
                let mut body = self.statements(&["}"], 0)?;
                body.splice(0..0, entry);
                self.in_constructor = false;
                self.need("}")?;
                self.cover_end();
                constructor = Some(RawConstructor {
                    public: member_public,
                    class_only,
                    params,
                    body,
                });
            } else {
                let suspends = self.eat("susp") || self.eat("suspends");
                let static_method = self.eat("static");
                if static_method {
                    self.need("fnc")?;
                } else if !self.eat("fnc") {
                    self.method_keyword();
                }
                let method = self.name()?;
                let mut function = self.function(method, member_public, !static_method, false)?;
                function.static_method = static_method;
                function.suspends = suspends;
                self.cover_suspends(suspends);
                methods.push(function);
                if methods.len() >= MAX_FUNCTIONS {
                    return Err(error("method limit"));
                }
            }
        }
        self.cover_type(None);
        if !type_parameters.is_empty() {
            self.no_targets_since(targets)?;
        }
        Ok(RawClass {
            name,
            type_parameters,
            copy: false,
            public,
            value_type: false,
            inverted: false,
            fields,
            methods,
            constructor,
            implements,
            extends,
        })
    }
    /// The optional `mtd` of a method in the body of its owner.
    fn method_keyword(&mut self) {
        let named = self.tokens.get(self.at + 1).is_some_and(|next| next != "(");
        self.at += usize::from(named && self.peek() == "mtd");
    }
    fn interface(&mut self, public: Visibility) -> Result<RawInterface, String> {
        let name = self.name()?;
        errors::reserved(&name)?;
        let type_parameters = self.type_parameters()?;
        let mut parents = Vec::new();
        if self.eat("extends") {
            loop {
                parents.push(self.ty(0)?);
                if parents.len() > MAX_PARENTS {
                    return Err(error("interface parent limit"));
                }
                if !self.eat(",") {
                    break;
                }
            }
        }
        self.need("as")?;
        let mut methods = Vec::new();
        while !self.eat("end") {
            self.eat("pub");
            let suspends = self.eat("susp") || self.eat("suspends");
            if self.peek() == "fnc" && self.tokens.get(self.at + 1).is_some_and(|next| next != "(")
            {
                self.at += 1;
            } else {
                self.method_keyword();
            }
            let name = self.name()?;
            if self.peek() == "<" {
                return Err(error(generics::INTERFACE_METHOD));
            }
            let (params, receiver) = self.parameters(true)?;
            if !self.eat(":") {
                self.need("->")?;
            }
            let result = self.result_ty()?;
            self.need(";")?;
            methods.push(RawInterfaceMethod {
                name,
                suspends,
                receiver_mut: receiver.mode == ReceiverMode::Write,
                params,
                result,
            });
            if methods.len() >= MAX_FUNCTIONS {
                return Err(error("interface method budget"));
            }
        }
        Ok(RawInterface {
            name,
            type_parameters,
            public,
            parents,
            methods,
        })
    }
    fn actor(&mut self, public: Visibility) -> Result<RawActor, String> {
        let first = self.at;
        let mut durable = self.durable_modifier()?;
        let isolated = self.eat("isolated");
        let serial = if isolated { false } else { self.eat("serial") };
        let unary = !isolated && !serial && self.eat("unary");
        let http_unary = unary && self.eat("http");
        if !isolated && !serial && !unary {
            self.eat("shared");
        }
        if self.durable_modifier()? {
            if durable {
                return Err(mail::one_persistence_modifier());
            }
            durable = true;
        }
        if durable && self.peek() != "actor" {
            return Err(error(
                "E_ACTOR_PERSISTENCE_MODIFIER: `durable` and `persistent` are only for actors",
            ));
        }
        self.need("actor")?;
        let name = self.name()?;
        self.cover_type(Some(("actor", &name)));
        let implemented = if self.eat("implements") {
            if isolated || unary || durable {
                return Err(error(
                    "E_TYPE: an actor with a protocol is `define actor` or `define serial actor`",
                ));
            }
            self.name()?;
            Some(self.protocol_contract(&name)?)
        } else {
            None
        };
        // One client takes one step at a time, so its turns are serial anyway.
        let converses = implemented.is_some();
        let serial = serial || converses;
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
        let contract = match implemented {
            Some(_) if contract.is_some() || one_way.is_some() || pipe_contract.is_some() => {
                return Err(error(
                    "E_TYPE: the protocol already says what the actor receives and sends",
                ));
            }
            Some(implemented) => Some(implemented),
            None => contract,
        };
        self.need("as")?;
        let mut fields = Vec::new();
        let mut members = Vec::new();
        let mut migrations = Vec::new();
        let mut mailbox_capacity = None;
        let mut has_state = false;
        let (mut init, mut on_start, mut receive, mut retire) = (None, None, None, None);
        while !self.eat("end") {
            if self.peek() == "mailbox" && self.tokens.get(self.at + 1).is_some_and(|t| t == "{") {
                if mailbox_capacity.is_some()
                    || contract.is_some()
                    || pipe_contract.is_some()
                    || unary
                {
                    return Err(error("E_MAILBOX: expected one mailbox on a general actor"));
                }
                self.at += 2;
                let mut reject = false;
                while !self.eat("}") {
                    let key = self.name()?;
                    self.need(":")?;
                    match key.as_str() {
                        "capacity" if mailbox_capacity.is_none() => {
                            let value = self
                                .peek()
                                .parse::<u32>()
                                .ok()
                                .filter(|v| (1..=1024).contains(v))
                                .ok_or_else(|| error("E_MAILBOX: expected capacity 1..1024"))?;
                            self.at += 1;
                            mailbox_capacity = Some(value);
                        }
                        "overflow" if !reject => {
                            self.need("#")?;
                            self.need("reject")?;
                            reject = true;
                        }
                        _ => return Err(error("E_MAILBOX: duplicate or unknown mailbox option")),
                    }
                    if !self.eat(",") {
                        self.need("}")?;
                        break;
                    }
                }
                if mailbox_capacity.is_none() || !reject {
                    return Err(error("E_MAILBOX: expected capacity and overflow"));
                }
                continue;
            }
            if self.at_migration() {
                migrations.push(self.migration()?);
                continue;
            }
            if self.peek() == "state" && self.tokens.get(self.at + 1).is_some_and(|t| t == "{") {
                self.at += 2;
                has_state = true;
                while !self.eat("}") {
                    let field = self.actor_field(false)?;
                    mail::add_actor_field(&mut fields, field)?;
                }
                continue;
            }
            if matches!(self.peek(), "let" | "val" | "var") {
                return Err(error(
                    "E_ACTOR_FIELD: an actor keeps its fields in a state block: state { let int count = 0; }",
                ));
            }
            let private = self.eat("private");
            let suspends = self.eat("susp") || self.eat("suspends");
            let hook = match self.peek() {
                hook @ ("receive" | "init" | "on_start" | "tear_down") => hook.to_owned(),
                _ => String::new(),
            };
            let name = if hook.is_empty() {
                if !private {
                    self.eat("private");
                }
                self.eat("fnc");
                let name = self.name()?;
                if durable && matches!(name.as_str(), "load_state" | "save_state") {
                    return Err(error(format!(
                        "E_DURABLE_HOOK_OVERRIDE: the runtime stores the state of a durable actor; remove {name}"
                    )));
                }
                name
            } else if private {
                return Err(error("actor hooks cannot be private"));
            } else {
                self.at += 1;
                format!("${hook}")
            };
            let named = self.at - 1;
            let (params, _) = self.parameters(false)?;
            let entry = self.cover_entry(name.trim_start_matches('$'), params.len(), named);
            let start = matches!(hook.as_str(), "init" | "on_start");
            let result = if self.eat(":") {
                self.ty(0)?
            } else if start {
                mail::void_type()
            } else {
                self.need("->")?;
                self.ty(0)?
            };
            self.cover_signature(None, &params, Some(&result));
            let effects = self.actor_effects()?;
            self.need("{")?;
            let mut body = self.statements(&["}"], 0)?;
            body.splice(0..0, entry);
            self.need("}")?;
            self.cover_end();
            self.cover_suspends(suspends);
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
        self.cover_type(None);
        let own_send = members.iter().any(|(member, _)| member.name == "send");
        let outputs = !own_send
            && self.tokens[first..self.at]
                .windows(4)
                .any(|words| words == ["self", ".", "send", "("]);
        Ok(RawActor {
            mailbox_capacity,
            name,
            public,
            contract,
            pipe_contract,
            converses,
            isolated,
            serial,
            unary,
            durable,
            outputs,
            has_state,
            receive,
            fields,
            receive_effects,
            init,
            on_start,
            init_written,
            retire,
            members,
            migrations,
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
    /// The name of the declaration that follows `internal`.
    fn internal_name(&self) -> Result<String, String> {
        let mut words = self.tokens[self.at..].iter().map(String::as_str);
        let mut constant = false;
        let named = match words.next() {
            Some("fnc" | "routine" | "class" | "type") => true,
            Some("susp") => words.next() == Some("fnc"),
            Some("extension") => {
                let name = self.extension_name().map(extension::symbol);
                return name.ok_or_else(|| error("an extension needs a name"));
            }
            Some("define") => words
                .find(|word| {
                    !matches!(
                        *word,
                        "inverted"
                            | "isolated"
                            | "serial"
                            | "unary"
                            | "shared"
                            | "durable"
                            | "persistent"
                    )
                })
                .is_some_and(|word| {
                    constant = word == "const";
                    constant
                        || matches!(
                            word,
                            "class" | "struct" | "interface" | "enum" | "actor" | "type"
                        )
                }),
            _ => false,
        };
        // `const int limit = 5;` or `const limit: int = 5;`.
        let name = if constant {
            let head = words.take_while(|word| !matches!(*word, "=" | "as" | ":" | ";"));
            head.last()
        } else {
            words.next()
        };
        match name {
            Some(name) if named && name != "<eof>" => Ok(name.to_owned()),
            _ => Err(error(
                "`internal` comes before a top-level declaration and cannot be combined with `pub`",
            )),
        }
    }
    /// `pub`, `pub[pkg]` or nothing.
    fn visibility(&mut self) -> Result<Visibility, String> {
        if !self.eat("pub") {
            return Ok(Visibility::Private);
        }
        if matches!(self.peek(), "[" | "(") {
            let package = self.eat("[") && self.eat("pkg") && self.eat("]");
            return package.then_some(Visibility::Package).ok_or_else(|| {
                error("E_VISIBILITY: only `pub` and `pub[pkg]` are visibility keywords")
            });
        }
        Ok(Visibility::Public)
    }
    fn at_module(&self) -> bool {
        let word = |offset| self.tokens.get(self.at + offset).map(String::as_str);
        let marker = match (word(1), word(2)) {
            (Some("pub"), Some("[")) => 4,
            (Some("pub"), _) => 1,
            _ => 0,
        };
        word(0) == Some("define") && word(1 + marker) == Some("module")
    }
    fn unit_body(&mut self, module: bool, allow_library: bool) -> Result<RawUnit, String> {
        let namespace_header = if self.eat("use") {
            // These headers have no name; the linker works it out from the path.
            let unnamed = self.eat("default") || self.eat("folder") || self.eat("file");
            self.need("namespace")?;
            if unnamed {
                self.need(";")?;
            }
            !unnamed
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
                return Err(error("a compiler library must start with its module"));
            }
            self.need("define")?;
            let public = self.visibility()?;
            self.need("module")?;
            let name = self.name()?;
            self.need("as")?;
            self.cover_module(Some(&name));
            // Every file of the package may use a plain module as well.
            Some((name, public == Visibility::Public))
        } else {
            None
        };
        let mut classes = Vec::new();
        let mut interfaces = Vec::new();
        let mut enums = Vec::new();
        let mut errors = Vec::new();
        let mut actors: Vec<RawActor> = Vec::new();
        let mut functions = Vec::new();
        let mut aliases = Vec::new();
        let mut consts = Vec::new();
        // Parts declared outside their owner bind to it once the unit is read.
        let mut declared = Vec::new();
        let mut attached = Vec::new();
        let mut methods = Vec::new();
        let mut grouped: Vec<String> = Vec::new();
        let mut file_modules: Vec<RawUnit> = Vec::new();
        let mut internal = HashSet::new();
        let mut exports = Vec::new();
        let mut reexports = Vec::new();
        let terminator = if module.is_some() { "end" } else { "<eof>" };
        while self.peek() != terminator {
            let internal_module = self.peek() == "internal" && {
                self.at += 1;
                let found = self.at_module();
                self.at -= usize::from(!found);
                found
            };
            if module.is_none() && (internal_module || self.at_module()) {
                if file_modules.len() == MAX_FILE_MODULES {
                    return Err(error("file module limit"));
                }
                let outer = std::mem::take(&mut self.targets);
                let outer_stores = std::mem::take(&mut self.stores);
                let mut module = self.unit_body(true, false)?;
                self.cover_module(None);
                module.internal_module = internal_module;
                file_modules.push(module);
                self.targets = outer;
                self.stores = outer_stores;
                continue;
            }
            if module.is_none() && self.eat("export") {
                if exports.len() + reexports.len() >= MAX_FUNCTIONS {
                    return Err(error("declaration limit"));
                }
                self.export(&mut exports, &mut reexports)?;
                continue;
            }
            if module.is_none() && self.eat("internal") {
                internal.insert(self.internal_name()?);
            }
            let mut public = self.visibility()?;
            if matches!(self.peek(), "let" | "val" | "var" | "const") {
                return Err(error(format!(
                    "E_GLOBAL_MUTABLE: `{}` cannot declare a top-level name; write `define const`",
                    self.peek()
                )));
            }
            if self.at_extension() {
                functions.push(self.extension(public)?);
            } else if self.eat("declare") {
                self.need("actor")?;
                declared.push(self.name()?);
                self.need(";")?;
            } else if self.eat("mtd") {
                methods.push(self.outside_method(public)?);
            } else if self.eat("impl") {
                let block = self.grouped_methods()?;
                grouped.extend(block.first().map(|method| method.owner.clone()));
                methods.extend(block);
            } else if self.eat("define") {
                public = public.max(self.visibility()?);
                if self.eat("protocol") {
                    self.skip_protocol()?;
                } else if self.eat("state") {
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
                } else if self.eat("type") {
                    aliases.push(self.type_alias("as", public)?);
                } else if self.eat("const") {
                    let constant = self.constant(public)?;
                    self.names_constant(&constant.name);
                    consts.push(constant);
                } else if self.eat("enum") {
                    enums.push(self.enumeration(public)?);
                } else if self.eat("interface") {
                    interfaces.push(self.interface(public)?);
                } else if self.peek() == "untrusted" {
                    return Err(error(
                        "an untrusted actor runs only inside a tenant VM, which this program is not",
                    ));
                } else if matches!(
                    self.peek(),
                    "actor" | "isolated" | "serial" | "unary" | "shared" | "durable" | "persistent"
                ) {
                    actors.push(self.actor(public)?);
                } else {
                    let inverted = self.inverted_modifier()?;
                    if self.eat("struct") {
                        let mut class = self.structure(public)?;
                        class.inverted = inverted;
                        classes.push(class);
                    } else {
                        self.need("class")?;
                        self.class_or_error(public, inverted, &mut classes, &mut errors)?;
                    }
                }
            } else if self.eat("class") {
                self.class_or_error(public, false, &mut classes, &mut errors)?;
            } else if self.eat("type") {
                aliases.push(self.type_alias("=", public)?);
            } else {
                let suspends = self.eat("susp");
                let routine = !self.eat("fnc");
                if routine {
                    self.need("routine")?;
                }
                if routine && suspends {
                    return Err(error("routine cannot suspend"));
                }
                let reserved = if module.is_some() {
                    self.boolean_name()
                } else {
                    None
                };
                let name = match reserved {
                    Some(name) => name,
                    None => self.name()?,
                };
                let mut function = self.function(name, public, false, routine)?;
                function.suspends = suspends;
                generics::waits_with_sendable(&mut function)?;
                self.cover_suspends(suspends);
                functions.push(function);
            }
            if functions.len()
                + classes.len()
                + interfaces.len()
                + enums.len()
                + errors.len()
                + actors.len()
                + declared.len()
                + attached.len()
                + methods.len()
                + aliases.len()
                + consts.len()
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
        if let Some(owner) = grouped
            .iter()
            .find(|owner| actors.iter().any(|actor| actor.name == **owner))
        {
            return Err(error(format!(
                "E_IMPL: {owner} is an actor; an impl block belongs to a class or struct"
            )));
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
        for field in classes.iter().flat_map(|class| &class.fields) {
            protocol::kept("a field", std::slice::from_ref(&field.ty))?;
        }
        for field in actors.iter().flat_map(|actor| &actor.fields) {
            protocol::kept("actor state", std::slice::from_ref(&field.ty))?;
        }
        let (handles, steps) = self.protocol_declarations(&actors, &classes)?;
        classes.extend(handles);
        functions.extend(steps);
        let uses_http = self
            .tokens
            .iter()
            .any(|token| matches!(token.as_str(), "http" | "HttpHandler" | "HttpRequest"));
        let mut unit = RawUnit {
            reach: Reach {
                scope: None,
                package: None,
                module: module.is_some(),
                internal,
            },
            uses_http,
            namespace,
            module,
            internal_module: false,
            file_modules,
            classes,
            interfaces,
            actors,
            functions,
            enums,
            errors,
            targets: std::mem::take(&mut self.targets),
            stores: std::mem::take(&mut self.stores),
            sorts: sort::sorts(&self.tokens),
            aliases,
            consts,
            imports: HashMap::new(),
            named: namespace::Named::default(),
            reexports,
            facade: false,
            pairs: self.pair_use(),
            calls_members: self.calls_members(),
            calls_futures: self.calls_futures(),
            built_in: false,
            members_of: None,
            words: std::mem::take(&mut self.words),
            provider: None,
            library: None,
        };
        unit.apply(&exports)?;
        extension::check_names(&unit.functions)?;
        // A file holding one module and nothing else is that module's library.
        if allow_library
            && unit.file_modules.len() == 1
            && unit.classes.is_empty()
            && unit.errors.is_empty()
            && unit.aliases.is_empty()
            && unit.consts.is_empty()
            && unit.enums.is_empty()
            && unit.interfaces.is_empty()
            && unit.actors.is_empty()
            && unit.functions.is_empty()
            && unit.reexports.is_empty()
        {
            let mut library = unit.file_modules.remove(0);
            library.namespace = unit.namespace;
            library.words = unit.words;
            return Ok(library);
        }
        Ok(unit)
    }
}

#[derive(Default)]
struct ModuleGraph {
    units: Vec<RawUnit>,
    paths: HashMap<PathBuf, usize>,
    libraries: HashMap<String, usize>,
    /// The modules of files that hold more than one module.
    modules: HashMap<(PathBuf, String), usize>,
    dotted: namespace::DottedModules,
    /// Files that an import binds as a whole.
    bound: HashSet<usize>,
    /// Numbers the functions of imported files too, for the index.
    cover: Option<coverage::Plan>,
}
impl ModuleGraph {
    /// Adds the program's file and the modules declared in it.
    fn add_root(&mut self, mut root: RawUnit) -> Result<usize, String> {
        for module in std::mem::take(&mut root.file_modules) {
            self.add_file_module(&mut root, module)?;
        }
        self.units.push(root);
        Ok(self.units.len() - 1)
    }
    fn imported(&mut self, unit: &LinkedUnit) -> Result<usize, String> {
        if unit.compiler_owned {
            if let Some(index) = self.libraries.get(&unit.exported_name).copied() {
                return Ok(index);
            }
            let mut parsed = Parser::new(&unit.source, &unit.imports)?.unit(true, false)?;
            parsed.provider = match unit.exported_name.as_str() {
                // Only tests of the proxy client alone give it without the library file.
                "http" => Some(cli::Provider::HttpClient),
                "sqlite" => Some(cli::Provider::Sqlite),
                "rx" => Some(cli::Provider::Rx),
                "flow" => Some(cli::Provider::Flow),
                _ => None,
            };
            parsed.library = Some(format!("compiler/{}", unit.exported_name));
            Self::validate_export(&parsed, (false, None), unit)?;
            self.bind_imports(&mut parsed, &unit.imports)?;
            let index = self.units.len();
            self.units.push(parsed);
            self.libraries.insert(unit.exported_name.clone(), index);
            return Ok(index);
        }
        let path = unit
            .source_identity
            .as_ref()
            .ok_or_else(|| error("missing resolved source identity"))?;
        let module = (path.clone(), unit.exported_name.clone());
        if let Some(file) = self.paths.get(path).copied() {
            let found = self.modules.get(&module).copied();
            let exported = found.map(|index| &self.units[index]);
            let parsed = &self.units[file];
            if let Some(module) = parsed.forwarded_module(unit)? {
                return Ok(module);
            }
            let modules = self.modules.keys().any(|(other, _)| other == path);
            let modules = modules || parsed.module.is_some();
            Self::validate_export(parsed, (modules, exported), unit)?;
            return Ok(found
                .filter(|_| unit.kind == LinkedImportKind::Module)
                .unwrap_or(file));
        }
        let mut parsed = {
            let shared = self.dotted.seen_from(unit.scope.as_deref());
            let mut parser = Parser::with_modules(&unit.source, &unit.imports, shared)?;
            parser.cover_file(&mut self.cover, path, &unit.source)?;
            let parsed = parser.unit_body(false, true)?;
            parser.need("<eof>")?;
            self.cover = parser.cover.take().or(self.cover.take());
            parsed
        };
        let mut modules = parsed.file_modules.iter();
        let exported = modules.find(|inner| inner.is_module(&module.1));
        let modules = parsed.module.is_some() || !parsed.file_modules.is_empty();
        let forwards = parsed.forwards_module(unit);
        if !forwards {
            Self::validate_export(&parsed, (modules, exported), unit)?;
        }
        self.bind_imports(&mut parsed, &unit.imports)?;
        parsed.reach.scope.clone_from(&unit.scope);
        parsed.reach.package.clone_from(&unit.package);
        // A file of a package always has an absolute path.
        parsed.library = (!path.is_absolute()).then(|| path.display().to_string());
        parsed.provider = match parsed.library.as_deref() {
            Some("atto.std/fs") => Some(cli::Provider::Fs),
            Some("atto.std/http") => Some(cli::Provider::HttpClient),
            Some("atto.std/stream") => Some(cli::Provider::Stream),
            _ => parsed.provider,
        };
        for mut inner in std::mem::take(&mut parsed.file_modules) {
            inner.namespace.clone_from(&parsed.namespace);
            let Some((name, _)) = inner.module.clone() else {
                continue;
            };
            let index = self.add_file_module(&mut parsed, inner)?;
            self.modules.insert((path.clone(), name), index);
        }
        let index = self.units.len();
        self.units.push(parsed);
        self.paths.insert(path.clone(), index);
        if let Some(module) = self.units[index].forwarded_module(unit)? {
            return Ok(module);
        }
        Ok(self
            .modules
            .get(&module)
            .copied()
            .filter(|_| unit.kind == LinkedImportKind::Module)
            .unwrap_or(index))
    }
    /// Adds a module declared in `file`. It sees the file's imports and the
    /// modules written before it.
    fn add_file_module(
        &mut self,
        file: &mut RawUnit,
        mut module: RawUnit,
    ) -> Result<usize, String> {
        module.imports = file.imports.clone();
        module.named = file.named.clone();
        module.reach.scope.clone_from(&file.reach.scope);
        module.reach.package.clone_from(&file.reach.package);
        module.library.clone_from(&file.library);
        module.provider = file.provider;
        let index = self.units.len();
        if let Some((name, _)) = &module.module
            && file.imports.insert(name.clone(), index).is_some()
        {
            return Err(error("duplicate module binding"));
        }
        self.units.push(module);
        Ok(index)
    }
    /// A namespace import binds one file, so no other imported file may add to
    /// that namespace (atto-spec package-sources-and-authority-v1). Files of the
    /// program's own namespace, and files loaded for theirs, share one scope. An
    /// import of one declaration binds no namespace.
    fn check_whole_namespaces(&self, root: usize) -> Result<(), String> {
        for (index, unit) in self.units.iter().enumerate() {
            let own =
                unit.reach.scope.is_some() && unit.reach.scope == self.units[root].reach.scope;
            if index == root || unit.module.is_some() || own || !self.bound.contains(&index) {
                continue;
            }
            if let Some(name) = &unit.namespace
                && self.units.iter().enumerate().any(|(other, unit)| {
                    other != index
                        && (other == root || self.bound.contains(&other))
                        && unit.namespace.as_ref() == Some(name)
                })
            {
                return Err(error(format!(
                    "E_NAMESPACE_PARTIAL: more than one file adds to namespace {name}"
                )));
            }
        }
        Ok(())
    }
    /// Files of one namespace cannot declare the same name, except for
    /// `internal` names of different files and functions whose parameters differ.
    fn check_shared_names(&self) -> Result<(), String> {
        let mut seen: HashMap<(&str, String), (usize, bool)> = HashMap::new();
        for (index, unit) in self.units.iter().enumerate() {
            let Some(scope) = unit.reach.scope.as_deref() else {
                continue;
            };
            if let Some((name, _)) = &unit.module {
                let internal = unit.internal_module;
                let key = (scope, name.clone());
                let (first, first_internal) = *seen.entry(key).or_insert((index, internal));
                if self.file(first) != self.file(index) && !(internal && first_internal) {
                    return Err(self.duplicate_name(name, first, index));
                }
                continue;
            }
            let classes = unit.classes.iter().map(|class| class.name.as_str());
            let interfaces = unit
                .interfaces
                .iter()
                .map(|interface| interface.name.as_str());
            let enums = unit.enums.iter().map(|declared| declared.export().0);
            let actors = unit.actors.iter().map(|actor| actor.name.as_str());
            let errors = unit.errors.iter().map(errors::RawError::name);
            let aliases = unit.aliases.iter().map(|(name, _, _)| name.as_str());
            let consts = unit.consts.iter().map(|item| item.name.as_str());
            let types = classes
                .chain(interfaces)
                .chain(enums)
                .chain(actors)
                .chain(errors)
                .chain(aliases)
                .chain(consts);
            // An extension belongs to its file, so another file may use its name.
            let functions = unit.functions.iter();
            let functions = functions.filter(|f| extension::written(&f.name) == f.name);
            let functions = functions.map(|function| {
                let types: Vec<_> = function.params.iter().map(|formal| &formal.ty).collect();
                (
                    function.name.as_str(),
                    format!("{}{types:?}", function.name),
                )
            });
            for (name, key) in types.map(|name| (name, name.to_owned())).chain(functions) {
                let internal = unit.reach.internal.contains(name);
                let (first, first_internal) =
                    *seen.entry((scope, key)).or_insert((index, internal));
                if first != index
                    && !(internal && first_internal)
                    && (self.units[first].module.is_none() || self.file(first) != self.file(index))
                {
                    return Err(self.duplicate_name(name, first, index));
                }
            }
        }
        Ok(())
    }
    fn duplicate_name(&self, name: &str, first: usize, second: usize) -> String {
        error(format!(
            "E_DUPLICATE_NAME: {name} is declared in two files of one namespace: {} and {}",
            self.file(first),
            self.file(second)
        ))
    }
    fn file(&self, unit: usize) -> String {
        let files = self.paths.iter().map(|(path, index)| (path, *index));
        let modules = self.modules.iter().map(|((path, _), index)| (path, *index));
        let path = files.chain(modules).find(|(_, index)| *index == unit);
        path.map_or("the program's file".into(), |(path, _)| {
            path.display().to_string()
        })
    }
    /// Checks an import of a file: whether it holds modules, and the one of
    /// that name if it holds several.
    fn validate_export(
        parsed: &RawUnit,
        (modules, module): (bool, Option<&RawUnit>),
        unit: &LinkedUnit,
    ) -> Result<(), String> {
        // A file loaded for its namespace is not bound to a name.
        if unit.local_name.starts_with('$') {
            return Ok(());
        }
        if unit.kind != LinkedImportKind::Module {
            if unit.kind != LinkedImportKind::Namespace {
                return match unit.expected_namespace.as_deref() {
                    Some(expected) => Self::check_namespace(parsed, expected),
                    None => Ok(()),
                };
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
        if !modules && !unit.compiler_owned {
            return Err(error(
                "the file declares no module; import a file without one as a namespace",
            ));
        }
        // A file path never leaves its package, so only an import from another
        // package, which has an expected namespace, needs the module to be `pub`.
        let needs_public = unit.expected_namespace.is_some() && !unit.compiler_owned;
        if module
            .unwrap_or(parsed)
            .module
            .as_ref()
            .is_none_or(|(name, public)| name != &unit.exported_name || (!public && needs_public))
        {
            return Err(error("module is missing or private"));
        }
        match unit.expected_namespace.as_deref() {
            Some(expected) => Self::check_namespace(parsed, expected),
            None => Ok(()),
        }
    }
    fn check_namespace(parsed: &RawUnit, expected: &str) -> Result<(), String> {
        let expected = (expected != crate::frontend::DEFAULT_NAMESPACE).then_some(expected);
        if parsed.namespace.as_deref() != expected {
            return Err(error("package namespace mismatch"));
        }
        Ok(())
    }
    /// Loads the files that `user` imports and binds the local names.
    fn bind_imports(&mut self, user: &mut RawUnit, imports: &[LinkedUnit]) -> Result<(), String> {
        let words = std::mem::take(&mut user.words);
        for unit in imports {
            if unit.kind == LinkedImportKind::Namespace && unit.package_namespace() {
                let files = unit.imports.iter().map(|file| self.imported(file));
                let files = files.collect::<Result<Vec<_>, _>>()?;
                self.bind_namespace(user, unit, &files, &words)?;
                continue;
            }
            let index = self.imported(unit)?;
            let local = unit.local_name.clone();
            if let Some(line) = local.strip_prefix("$export") {
                let line = line.parse().map_err(|_| error("invalid re-export"))?;
                user.bind_reexport(line, &self.units[index], index)?;
                continue;
            }
            if let Some(path) = &unit.source_identity {
                user.named.files.extend(self.paths.get(path));
            }
            if matches!(
                unit.kind,
                LinkedImportKind::Function | LinkedImportKind::Type(_)
            ) {
                namespace::import_one(user, &self.units[index], index, unit)?;
                continue;
            }
            // No import can spell the name of a file loaded for its namespace.
            if !local.starts_with('$') {
                self.bound.insert(index);
                if unit.kind == LinkedImportKind::Namespace && self.needs_facade(index) {
                    self.bind_namespace(user, unit, &[index], &words)?;
                    continue;
                }
            }
            if user.imports.insert(local, index).is_some() {
                return Err(error("duplicate module binding"));
            }
        }
        user.check_reexports()?;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Ty {
    Int,
    /// IEEE 754 binary64, kept as its 64 bits wherever an int could be.
    Double,
    Bool,
    Text,
    Bytes,
    NioListener,
    NioConnection,
    NioReader,
    NioWriter,
    NioPair,
    NioFuture(NioOp),
    /// A thread that has not been run, by its result type.
    Thread(usize),
    ThreadHandle(usize),
    Void,
    Class(usize),
    /// A borrowed row of an `InvertedArray`; never a stored type.
    Row(usize),
    Interface(usize),
    Function(usize),
    /// A `Sendable<fnc(A) -> R>`, which several tasks may hold: an immutable record.
    Worker(usize),
    Shared(usize),
    Array(usize),
    Product(usize),
    /// A tuple with a part that has an owner, which is then the tuple.
    OwningProduct(usize),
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
    /// A class that extends Error. Its value is the error record.
    ErrorClass(usize),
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
    /// An enum with a field that has an owner, such as an object, an array or the
    /// enum itself. It owns its fields, so it has one owner too.
    Owning(usize),
    /// The `as r` view of one matched variant.
    EnumCase(usize, usize),
    /// A reserved actor that has not been spawned.
    Slot(usize),
}
/// A type named by one word that no declaration can replace.
fn primitive_type(name: &str) -> Option<Ty> {
    Some(match name {
        "int" => Ty::Int,
        "double" | "f64" => Ty::Double,
        "bool" | "boolean" => Ty::Bool,
        "String" | "string" => Ty::Text,
        "void" => Ty::Void,
        "Bytes" => Ty::Bytes,
        "NioListener" => Ty::NioListener,
        "NioConnection" => Ty::NioConnection,
        "NioReader" => Ty::NioReader,
        "NioWriter" => Ty::NioWriter,
        "HttpExchange" => Ty::HttpExchange,
        "HttpHandler" => Ty::HttpHandler,
        "HttpServer" => Ty::HttpServer,
        "HttpRequest" => Ty::HttpRequest,
        "HttpResponse" => Ty::HttpResponse,
        "Error" => Ty::Error,
        "IoError" => Ty::IoError,
        "RequestError" => Ty::RequestError,
        "ReplyError" => Ty::ReplyError,
        "SelectCase" => Ty::SelectCase,
        "SelectPlan" => Ty::SelectPlan,
        "SelectResult" => Ty::SelectResult,
        _ => return None,
    })
}
/// The schemas of `Result` types start here, those of `Option` types below.
pub(crate) const RESULT_SCHEMAS: i64 = 1 << 21;
pub(crate) const ERROR_SCHEMA: i64 = 1 << 25;

impl Ty {
    pub(crate) fn persistent_array_element(self) -> bool {
        matches!(
            self,
            Self::Int | Self::Double | Self::Bool | Self::Enum(_) | Self::Bytes | Self::Channel(_)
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
                | Self::Thread(_)
                | Self::ThreadHandle(_)
                | Self::Class(_)
                | Self::Row(_)
                | Self::Interface(_)
                | Self::Function(_)
                | Self::Shared(_)
                | Self::Array(_)
                | Self::Option(_)
                | Self::Result(_)
                | Self::Owning(_)
                | Self::OwningProduct(_)
                | Self::Slot(_)
                | Self::Future(_)
                | Self::HttpExchange
                | Self::HttpHandler
                | Self::HttpServer
                | Self::HttpResponse
                | Self::HttpClientResponse
                | Self::HttpClientBody
                | Self::Error
                | Self::ErrorClass(_)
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
    /// Whether `await` has something to wait for.
    fn awaited(self) -> bool {
        matches!(
            self,
            Self::Future(_)
                | Self::NioFuture(_)
                | Self::SpawnFuture(_)
                | Self::RequestFuture(_)
                | Self::RequestFutureV2(_)
                | Self::DoneFuture
                | Self::TaskFuture(_)
                | Self::TaskReady(_)
                | Self::CallFuture(_)
                | Self::StreamFuture(_)
                | Self::StreamCloseFuture
                | Self::StreamSinkFuture
                | Self::PipeDoneFuture(_)
                | Self::PipeEmitFuture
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
    /// The nearest `double` to an `int`.
    ToDouble,
    NegateDouble,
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
    BitOr,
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
    Double(DoubleOp),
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
    TextContains(Box<Value>, Box<Value>),
    /// The parts of a String between a separator, as a new Array<String>.
    TextSplit(Box<Value>, Box<Value>),
    ArrayNew(Vec<Value>),
    Product(i64, Vec<Value>),
    ProductIndex(i64, usize, Box<Value>, Box<Value>),
    /// Where the elements of a scalar array are: an address for `Viewed`.
    ArrayView(Box<Value>),
    /// An array operand named by the local that holds its view.
    Viewed(usize),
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
    InterfaceCast(Box<Value>),
    /// The class and function of each implementation, the receiver, arguments.
    /// A call of a function value has its environments in place of classes.
    InterfaceCall(Targets, Box<Value>, Vec<Value>),
    /// Writes a value: whether to stderr, and whether to end the line.
    Print(Ty, bool, bool, Box<Value>),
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
    /// Starts a kept call: the future, a local for it, and for each function it
    /// may hold the schema, the function and the arguments, read from that local.
    HeldAwait(Box<Value>, usize, Vec<(i64, usize, Vec<Value>)>),
    TrapAwait(i64, Box<Value>),
    /// `trap!` over an expression that cannot suspend. The flag marks an
    /// operand that already is a Result and keeps its single layer.
    TrapCall(i64, bool, Box<Value>),
    /// Joins the two layers of a trapped Option or Result into the Result
    /// that `trap!` yields.
    TrapFlat(TrapLayers, Box<Value>),
    StreamSink(Box<Value>, Vec<StreamStage>, usize, i64, bool, i64, i64),
    PipeOpen(Box<Value>, Vec<Value>, Vec<i64>, i64),
    HttpServe(usize, Box<Value>, Box<Value>, Box<Value>),
    Await(Ty, Box<Value>),
    StateGuard(Vec<Instruction>, Box<Value>),
    ActorInline(Vec<Instruction>, Box<Value>),
    /// Straight-line bindings, then a value. Suspends only as the operand of a
    /// `trap!` that the scheduler runs.
    Block(Vec<Instruction>, Box<Value>),
    ArrayPop(i64, Box<Value>),
    /// A store and a row index. Only the checker holds one.
    Row(Box<Value>, Box<Value>),
}
/// The record schemas around a trapped value: the Result to build, the
/// Result that holds the operand's value, and the operand's own sum type.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct TrapLayers {
    pub(crate) target: i64,
    pub(crate) wrapped: i64,
    pub(crate) inner: i64,
    pub(crate) option: bool,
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
    /// Class, field, type, object, new value, and whether the old value has
    /// already been moved out (otherwise the store retires it).
    SetField(usize, usize, Ty, Value, Value, bool),
    /// Frees the array of a local that is about to be set.
    DropArray(Value),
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
    /// The operand of the last two is an owned Error record.
    Panic(Value),
    Throw(Value),
    Raise(Value),
    Try(Vec<Instruction>, usize, Vec<Instruction>),
    /// Statements, then the locals that keep the pending exit and its value
    /// while the cleanup runs, then the cleanup and whether it is a `finally`.
    Protect(Vec<Instruction>, usize, usize, Vec<Instruction>, bool),
    Return(Option<Value>),
    If(Value, Vec<Instruction>, Vec<Instruction>),
    Eval(Value),
    /// Counts one coverage site.
    Cover(u32),
}
pub(crate) fn loop_can_exit(body: &[Instruction]) -> bool {
    body.iter().any(|instruction| match instruction {
        Instruction::Break => true,
        Instruction::If(_, yes, no) | Instruction::Try(yes, _, no) => {
            loop_can_exit(yes) || loop_can_exit(no)
        }
        Instruction::Protect(body, _, _, _, _) => loop_can_exit(body),
        _ => false,
    })
}
pub(crate) struct Function {
    pub(crate) routine: bool,
    pub(crate) suspends: bool,
    /// It starts tasks itself, or gets one from a call, so it has a scope.
    pub(crate) spawns_tasks: bool,
    /// Its result is a task, which its caller takes over.
    pub(crate) gives_task: bool,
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
    /// Which of the captures are channels that bring one value to this task and that
    /// nobody else uses, one bit each.
    pub(crate) handed: u64,
    pub(crate) layout: Option<ActorValueLayout>,
}
/// Which types can never hold an array, at any depth. A type that is not listed
/// may hold one.
#[derive(Default, PartialEq)]
pub(crate) struct ArrayFreeTypes {
    /// Per class, whether each field is free of arrays.
    classes: Vec<Vec<bool>>,
    options: Vec<bool>,
    results: Vec<bool>,
    enums: Vec<bool>,
}
impl ArrayFreeTypes {
    pub(crate) fn ty(&self, ty: Ty) -> bool {
        match ty {
            Ty::Int | Ty::Double | Ty::Bool | Ty::Text | Ty::Void | Ty::Enum(_) => true,
            // The fields of an error are an int, a bool or a String.
            Ty::Error | Ty::ErrorClass(_) => true,
            // Numbers: which actor, and what became of a send or a request.
            Ty::ActorRef(_) | Ty::SendAck | Ty::SendError | Ty::RequestError => true,
            Ty::Class(class) => self.class(class),
            Ty::Option(index) => self.options.get(index).is_some_and(|free| *free),
            Ty::Result(index) => self.results.get(index).is_some_and(|free| *free),
            Ty::Data(id) | Ty::Owning(id) => self.enums.get(id).is_some_and(|free| *free),
            _ => false,
        }
    }
    pub(crate) fn class(&self, class: usize) -> bool {
        self.classes
            .get(class)
            .is_some_and(|fields| fields.iter().all(|free| *free))
    }
    pub(crate) fn field(&self, class: usize, field: usize) -> bool {
        self.classes
            .get(class)
            .and_then(|fields| fields.get(field))
            .is_some_and(|free| *free)
    }
}
/// A class whose fields are numbers, text and arrays of numbers, so that a loop can build an
/// object of it again after it freed its round.
#[derive(Clone, Copy)]
pub(crate) struct PlainClass {
    pub(crate) fields: usize,
    /// The fields that hold text, those that own an array, and those that may change.
    pub(crate) text: u64,
    pub(crate) arrays: u64,
    pub(crate) writable: u64,
}
pub(crate) struct Program {
    /// Per class, its fields if they are that simple.
    pub(crate) plain_classes: Vec<Option<PlainClass>>,
    /// The types of the locals, by statement. Empty in an ordinary build.
    local_types: names::LocalTypes,
    builtin_calls: names::BuiltinCalls,
    function_values: names::FunctionValues,
    other_constants: HashSet<String>,
    pub(crate) functions: Vec<Function>,
    pub(crate) array_free: ArrayFreeTypes,
    pub(crate) entry: usize,
    pub(crate) uses_text: bool,
    pub(crate) uses_arrays: bool,
    pub(crate) uses_stdout: bool,
    pub(crate) uses_process: bool,
    pub(crate) root_suspends: bool,
    pub(crate) uses_http: bool,
    pub(crate) uses_cli: bool,
    pub(crate) uses_channel_probe: bool,
    /// Whether `nb` starts a channel operation somewhere.
    pub(crate) starts_channels: bool,
    pub(crate) uses_futures: bool,
    /// Whether a task is stored in another value.
    pub(crate) keeps_tasks: bool,
    pub(crate) uses_nio: bool,
    pub(crate) uses_files: bool,
    /// Something in it gets web pages. Only a host of tenants needs to know.
    #[allow(dead_code)]
    pub(crate) uses_http_get: bool,
    pub(crate) uses_durable_calls: bool,
    pub(crate) uses_env: bool,
    pub(crate) uses_cleanup: bool,
    pub(crate) uses_pop: bool,
    pub(crate) uses_codepoints: bool,
    pub(crate) uses_double_text: bool,
    pub(crate) uses_split: bool,
    /// An interface call has to choose between implementations.
    pub(crate) uses_dispatch: bool,
    pub(crate) uses_array_set: bool,
    pub(crate) uses_array_view: bool,
    pub(crate) actors: Vec<ActorSignature>,
    pub(crate) tasks: Vec<TaskSignature>,
    pub(crate) channels: Vec<ActorValueLayout>,
    pub(crate) threads: Vec<ThreadEntry>,
    pub(crate) serve_callbacks: Vec<usize>,
    pub(crate) mail_actors: Vec<MailActorProgram>,
    /// The actors another host could run, in source order.
    #[allow(dead_code)]
    pub(crate) actor_interfaces: Vec<ActorInterface>,
    #[allow(dead_code)]
    pub(crate) widths: Widths,
    /// The same for code that looks into errors.
    #[allow(dead_code)]
    pub(crate) widths_with_errors: Widths,
    /// For each function and then each task that suspends, how each local is laid
    /// out. `None` if another host cannot put its values away and read them back.
    #[allow(dead_code)]
    pub(crate) local_layouts: Vec<Vec<Option<ActorValueLayout>>>,
    /// For each error class the fields that follow the message, in the same way. The
    /// upper half of an error's code word, without `ERROR_HAS_FIELDS`, is the number of
    /// its class from 1, or 0 for a plain `Error`.
    #[allow(dead_code)]
    pub(crate) error_layouts: Vec<Option<Vec<ActorValueLayout>>>,
    /// The code word and name of each error class, to report an uncaught one.
    pub(crate) errors: Vec<(i64, String)>,
}
struct TypedValue {
    ty: Ty,
    access: Access,
    value: Value,
    root: Option<usize>,
    place: Option<usize>,
    writable: bool,
    /// A part of an object that nothing owns by name, such as `f().due`. It may be
    /// read on, but not lent.
    temporary: bool,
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
            temporary: false,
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
            temporary: false,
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
            temporary: false,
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
            if matches!(self.ty, Ty::Row(_)) {
                return Err(error(inverted::ESCAPE));
            }
            if (self.ty, expected) == (Ty::Double, Ty::Int) {
                return Err(error(double::NO_INT));
            }
            if task_as_future(self.ty, expected) && self.access == Access::Own {
                return Ok(self.value);
            }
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
    public: Visibility,
    mutable: bool,
    writable_ref: bool,
    init: Option<Expr>,
}
struct Interface {
    public: Visibility,
    /// Every interface this one extends, directly or not.
    ancestors: Vec<usize>,
    methods: HashMap<(String, usize), InterfaceMethod>,
}
#[derive(Clone)]
struct InterfaceMethod {
    suspends: bool,
    receiver_mut: bool,
    params: Vec<Formal>,
    result: Ty,
}
impl InterfaceMethod {
    /// Parameter names are not part of the contract.
    fn same_contract(&self, other: &Self) -> bool {
        self.suspends == other.suspends
            && self.receiver_mut == other.receiver_mut
            && self.result == other.result
            && self
                .params
                .iter()
                .zip(&other.params)
                .all(|(a, b)| a.ty == b.ty && a.loan == b.loan)
    }
}
struct Class {
    name: String,
    unit: usize,
    public: Visibility,
    value_type: bool,
    inverted: bool,
    /// The class behind `InvertedArray` of this one.
    store: Option<usize>,
    /// The class whose rows this one stores.
    rows: Option<usize>,
    fields: Vec<Field>,
}
#[derive(Clone)]
struct Formal {
    name: String,
    ty: Ty,
    /// What a call has to provide. `Take` for a `transfer` parameter means that
    /// the body keeps the value, so a loan is not enough.
    loan: Loan,
    /// The loan as written, before the body is read.
    declared: Loan,
    /// Written `mut` or `rebind`: the call may pass ownership with `take!`.
    transfer: bool,
    rebind: bool,
}
impl Formal {
    /// The loan this argument is checked against. An owned argument moves into
    /// a parameter that accepts ownership, also when its body only borrows.
    fn loan_for(&self, arg: &Expr) -> Loan {
        let arg = match arg {
            Expr::NamedArg(_, value) => value.as_ref(),
            other => other,
        };
        let owned = match arg {
            Expr::Prefix(op, _) => op == "take!",
            Expr::New(..) => true,
            // A struct literal. An enum value is written the same way.
            Expr::Variant(..) => matches!(self.ty, Ty::Class(_)),
            _ => false,
        };
        if self.transfer && owned {
            Loan::Take
        } else {
            self.loan
        }
    }
    fn flavor(&self) -> BindingFlavor {
        match (
            self.rebind,
            matches!(self.declared, Loan::BorrowMut | Loan::Take),
        ) {
            (true, true) => BindingFlavor::RebindMut,
            (true, false) => BindingFlavor::Rebind,
            (false, true) => BindingFlavor::MutableValue,
            (false, false) => BindingFlavor::Read,
        }
    }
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
    /// Made from a generic declaration, where `take!` also applies to scalars.
    copy: bool,
    /// A method of a copied generic class. Its body is checked only when it is
    /// called, so `Box<Point>` may have a method that only works for `int`.
    checked_on_call: bool,
    name: String,
    unit: usize,
    owner: Option<usize>,
    constructor: Option<usize>,
    public: Visibility,
    routine: bool,
    suspends: bool,
    actor: Option<usize>,
    /// Only instance methods have a receiver. A static method may also take its class.
    instance_receiver: bool,
    /// `params[0]` is a receiver whose loan is still to be read off the body.
    implicit_receiver: bool,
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
    /// It implements a protocol, so only whoever started it may talk to it.
    pub(crate) converses: bool,
    pub(crate) function: usize,
    pub(crate) fields: Vec<ActorStateField>,
    pub(crate) init: Option<usize>,
    /// Whether `init` runs each time the actor starts, as a lone `on_start`
    /// does. In a general actor it always does and knows what to skip.
    #[allow(dead_code)]
    pub(crate) starts_again: bool,
    pub(crate) retire: Option<usize>,
    retire_effects: (bool, bool),
    receive_effects: (bool, bool),
    init_effects: (bool, bool),
    members: Vec<(RawFunction, (bool, bool))>,
}
impl Signature {
    fn never_called(&self) -> Function {
        Function {
            routine: self.routine,
            suspends: self.suspends,
            spawns_tasks: false,
            gives_task: false,
            actor: None,
            result: self.result,
            parameters: self.params.len(),
            locals: self.params.len(),
            local_types: self.params.iter().map(|formal| formal.ty).collect(),
            body: vec![Instruction::Panic(Value::Int(0))],
        }
    }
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
const TAKES_OWNER: &str = "E_BORROW: take requires an owner without any active loans";
/// A record behind a value whose type does not name its class: a function value or a kept call.
struct Record {
    of: Ty,
    class: usize,
    fields: Vec<Ty>,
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
    /// The extensions that each file declares or imports by name.
    extensions: extension::Active,
    generic_borrows: HashMap<(usize, String, usize), GenericBorrowDispatch>,
    /// Instance method lookup selects a family before resolving its arity.
    method_families: HashSet<(usize, String)>,
    method_names: HashMap<(usize, String, usize), usize>,
    /// Methods of copied classes that checked code calls.
    called_copies: RefCell<BTreeSet<usize>>,
    static_names: HashMap<(usize, String, usize), usize>,
    constructors: HashMap<usize, usize>,
    class_only_constructors: HashSet<usize>,
    /// The element of each `Array<T>` and `List<T>`; `lists` says which are lists.
    array_types: RefCell<Vec<Ty>>,
    lists: RefCell<BTreeSet<usize>>,
    /// Whether the function that is checked at the moment has a lambda.
    makes_lambda: Cell<bool>,
    product_types: RefCell<Vec<Vec<Ty>>>,
    option_types: RefCell<Vec<Ty>>,
    function_types: RefCell<Vec<function::FunctionType>>,
    /// Known once all code is checked.
    records: RefCell<Vec<Record>>,
    /// Empty unless the index asks.
    local_types: RefCell<names::LocalTypes>,
    /// What the user is told about a program that is accepted.
    warnings: RefCell<BTreeSet<String>>,
    builtin_calls: RefCell<names::BuiltinCalls>,
    function_values: RefCell<names::FunctionValues>,
    /// The constants that are used, as they are written.
    constants: HashSet<String>,
    result_types: RefCell<Vec<(Ty, Ty)>>,
    future_types: RefCell<Vec<Ty>>,
    union_types: RefCell<Vec<Vec<Ty>>>,
    channel_types: RefCell<Vec<Ty>>,
    thread_entries: RefCell<Vec<ThreadEntry>>,
    /// Some actor has an array of text in its state.
    text_in_state: Cell<bool>,
    actors: Vec<ActorSignature>,
    actor_names: HashMap<(usize, String), usize>,
    mail_actors: HashSet<usize>,
    unary_requests: HashMap<usize, Ty>,
    enums: Vec<enums::Enum>,
    enum_names: HashMap<(usize, String), usize>,
    /// Names that a module sees in its namespace and does not pass on. The
    /// number is the parameter count of a function.
    lent: HashSet<(usize, String, Option<usize>)>,
    errors: Vec<errors::ErrorClass>,
    error_names: HashMap<(usize, String), usize>,
    targets: targets::TargetTypes,
    variants: inverted::Variants,
    templates: inference::Templates,
    /// Type arguments found in this pass for calls that leave them out.
    found: Rc<RefCell<inference::Answers>>,
}
impl Declarations {
    /// Every place that resolves a method to run must report it here.
    fn uses_method(&self, index: usize) {
        if self.functions[index].checked_on_call {
            self.called_copies.borrow_mut().insert(index);
        }
    }
    fn array_type(&self, element: Ty) -> Ty {
        self.sequence_type(element, false)
    }
    /// `List<T>` has the same memory as `Array<T>`, but it is a type of its own:
    /// neither is converted to the other (atto-spec, inline-collection-literals-v1).
    fn sequence_type(&self, element: Ty, list: bool) -> Ty {
        let mut types = self.array_types.borrow_mut();
        let mut lists = self.lists.borrow_mut();
        let known = (0..types.len())
            .find(|index| types[*index] == element && lists.contains(index) == list);
        Ty::Array(known.unwrap_or_else(|| {
            types.push(element);
            if list {
                lists.insert(types.len() - 1);
            }
            types.len() - 1
        }))
    }
    fn is_list(&self, ty: Ty) -> bool {
        matches!(ty, Ty::Array(id) if self.lists.borrow().contains(&id))
    }
    fn plain_class(&self, class: &Class) -> Option<PlainClass> {
        if class.inverted || class.store.is_some() || class.rows.is_some() {
            return None;
        }
        let mut plain = PlainClass {
            fields: class.fields.len(),
            text: 0,
            arrays: 0,
            writable: 0,
        };
        for (index, field) in class.fields.iter().enumerate() {
            match field.ty {
                Ty::Int | Ty::Double | Ty::Bool | Ty::Enum(_) | Ty::ActorRef(_) => {}
                Ty::Text => plain.text |= 1 << index,
                Ty::Array(id)
                    if matches!(
                        self.array_element(id),
                        Ty::Int | Ty::Double | Ty::Bool | Ty::Enum(_)
                    ) =>
                {
                    plain.arrays |= 1 << index;
                }
                _ => return None,
            }
            if field.mutable {
                plain.writable |= 1 << index;
            }
        }
        Some(plain)
    }
    fn flat_shape(&self, ty: Ty) -> Option<FlatShape> {
        let Ty::Class(class) = ty else {
            return None;
        };
        let fields = &self.classes[class].fields;
        if fields
            .iter()
            .any(|f| f.mutable || !matches!(f.ty, Ty::Int | Ty::Double | Ty::Bool | Ty::Text))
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
    fn array_free_types(&self) -> ArrayFreeTypes {
        let options = self.option_types.borrow();
        let results = self.result_types.borrow();
        // Start with everything free, then remove what reaches another type.
        // This way a class that only holds itself stays free.
        let mut free = ArrayFreeTypes {
            classes: self
                .classes
                .iter()
                .map(|class| vec![true; class.fields.len()])
                .collect(),
            options: vec![true; options.len()],
            results: vec![true; results.len()],
            enums: vec![true; self.enums.len()],
        };
        loop {
            let next = ArrayFreeTypes {
                classes: self
                    .classes
                    .iter()
                    .map(|class| class.fields.iter().map(|field| free.ty(field.ty)).collect())
                    .collect(),
                options: options.iter().map(|ty| free.ty(*ty)).collect(),
                results: results
                    .iter()
                    .map(|(ok, failure)| free.ty(*ok) && free.ty(*failure))
                    .collect(),
                enums: (0..self.enums.len())
                    .map(|id| self.enum_fields(id).all(|field| free.ty(field)))
                    .collect(),
            };
            if next == free {
                return free;
            }
            free = next;
        }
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
    /// A tuple is a plain value, unless a part of it has an owner.
    fn product_type(&self, parts: Vec<Ty>) -> Ty {
        let owns = parts.iter().any(|ty| ty.owner());
        let mut types = self.product_types.borrow_mut();
        let index = types
            .iter()
            .position(|existing| *existing == parts)
            .unwrap_or_else(|| {
                types.push(parts);
                types.len() - 1
            });
        if owns {
            Ty::OwningProduct(index)
        } else {
            Ty::Product(index)
        }
    }
    fn product_schema(index: usize) -> i64 {
        (1 << 24) + index as i64
    }
    /// Whether this is the outcome of a `try writech` that may give an owned value
    /// back. Only such an outcome has to be matched (atto-spec chapter 27).
    fn holds_unsent(&self, ty: Ty) -> bool {
        let Ty::TryWrite(id) = ty else {
            return false;
        };
        let item = self.channel_types.borrow()[id];
        item.owner() && !self.copy_sum(item)
    }
    fn try_write_schema(index: usize) -> i64 {
        (1 << 22) + index as i64
    }
    fn sum_schema(ty: Ty) -> Option<i64> {
        // Distinct nominal record schema spaces, independent of class IDs.
        match ty {
            Ty::Option(index) => Some((1 << 20) + index as i64),
            Ty::Result(index) => Some(RESULT_SCHEMAS + index as i64),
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
    /// An `Option` or `Result` holding only plain values, at any depth. Its record never
    /// changes after construction, so any number of names may share it.
    fn copy_sum(&self, ty: Ty) -> bool {
        let copy = |ty: Ty| {
            matches!(
                ty,
                Ty::Int
                    | Ty::Double
                    | Ty::Bool
                    | Ty::Text
                    | Ty::Enum(_)
                    | Ty::Data(_)
                    | Ty::Worker(_)
                    | Ty::Channel(_)
                    | Ty::Product(_)
                    | Ty::ActorRef(_)
            ) || self.copy_sum(ty)
        };
        match ty {
            Ty::Option(index) => copy(self.option_types.borrow()[index]),
            Ty::Result(index) => {
                let (ok, err) = self.result_types.borrow()[index];
                copy(ok) && copy(err)
            }
            Ty::OwningProduct(index) => {
                let parts = self.product_types.borrow()[index].clone();
                parts.into_iter().all(copy)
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
    /// Whether `unit` can use `name` of `owner` although it is not `pub`.
    fn resolve_type(&self, unit: usize, ty: &TypeSyntax) -> Result<Ty, String> {
        if ty.lifetime.is_some() || ty.name.as_slice() == ["Borrow"] {
            return Err(error(
                "E_LIFETIME: Borrow is only admitted in a checked named lifetime signature",
            ));
        }
        if function::is_function(ty) {
            return self.resolve_function(unit, ty);
        }
        if let Some(store) = self.store_type(unit, ty)? {
            return Ok(store);
        }
        if let [name] = ty.name.as_slice() {
            if name == "$product" {
                let elements = ty
                    .args
                    .iter()
                    .map(|ty| self.resolve_type(unit, ty))
                    .collect::<Result<Vec<_>, _>>()?;
                return self.tuple_type(elements);
            }
            if name == "$union" {
                let mut members = Vec::new();
                for member in &ty.args {
                    let member = self.resolve_sent(unit, member)?;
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
                let payload = self.resolve_sent(unit, payload)?;
                return Ok(self.channel_type(payload));
            }
            if name == "TryWriteResult" {
                let [payload] = ty.args.as_slice() else {
                    return Err(error("TryWriteResult requires one payload type"));
                };
                let Ty::Channel(id) = self.channel_type(self.resolve_sent(unit, payload)?) else {
                    unreachable!()
                };
                return Ok(Ty::TryWrite(id));
            }
            if name == "Future" || name == "TaskFuture" {
                let [payload] = ty.args.as_slice() else {
                    return Err(error(format!("{name} requires one payload")));
                };
                let future = self.future_type(self.resolve_sent(unit, payload)?);
                return Ok(match future {
                    Ty::Future(payload) if name == "TaskFuture" => Ty::TaskFuture(payload),
                    future => future,
                });
            }
            if name == protocol::SENT_REQUEST {
                let reply = self.resolve_sent(unit, &ty.args[0])?;
                let Ty::Result(result) = self.result_type(reply, Ty::RequestError) else {
                    unreachable!("result type")
                };
                return Ok(Ty::RequestFutureV2(result));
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
                return match self.resolve_sent(unit, payload)? {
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
            if name == "Array"
                || name == "List" && !self.class_names.contains_key(&(unit, name.clone()))
            {
                let [element] = ty.args.as_slice() else {
                    return Err(error(format!("{name} requires one element type")));
                };
                let element = self.resolve_type(unit, element)?;
                if element == Ty::Void {
                    return Err(error(format!("{name} cannot contain void")));
                }
                self.check_array_element(element)?;
                return Ok(self.sequence_type(element, name == "List"));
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
                    "Ack" | "SendError"
                        if !self.class_names.contains_key(&(unit, name.clone())) =>
                    {
                        Some(if name == "Ack" {
                            Ty::SendAck
                        } else {
                            Ty::SendError
                        })
                    }
                    // The library's own class, or one that the program declares.
                    "HttpResponse" if self.class_names.contains_key(&(unit, name.clone())) => None,
                    name => primitive_type(name),
                };
                if let Some(ty) = primitive {
                    return Ok(ty);
                }
            }
        }
        if !ty.args.is_empty() {
            return Err(error(format!(
                "E_TYPE: {} is not a generic type that the compiler can build here",
                ty.name.join(".")
            )));
        }
        // A resolved type argument was checked where it was written.
        let mut unit = unit;
        let (owner, name) = match ty.name.as_slice() {
            [name] => (unit, name),
            [marker, owner, name] if marker == generics::UNIT => {
                unit = owner.parse().map_err(|_| error("type argument unit"))?;
                (unit, name)
            }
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
            match provider.ty(name) {
                Some(ty) => return Ok(ty),
                None if provider.has_source() => {}
                None => return Err(error("unknown provider type")),
            }
        }
        if let Some(class) = self.class_names.get(&(owner, name.clone())).copied() {
            if !self.admits((owner, name, None), unit, self.classes[class].public) {
                return Err(error(format!("private class {name}")));
            }
            return Ok(Ty::Class(class));
        }
        if let Some(interface) = self.interface_names.get(&(owner, name.clone())).copied() {
            if !self.admits((owner, name, None), unit, self.interfaces[interface].public) {
                return Err(error(format!("private interface {name}")));
            }
            return Ok(Ty::Interface(interface));
        }
        if let Some(ty) = self.named_error(owner, name, unit)? {
            return Ok(ty);
        }
        if let Some(ty) = self.named_enum(owner, name, unit)? {
            return Ok(ty);
        }
        Err(error(format!("unknown class or interface {name}")))
    }

    /// Adds the methods of parent interfaces, so that a call needs one lookup.
    fn inherit_interfaces(&mut self) -> Result<(), String> {
        let mut parents = vec![Vec::new(); self.interfaces.len()];
        for unit in 0..self.units.len() {
            for interface in &self.units[unit].interfaces {
                let index = self.interface_names[&(unit, interface.name.clone())];
                for parent in &interface.parents {
                    let Ty::Interface(parent) = self.resolve_type(unit, parent)? else {
                        return Err(error("extends requires an interface"));
                    };
                    if parents[index].contains(&parent) {
                        return Err(error("duplicate parent interface"));
                    }
                    parents[index].push(parent);
                }
            }
        }
        let mut done = vec![false; parents.len()];
        while let Some(index) = (0..parents.len())
            .find(|index| !done[*index] && parents[*index].iter().all(|parent| done[*parent]))
        {
            for parent in &parents[index] {
                let inherited = self.interfaces[*parent].methods.clone();
                let mut ancestors = self.interfaces[*parent].ancestors.clone();
                ancestors.push(*parent);
                let child = &mut self.interfaces[index];
                for ancestor in ancestors {
                    if !child.ancestors.contains(&ancestor) {
                        child.ancestors.push(ancestor);
                    }
                }
                for (key, method) in inherited {
                    match child.methods.get(&key) {
                        Some(own) if !own.same_contract(&method) => {
                            return Err(error(format!(
                                "interface method {} has two different signatures",
                                key.0
                            )));
                        }
                        Some(_) => {}
                        None => {
                            child.methods.insert(key, method);
                        }
                    }
                }
            }
            done[index] = true;
        }
        if done.contains(&false) {
            return Err(error("an interface cannot extend itself"));
        }
        Ok(())
    }

    /// Whether every value of `from` is also a value of `to`.
    fn is_interface(&self, from: Ty, to: usize) -> bool {
        match from {
            Ty::Class(class) => self.implements.contains(&(class, to)),
            Ty::Interface(interface) => self.interfaces[interface].ancestors.contains(&to),
            _ => false,
        }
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
                        | Ty::Double
                        | Ty::Text
                        | Ty::Product(_)
                        | Ty::Enum(_)
                        | Ty::Worker(_)
                        | Ty::Data(_) => true,
                        Ty::Void
                        | Ty::Row(_)
                        | Ty::Bytes
                        | Ty::NioListener
                        | Ty::NioConnection
                        | Ty::NioReader
                        | Ty::NioWriter
                        | Ty::NioPair
                        | Ty::NioFuture(_)
                        | Ty::Thread(_)
                        | Ty::ThreadHandle(_)
                        | Ty::Array(_)
                        | Ty::Option(_)
                        | Ty::Result(_)
                        | Ty::Owning(_)
                        | Ty::OwningProduct(_)
                        | Ty::Interface(_)
                        | Ty::Function(_)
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
                        | Ty::ErrorClass(_)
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
            .any(|field| !matches!(field.ty, Ty::Int | Ty::Double | Ty::Bool | Ty::Text))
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
                || self.files() != 1
                || self.units[unit].module.is_some()
                || function.name.starts_with('$')
                || (owner.is_none() && function.public != Visibility::Private)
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
            || function.public != Visibility::Private
            || function.routine
            || function.suspends
            || function.static_method
            || function.name == "main"
            || self.files() != 1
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
            if formal.loan != Loan::Default || formal.rebind {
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
            if function.receiver.mode == ReceiverMode::Write || !function.params.is_empty() {
                return Err(error(
                    "E_LIFETIME: elided method result requires self as sole read origin",
                ));
            }
            (Ty::Class(class), function.receiver.name.as_str())
        } else {
            let [formal] = function.params.as_slice() else {
                return Err(error(
                    "E_LIFETIME: elided field result requires exactly one input formal",
                ));
            };
            if !matches!(formal.loan, Loan::Default | Loan::Borrow) || formal.rebind {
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
            || !(target.args.is_empty() || function::is_function(target))
            || target.lifetime.is_some()
        {
            return Err(error(
                "E_LIFETIME: elided result requires one ordinary nominal read loan",
            ));
        }
        let result = self.resolve_type(unit, target)?;
        let (Ty::Class(parent_class), Ty::Class(_) | Ty::Function(_)) = (parent, result) else {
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
                    && (candidate.public == Visibility::Public || owner == Some(parent_class))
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
        self.check_receiver(unit, &function)?;
        let named_lifetime = self.named_lifetime_contract(unit, owner, &function)?;
        let mut params = Vec::new();
        let implicit_receiver = owner.is_some()
            && !function.static_method
            && function.receiver.mode == ReceiverMode::Implicit;
        if let Some(class) = owner
            && !function.static_method
        {
            let loan = if function.receiver.mode == ReceiverMode::Write {
                Loan::BorrowMut
            } else {
                Loan::Borrow
            };
            params.push(Formal {
                name: function.receiver.name,
                ty: Ty::Class(class),
                loan,
                declared: loan,
                transfer: false,
                rebind: false,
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
            if ty == Ty::Void {
                return Err(error("unsupported parameter ownership"));
            }
            self.validate_frozen_type(ty)?;
            if !names.insert(param.name.clone()) {
                return Err(error("duplicate parameter"));
            }
            let mut formal = Self::formal(param, ty, function.copy)
                .ok_or_else(|| error("unsupported parameter ownership"))?;
            // Like the receiver of a method, it is lent and never handed over.
            formal.transfer &= index > 0 || extension::written(&function.name) == function.name;
            params.push(formal);
        }
        let result = if let Some(contract) = &named_lifetime {
            contract.result.ty
        } else {
            self.resolve_type(unit, &function.result)?
        };
        self.validate_frozen_type(result)?;
        let index = self.functions.len();
        let callable_name = extension::written(&function.name).to_owned();
        let inserted = if let Some(class) = owner {
            if function.static_method {
                self.static_names
                    .insert((class, function.name, params.len()), index)
            } else {
                self.method_families.insert((class, function.name.clone()));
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
            copy: function.copy,
            checked_on_call: false,
            name: callable_name,
            unit,
            owner,
            constructor: None,
            public: function.public,
            routine: function.routine,
            suspends: function.suspends,
            actor: None,
            instance_receiver: owner.is_some() && !function.static_method,
            implicit_receiver,
            params,
            result,
            named_lifetime,
            body: function.body,
        });
        Ok(())
    }
    /// `None` when the type does not support the way the parameter is written.
    /// `copy` marks a copy of a generic declaration, where `T` may be a scalar.
    fn formal(param: Parameter, ty: Ty, copy: bool) -> Option<Formal> {
        let mut declared = param.loan;
        if !ty.owner() {
            // `rebind T value` and `mut T value` take a copy of a scalar.
            if declared != Loan::Default && !(copy && declared != Loan::Borrow) {
                return None;
            }
            declared = Loan::Default;
        } else if declared == Loan::Default {
            declared = Loan::Borrow;
        }
        let transfer = ty.owner() && (declared == Loan::BorrowMut || param.rebind);
        // These can be lent for writing. The others can only move in.
        let writable = matches!(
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
        );
        let lendable = match declared {
            Loan::BorrowMut => writable && !ty.nio_capability(),
            Loan::Borrow => !ty.nio_capability(),
            Loan::Take | Loan::Default => true,
        };
        if !lendable && (!transfer || matches!(ty, Ty::Shared(_))) {
            return None;
        }
        Some(Formal {
            name: param.name,
            ty,
            loan: if lendable { declared } else { Loan::Take },
            declared,
            transfer,
            rebind: param.rebind,
        })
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
            || function.public != Visibility::Private
            || function.routine
            || function.suspends
            || function.static_method
            || self.files() != 1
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
                    .all(|field| matches!(field.ty, Ty::Int | Ty::Double | Ty::Bool | Ty::Text))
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

    /// How many files the program has.
    fn files(&self) -> usize {
        self.units.iter().filter(|unit| !unit.built_in).count()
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
        // An empty InvertedArray holds no object, so nothing else is constructed with it.
        if verified.contains(&class_id) || self.classes[class_id].rows.is_some() {
            return Ok(());
        }
        if self.files() != 1 || visiting.len() >= MAX_DEPTH || !visiting.insert(class_id) {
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

    fn build(
        mut units: Vec<RawUnit>,
        answers: &inference::Answers,
        found: Rc<RefCell<inference::Answers>>,
    ) -> Result<Self, String> {
        alias::expand(&mut units)?;
        let constants = constant::expand(&mut units)?;
        let templates = generics::expand(&mut units, answers)?;
        targets::add_builder_classes(&mut units);
        inverted::add_store_classes(&mut units)?;
        let mut result = Self {
            units,
            classes: Vec::new(),
            class_names: HashMap::new(),
            interfaces: Vec::new(),
            interface_names: HashMap::new(),
            implements: HashSet::new(),
            functions: Vec::new(),
            function_names: HashMap::new(),
            extensions: HashMap::new(),
            generic_borrows: HashMap::new(),
            method_families: HashSet::new(),
            method_names: HashMap::new(),
            called_copies: RefCell::new(BTreeSet::new()),
            static_names: HashMap::new(),
            constructors: HashMap::new(),
            class_only_constructors: HashSet::new(),
            array_types: RefCell::new(Vec::new()),
            lists: RefCell::default(),
            makes_lambda: Cell::new(false),
            product_types: RefCell::new(Vec::new()),
            option_types: RefCell::new(Vec::new()),
            function_types: RefCell::new(Vec::new()),
            records: RefCell::default(),
            local_types: RefCell::default(),
            warnings: RefCell::default(),
            builtin_calls: RefCell::default(),
            function_values: RefCell::default(),
            constants,
            result_types: RefCell::new(Vec::new()),
            future_types: RefCell::new(Vec::new()),
            union_types: RefCell::new(Vec::new()),
            channel_types: RefCell::new(Vec::new()),
            thread_entries: RefCell::new(Vec::new()),
            text_in_state: Cell::new(false),
            actors: Vec::new(),
            actor_names: HashMap::new(),
            mail_actors: HashSet::new(),
            unary_requests: HashMap::new(),
            enums: Vec::new(),
            enum_names: HashMap::new(),
            lent: HashSet::new(),
            errors: Vec::new(),
            error_names: HashMap::new(),
            targets: targets::TargetTypes::default(),
            variants: inverted::Variants::default(),
            templates,
            found,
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
                    name: class.name.clone(),
                    unit,
                    public: class.public,
                    value_type: class.value_type,
                    inverted: class.inverted,
                    store: None,
                    rows: None,
                    fields: Vec::new(),
                });
            }
        }
        result.register_stores();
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
                    ancestors: Vec::new(),
                    methods: HashMap::new(),
                });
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
        let errors = result.register_errors()?;
        result.register_enums()?;
        result.register_error_fields(&errors)?;
        result.check_equalities()?;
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
                        let mut formal = Self::formal(parameter, ty, false)
                            .ok_or_else(|| error("invalid interface loan"))?;
                        // Without a body nothing shows whether `rebind` keeps
                        // the value, so a call has to transfer it.
                        if formal.rebind && formal.transfer {
                            formal.loan = Loan::Take;
                            formal.declared = Loan::Take;
                        }
                        params.push(formal);
                    }
                    let return_type = result.resolve_type(unit, &method.result)?;
                    if result.interfaces[index]
                        .methods
                        .insert(
                            (method.name, params.len()),
                            InterfaceMethod {
                                suspends: method.suspends,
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
        result.inherit_interfaces()?;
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
                for field in &mut fields {
                    if let (Ty::Enum(_) | Ty::Data(_) | Ty::Owning(_), Some(init)) =
                        (field.ty, &field.init)
                    {
                        field.init = Some(result.default_variant(unit, init, field.ty)?);
                    }
                }
                result.check_stored_fields(id, &fields)?;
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
                        Expr::Double(_) => Ty::Double,
                        Expr::Prefix(op, operand)
                            if op == "-" && matches!(operand.as_ref(), Expr::Double(_)) =>
                        {
                            Ty::Double
                        }
                        Expr::Prefix(op, operand)
                            if op == "-" && matches!(operand.as_ref(), Expr::Int(_)) =>
                        {
                            Ty::Int
                        }
                        Expr::Bool(_) => Ty::Bool,
                        Expr::Text(_) => Ty::Text,
                        _ if matches!(field.ty, Ty::Enum(_) | Ty::Data(_) | Ty::Owning(_)) => {
                            field.ty
                        }
                        Expr::Name(name) if name == "None" && matches!(field.ty, Ty::Option(_)) => {
                            field.ty
                        }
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
                        let reply = result.resolve_sent(unit, reply)?;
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
                result.check_function_fields(&class, id)?;
                if let Some(constructor) = class.constructor {
                    let index = result.functions.len();
                    result.register_function(
                        unit,
                        Some(id),
                        RawFunction {
                            name: "$constructor".into(),
                            type_parameters: Vec::new(),
                            copy: class.copy,
                            type_parameter: None,
                            lifetimes: Vec::new(),
                            public: constructor.public,
                            receiver: Receiver::implicit(),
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
                    if constructor.class_only {
                        result.class_only_constructors.insert(id);
                    }
                }
                // An interface call may reach every method.
                let on_call = class.copy && class.implements.is_empty();
                for method in class.methods {
                    let index = result.functions.len();
                    result.register_function(unit, Some(id), method)?;
                    if on_call && let Some(signature) = result.functions.get_mut(index) {
                        signature.checked_on_call = true;
                    }
                }
            }
        }
        result.share_functions();
        result.activate_extensions()?;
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
                if actor.durable {
                    return Err(error(
                        "E_ACTOR_PERSISTENCE_MODIFIER: a durable actor receives ActorMail of a value type",
                    ));
                }
                if !actor.migrations.is_empty() {
                    return Err(error(format!(
                        "actor {qualified}: only a general actor, whose receive takes ActorMail<T>, can migrate its state yet"
                    )));
                }
                if actor.isolated {
                    // Never run it on the shared carriers instead.
                    return Err(error(format!(
                        "actor {qualified}: only a general actor, whose receive takes ActorMail<T>, can be isolated yet"
                    )));
                }
                if actor.on_start.is_some() {
                    return Err(error("actor declares both init and on_start"));
                }
                let id = result.actors.len();
                let index = result.functions.len();
                let generic = if let Some((request, reply)) = actor.contract {
                    if actor.members.iter().any(|(member, _)| member.suspends)
                        || actor.receive.suspends
                    {
                        return Err(error("generic actor member suspension profile unavailable"));
                    }
                    let message = result.resolve_sent(unit, &request)?;
                    let reply = result.resolve_sent(unit, &reply)?;
                    let protocols = result.actor_protocols(message, reply)?;
                    if actor.unary && protocols.iter().any(|p| p.reply != reply) {
                        return Err(error(
                            "unary actor union needs compatible single return type",
                        ));
                    }
                    let init_types = if let Some((init, _)) = &actor.init {
                        init.params
                            .iter()
                            .map(|param| result.resolve_sent(unit, &param.ty))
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
                    let input = result.resolve_sent(unit, &input)?;
                    let output = result.resolve_sent(unit, &output)?;
                    if !matches!(input, Ty::Text | Ty::Class(_))
                        || !actor.receive.suspends
                        || actor.members.iter().any(|(m, _)| m.suspends)
                    {
                        return Err(error("unsupported emitting actor receive profile"));
                    }
                    let init_types = if let Some((init, _)) = &actor.init {
                        init.params
                            .iter()
                            .map(|p| result.resolve_sent(unit, &p.ty))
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
                    let ty = result.resolve_sent(unit, &field.ty)?;
                    let has_initial = field.init.is_some();
                    if pipe.is_some()
                        && !matches!(
                            ty,
                            Ty::Text | Ty::Int | Ty::Double | Ty::Bool | Ty::ActorRef(_)
                        )
                    {
                        return Err(error(
                            "emitting actor state requires a persistent scalar or ActorRef slot",
                        ));
                    }
                    let initial = match (ty, field.init) {
                        (Ty::Int, Some(Expr::Int(value))) => Value::Int(value),
                        (Ty::Double, Some(Expr::Double(bits))) => Value::Int(bits),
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
                            | Ty::Double
                            | Ty::Text
                            | Ty::ActorRef(_)
                            | Ty::Class(_)
                            | Ty::Array(_),
                            None,
                        ) if pipe.is_some()
                            || (matches!(
                                ty,
                                Ty::Class(_) | Ty::Array(_) | Ty::Int | Ty::Double | Ty::Bool
                            ) && generic.as_ref().is_some_and(|g| g.v2)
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
                    converses: actor.converses,
                    function: index,
                    fields,
                    starts_again: init.is_some() && !actor.init_written,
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
                let mut named = HashSet::new();
                for interface in class.implements {
                    if interface.name.as_slice() == ["UnaryRequest"] {
                        continue;
                    }
                    let Ty::Interface(interface) = result.resolve_type(unit, &interface)? else {
                        return Err(error("implements requires interface"));
                    };
                    if !named.insert(interface) {
                        return Err(error("duplicate implemented interface"));
                    }
                    // A class also implements what its interfaces extend.
                    result.implements.insert((id, interface));
                    for ancestor in result.interfaces[interface].ancestors.clone() {
                        result.implements.insert((id, ancestor));
                    }
                }
            }
        }
        result.settle_step_futures();
        result.refuse_kept_handles()?;
        result.check_sendable()?;
        result.infer_kept_parameters();
        result.infer_receivers();
        result.check_implementations()?;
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
    /// Give every unwritten receiver the loan its body needs. Each body is
    /// checked once with a writable receiver, noting whether it writes through
    /// the receiver and which methods it calls on it; the answer then travels
    /// from those methods to their callers, so recursion needs no special case.
    /// Errors are left for the ordinary check, which runs with the final loans.
    fn infer_receivers(&mut self) {
        let mut callers: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut writers = Vec::new();
        let marks = self.structural_marks();
        for (index, signature) in self.functions.iter().enumerate() {
            if !signature.implicit_receiver {
                continue;
            }
            let mut checker = Checker::new(self, signature);
            checker.receiver_effects = Some(ReceiverEffects::default());
            let _ = checker.callable(&mut None);
            let effects = checker.receiver_effects.unwrap_or_default();
            if effects.writes {
                writers.push(index);
            }
            for callee in effects.calls {
                callers.entry(callee).or_default().push(index);
            }
        }
        self.restore_structural(marks);
        // A row variant copies the receiver's loan, so none may be older than
        // the answer.
        self.variants = inverted::Variants::default();
        while let Some(index) = writers.pop() {
            if self.functions[index].params[0].loan == Loan::BorrowMut {
                continue;
            }
            self.functions[index].params[0].loan = Loan::BorrowMut;
            writers.extend(callers.remove(&index).unwrap_or_default());
        }
    }
    /// Reading a body for inference must not change the numbering of structural
    /// types, nor which copies of generic methods count as called.
    fn structural_marks(&self) -> ([usize; 8], BTreeSet<usize>) {
        (
            [
                self.array_types.borrow().len(),
                self.product_types.borrow().len(),
                self.option_types.borrow().len(),
                self.result_types.borrow().len(),
                self.future_types.borrow().len(),
                self.union_types.borrow().len(),
                self.channel_types.borrow().len(),
                self.function_types.borrow().len(),
            ],
            self.called_copies.borrow().clone(),
        )
    }
    fn restore_structural(&self, (types, called): ([usize; 8], BTreeSet<usize>)) {
        self.function_types.borrow_mut().truncate(types[7]);
        self.array_types.borrow_mut().truncate(types[0]);
        self.lists.borrow_mut().retain(|index| *index < types[0]);
        self.product_types.borrow_mut().truncate(types[1]);
        self.option_types.borrow_mut().truncate(types[2]);
        self.result_types.borrow_mut().truncate(types[3]);
        self.future_types.borrow_mut().truncate(types[4]);
        self.union_types.borrow_mut().truncate(types[5]);
        self.channel_types.borrow_mut().truncate(types[6]);
        *self.called_copies.borrow_mut() = called;
    }
    /// Find the `mut` and `rebind` parameters whose body keeps the value: it
    /// checks when the value is owned, but not when it is lent. A body that
    /// fails both ways keeps the loan as written, and the ordinary check
    /// reports the error. If it uses an owned value after a move, the value
    /// counts as kept, so that the report names the move and not the loan.
    /// Passing `take!` on needs an owned value however the callee uses it, so the
    /// answer depends on another function in one case only: a lambda borrows what
    /// it uses when the callee does not keep the lambda. Functions with a lambda
    /// are therefore asked again after each new answer.
    fn infer_kept_parameters(&mut self) {
        let mut ask: Vec<_> = (0..self.functions.len()).collect();
        while !ask.is_empty() {
            let (kept, lambdas) = self.kept_parameters(&ask);
            for (index, position) in &kept {
                self.functions[*index].params[*position].loan = Loan::Take;
            }
            ask = if kept.is_empty() { vec![] } else { lambdas };
        }
    }
    /// The kept parameters of the functions in `ask`, and which of these functions
    /// have a lambda.
    fn kept_parameters(&mut self, ask: &[usize]) -> (Vec<(usize, usize)>, Vec<usize>) {
        let marks = self.structural_marks();
        let mut kept = Vec::new();
        let mut lambdas = Vec::new();
        for &index in ask {
            let signature = &self.functions[index];
            let open = signature
                .params
                .iter()
                .enumerate()
                .filter(|(_, param)| param.transfer && param.loan != Loan::Take)
                .map(|(position, _)| position)
                .collect::<Vec<_>>();
            if open.is_empty() || signature.actor.is_some() {
                continue;
            }
            self.makes_lambda.set(false);
            let checks = |owned: HashSet<usize>| {
                let mut checker = Checker::new(self, signature);
                checker.owned_parameters = owned;
                checker.inferring = true;
                if signature.implicit_receiver {
                    checker.receiver_effects = Some(ReceiverEffects::default());
                }
                checker.callable(&mut None).map(drop)
            };
            // The first check may end before it reaches a lambda.
            let lent = checks(HashSet::new());
            let owned = lent
                .is_err()
                .then(|| checks(open.iter().copied().collect()));
            // Also one that was refused: it may do more once its callee is known to
            // keep it.
            if self.makes_lambda.get() {
                lambdas.push(index);
            }
            let (Err(lent), Some(owned)) = (lent, owned) else {
                continue;
            };
            if let Err(failure) = &owned
                && !failure.contains("E_MOVED:")
            {
                // The body has to own them, so report the other error.
                if lent.contains("is only lent here") || lent.contains(TAKES_OWNER) {
                    kept.extend(open.iter().map(|position| (index, *position)));
                }
                continue;
            }
            for &lent in &open {
                let others = open.iter().copied().filter(|other| *other != lent);
                if open.len() == 1 || checks(others.collect()) != owned {
                    kept.push((index, lent));
                }
            }
        }
        self.restore_structural(marks);
        // A row variant copies the loans of its function as well.
        self.variants = inverted::Variants::default();
        (kept, lambdas)
    }
    /// Whether a method may stand behind an interface parameter: it accepts
    /// every loan and every transfer that the interface accepts.
    fn accepts(actual: &Formal, expected: &Formal) -> bool {
        actual.ty == expected.ty
            && if expected.loan == Loan::Take {
                actual.loan == Loan::Take || actual.transfer
            } else {
                actual.loan == expected.loan && (actual.transfer || !expected.transfer)
            }
    }
    fn check_implementations(&self) -> Result<(), String> {
        let mut implements: Vec<_> = self.implements.iter().copied().collect();
        implements.sort_unstable();
        for (class, interface) in implements {
            for ((name, arity), contract) in &self.interfaces[interface].methods {
                let function = *self
                    .method_names
                    .get(&(class, name.clone(), *arity))
                    .ok_or_else(|| error(format!("missing interface implementation {name}")))?;
                let implementation = &self.functions[function];
                if implementation.suspends != contract.suspends {
                    return Err(error(waiting::differs(
                        &self.classes[class].name,
                        name,
                        contract.suspends,
                    )));
                }
                let receiver = if contract.receiver_mut {
                    Loan::BorrowMut
                } else {
                    Loan::Borrow
                };
                if implementation.public != Visibility::Public
                    || implementation.params.first().map(|param| param.loan) != Some(receiver)
                    || implementation.result != contract.result
                    || implementation.params[1..]
                        .iter()
                        .zip(&contract.params)
                        .any(|(actual, expected)| !Self::accepts(actual, expected))
                {
                    return Err(error(format!(
                        "interface implementation signature mismatch {name}"
                    )));
                }
            }
        }
        Ok(())
    }
}

/// What a method body does with an unwritten receiver.
#[derive(Default)]
struct ReceiverEffects {
    writes: bool,
    /// Methods called on the receiver, or on an object it holds, whose own
    /// receiver is unwritten as well.
    calls: HashSet<usize>,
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
    /// Every lender, when paths that left different values here have joined.
    /// The binding is then its own `loan_root`, so that a further loan keeps
    /// it from being set.
    lenders: BTreeSet<usize>,
    /// The loan covers only this field of `loan_root`: a loop over `x.field`.
    loan_field: Option<usize>,
    loan_expired: bool,
    /// It borrows by a declaration or `set`, so its loan ends at its last use.
    named_loan: bool,
    /// Nothing needs the loan any more, so nothing may use it.
    loan_ended: bool,
    /// A loop around here changes what this holds; see `liveness::widen_for_rounds`.
    widened: bool,
    /// It borrowed a local that has gone out of scope.
    lender_gone: bool,
    /// A task that was declared as a `Future`, so it has no task controls.
    task_as_future: bool,
    returned_read_loan: bool,
}
type Scope = HashMap<String, Binding>;
/// Formals are bound first, so a method's receiver is always local 0.
const RECEIVER: usize = 0;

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
    awaits_future: bool,
    uses_cli: bool,
    uses_channel_probe: bool,
    starts_channels: bool,
    uses_futures: bool,
    uses_nio: bool,
    uses_files: bool,
    uses_http_get: bool,
    uses_durable_calls: bool,
    uses_env: bool,
    tail_initial_reads: usize,
    /// Waits for a channel, a stream or a select. A loop that has one runs for as
    /// long as there is input, so its rounds free what they made if they can.
    channel_reads: usize,
    tasks: Vec<TaskSignature>,
    lambdas: Vec<function::Lambda>,
    lambda_base: usize,
    stream_plans: Vec<Option<stream::StreamPlan>>,
    pipe_plans: Vec<Option<stream::PipePlan>>,
    task_base: usize,
    capture_limit: Option<usize>,
    external_reads: HashSet<usize>,
    /// Variables of the function value being checked that live in its record.
    kept_variables: HashSet<usize>,
    /// The lambda that is checked next is only lent to a call.
    lends_lambda: bool,
    uses_pop: bool,
    uses_codepoints: bool,
    uses_double_text: bool,
    uses_split: bool,
    uses_dispatch: bool,
    uses_array_set: bool,
    serve_callbacks: HashSet<usize>,
    claimed_http: bool,
    reply_protocol: Option<usize>,
    /// The messages of the arms that are lowered next.
    message_arms: Vec<usize>,
    state_taken: HashSet<usize>,
    /// Inside the `init` of a general actor.
    in_init: bool,
    /// Array and object fields the current state loan reads: their local, and
    /// whether the loan may write them.
    state_owners: BTreeMap<usize, (usize, bool)>,
    state_guard: Option<(String, bool)>,
    /// Old state that a migration block has read into locals.
    migration_source: Option<migration::OldState>,
    actor_member_stack: Vec<String>,
    member_effects: Option<(bool, bool)>,
    member_suspends: Option<bool>,
    loop_edges: Vec<LoopOwnershipEdges>,
    exceptional_ownership: Vec<Scope>,
    /// The values of the `try` expressions around the current statement.
    given: Vec<attempts::Given>,
    /// What the code around each `try` that catches every error can still see.
    caught: Vec<HashSet<String>>,
    /// The loans of the calls around a statement that is part of an argument.
    enclosing_loans: EnclosingLoans,
    /// The named loans that the code around the current block still needs, and
    /// the same for the arms and the handler of the current statement.
    needs: liveness::Needs,
    arm_needs: liveness::Needs,
    handler_needs: liveness::Needs,
    /// What is needed after this statement, until the `if` or `match` that is
    /// its whole value starts.
    value_needs: Option<BTreeSet<String>>,
    /// What the exits of the block need, for a `try` that is the whole value.
    around_value: liveness::Needs,
    /// False inside a cleanup that must finish without suspending.
    cleanup_suspends: bool,
    uses_cleanup: bool,
    /// Inside a cleanup, which may not return from its function.
    in_cleanup: bool,
    loan_control_depth: usize,
    /// How many `task scope` blocks the code is in.
    task_blocks: usize,
    /// The value is a name that moves to another name.
    moves_controls: bool,
    /// Only a field of the next field read is wanted, as of `due` in `f().due.ticks`.
    reads_part: bool,
    temporary_loans: HashSet<usize>,
    temporary_field_loans: HashSet<(usize, usize)>,
    temporary_exclusive: ExclusiveLoans,
    suspension_count: usize,
    audit: Option<Audit>,
    /// Store locals whose next local is an index known to exist.
    checked_rows: HashSet<usize>,
    /// Present only while `infer_receivers` reads the body.
    receiver_effects: Option<ReceiverEffects>,
    /// Parameters to read as owned, only while `infer_kept_parameters` reads
    /// the body.
    owned_parameters: HashSet<usize>,
    /// Which parameters a callee keeps is not known yet.
    inferring: bool,
    /// The statement being checked, if the source has a plan.
    site: Option<u32>,
    /// What is known about the call that is being checked.
    calling: names::Calling,
}
/// The loans of the calls that are being written: reads, reads of fields and
/// exclusive ones.
type CallLoans = EnclosingLoans;
/// Only one arm of a value runs, so a loan that one makes cannot be in the way
/// of another arm.
struct ArmLoans {
    before: CallLoans,
    arms: CallLoans,
}
impl ArmLoans {
    fn before(checker: &Checker) -> Self {
        Self {
            before: (
                checker.temporary_loans.clone(),
                checker.temporary_field_loans.clone(),
                checker.temporary_exclusive.clone(),
            ),
            arms: CallLoans::default(),
        }
    }
    /// An arm ends here. The next one starts like the first.
    fn next_arm(&mut self, checker: &mut Checker) {
        let (reads, fields, writes) = self.before.clone();
        let reads = std::mem::replace(&mut checker.temporary_loans, reads);
        let fields = std::mem::replace(&mut checker.temporary_field_loans, fields);
        let writes = std::mem::replace(&mut checker.temporary_exclusive, writes);
        self.arms.0.extend(reads);
        self.arms.1.extend(fields);
        self.arms.2.extend(writes);
    }
    /// The last arm ends here, and all of them have a value of type `ty`. One
    /// that may be a loan keeps the loans of every arm.
    fn after(mut self, checker: &mut Checker, ty: Ty) {
        self.next_arm(checker);
        if ty.owner() {
            checker.temporary_loans = self.arms.0;
            checker.temporary_field_loans = self.arms.1;
            checker.temporary_exclusive = self.arms.2;
        }
    }
}
impl<'d> Checker<'d> {
    fn new(declarations: &'d Declarations, signature: &'d Signature) -> Self {
        Self {
            declarations,
            signature,
            locals: 0,
            local_types: Vec::new(),
            uses_text: false,
            uses_arrays: false,
            uses_stdout: false,
            uses_process: false,
            uses_http: false,
            awaits_future: false,
            uses_cli: false,
            uses_channel_probe: false,
            starts_channels: false,
            uses_futures: false,
            uses_nio: false,
            uses_files: false,
            uses_http_get: false,
            uses_durable_calls: false,
            uses_env: false,
            tail_initial_reads: 0,
            channel_reads: 0,
            tasks: Vec::new(),
            lambdas: Vec::new(),
            lambda_base: 0,
            stream_plans: vec![],
            pipe_plans: vec![],
            task_base: 0,
            capture_limit: None,
            external_reads: HashSet::new(),
            kept_variables: HashSet::new(),
            lends_lambda: false,
            uses_pop: false,
            uses_codepoints: false,
            uses_double_text: false,
            uses_split: false,
            uses_dispatch: false,
            uses_array_set: false,
            serve_callbacks: HashSet::new(),
            claimed_http: false,
            reply_protocol: None,
            message_arms: Vec::new(),
            state_taken: HashSet::new(),
            in_init: false,
            state_owners: BTreeMap::new(),
            state_guard: None,
            migration_source: None,
            actor_member_stack: Vec::new(),
            member_effects: None,
            member_suspends: None,
            loop_edges: Vec::new(),
            exceptional_ownership: Vec::new(),
            given: Vec::new(),
            caught: Vec::new(),
            enclosing_loans: EnclosingLoans::default(),
            needs: Default::default(),
            arm_needs: Default::default(),
            handler_needs: Default::default(),
            value_needs: None,
            around_value: liveness::Needs::default(),
            cleanup_suspends: true,
            uses_cleanup: false,
            in_cleanup: false,
            loan_control_depth: 0,
            task_blocks: 0,
            moves_controls: false,
            reads_part: false,
            temporary_loans: HashSet::new(),
            temporary_field_loans: HashSet::new(),
            temporary_exclusive: HashSet::new(),
            suspension_count: 0,
            audit: None,
            checked_rows: HashSet::new(),
            receiver_effects: None,
            owned_parameters: HashSet::new(),
            inferring: false,
            site: None,
            calling: names::Calling::default(),
        }
    }
    /// Check one callable from its formals to its last statement.
    fn callable(
        &mut self,
        mail_task: &mut Option<TaskSignature>,
    ) -> Result<Vec<Instruction>, String> {
        let signature = self.signature;
        let mut scope = Scope::new();
        for (position, param) in signature.params.iter().enumerate() {
            let loan = if position == RECEIVER && self.receiver_effects.is_some() {
                Loan::BorrowMut
            } else if self.owned_parameters.contains(&position) {
                Loan::Take
            } else {
                param.loan
            };
            let flavor = if loan == Loan::BorrowMut && param.declared != loan {
                BindingFlavor::MutableValue
            } else {
                param.flavor()
            };
            self.declarations.note_parameter(
                signature.unit,
                &signature.body,
                &param.name,
                param.ty,
            );
            let index = self.bind(
                &mut scope,
                param.name.clone(),
                param.ty,
                if param.ty.owner() {
                    if loan == Loan::Take {
                        Access::Own
                    } else if loan == Loan::BorrowMut {
                        Access::Write
                    } else {
                        Access::Read
                    }
                } else {
                    Access::Copy
                },
                flavor,
                None,
            )?;
            if let Ty::Row(class) = param.ty {
                self.bind_row_index(class, index)?;
            }
        }
        if self.mail_actor().is_some() && self.member_effects.is_none() {
            *mail_task = Some(self.mail_callback(&mut scope)?);
            return Ok(vec![Instruction::Return(None)]);
        }
        let (mut body, returned) = if let Some(class) = signature.constructor {
            (
                self.constructor_body(&mut scope, class)
                    .map_err(|err| format!("{err} in constructor"))?,
                true,
            )
        } else {
            self.statements(&mut scope, &signature.body)
                .map_err(|err| format!("{err} in callable {}", signature.name))?
        };
        if !returned {
            if signature.result != Ty::Void {
                return Err(error("missing return on a control-flow path"));
            }
            body.push(Instruction::Return(None));
            if let Some(audit) = &mut self.audit {
                audit.return_scope(&scope);
            }
        }
        self.require_consumed_try_writes(&scope, 0)?;
        Ok(body)
    }
    /// Whether a parameter is written so that an owned argument moves into it.
    fn moves_in(param: &Parameter) -> bool {
        param.rebind || matches!(param.loan, Loan::Take | Loan::BorrowMut)
    }
    fn can_suspend(&self) -> bool {
        self.member_suspends.unwrap_or(self.signature.suspends)
    }
    /// Whether a task or an operation on a channel may start here. An ordinary
    /// function starts it in the scope of its caller.
    fn can_start(&self) -> bool {
        let ordinary = self.signature.actor.is_none()
            && !self.signature.routine
            && self.signature.constructor.is_none()
            && self.member_suspends.is_none();
        (self.can_suspend() || ordinary) && self.state_guard.is_none()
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
        if task_as_future(value.ty, expected) && value.access == Access::Own {
            return Ok(TypedValue::owned(expected, value.value));
        }
        if matches!(value.ty, Ty::Row(_)) {
            return Err(error(inverted::ESCAPE));
        }
        if self.declarations.error_widens(value.ty, expected) {
            return Ok(TypedValue {
                ty: expected,
                ..value
            });
        }
        // The interface value is the object itself, so a loan stays a loan of the
        // same object, with the same rights.
        if let Ty::Interface(interface) = expected {
            if !self.declarations.is_interface(value.ty, interface) {
                return Err(error(format!(
                    "{:?} does not implement the interface it is used as",
                    value.ty
                )));
            }
            let access = value.access;
            let cast = Value::InterfaceCast(Box::new(value.value));
            return Ok(if access == Access::Own {
                TypedValue::owned(expected, cast)
            } else {
                TypedValue {
                    ty: expected,
                    value: cast,
                    ..value
                }
            });
        }
        if (value.ty, expected) == (Ty::Double, Ty::Int) {
            return Err(error(double::NO_INT));
        }
        Err(error(format!(
            "type mismatch: expected {expected:?}, found {:?}",
            value.ty
        )))
    }
    fn expect_value(&self, value: TypedValue, expected: Ty, own: bool) -> Result<Value, String> {
        let value = self.coerce(value, expected)?;
        let value = if own {
            self.share_copy_sum(value)
        } else {
            value
        };
        value.expect(expected, own)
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
            let fields = self.temporary_field_loans.clone();
            let inner = self.expression_expected(scope, operand, Some(expected))?;
            return self.lend_place(scope, inner, operand, &previous_reads, &fields);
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
        let arg = match arg {
            Expr::Prefix(op, step) if op == "take!" && targets::is_step(step) => {
                // A value with a step of its own is lent like the call it was.
                match formal.loan_for(arg) {
                    Loan::Take => arg,
                    _ => step.as_ref(),
                }
            }
            _ => arg,
        };
        let previous_reads = self.temporary_loans.clone();
        let loan = formal.loan_for(arg);
        let exclusive = loan == Loan::BorrowMut;
        let mut supplied = arg;
        while let Expr::Prefix(op, inner) = supplied {
            if matches!(op.as_str(), "borrow!" | "borrow! mut" | "mut") {
                supplied = inner;
            } else {
                break;
            }
        }
        if formal.ty.owner()
            && matches!(loan, Loan::Borrow | Loan::BorrowMut)
            && matches!(supplied, Expr::Prefix(op, _) if op == "take!")
        {
            return Err(error(
                "E_BORROW: take! requires a consuming formal, not a read or write loan; declare the parameter mut or rebind",
            ));
        }
        if loan == Loan::Take && formal.loan != Loan::Take {
            self.require_kept(formal)?;
        }
        let lent = match arg {
            // `None` is a fresh value that only looks like a name.
            // So is the name of a declared function.
            _ if matches!(formal.ty, Ty::Function(_) | Ty::Worker(_))
                && self.function_literal(scope, arg) =>
            {
                false
            }
            Expr::Name(name) => name != "None",
            // `Tree.Leaf` is a fresh value too, also while its type arguments are open.
            Expr::Member(owner, _) => {
                inference::open_site(owner).is_none() && !self.names_variant(scope, arg)
            }
            Expr::Index(..) => true,
            Expr::Prefix(op, _) => op == "borrow!",
            _ => false,
        };
        if formal.transfer && formal.loan == Loan::Take && lent {
            // Only an interface method declares a transfer without `take!`.
            let reason = if formal.declared == Loan::Take {
                "through an interface, rebind parameter {} always receives the value"
            } else {
                "the body keeps parameter {}, so a loan is not enough"
            };
            return Err(error(format!(
                "E_OWNERSHIP: {}; pass it with take!",
                reason.replace("{}", &formal.name)
            )));
        }
        self.lends_lambda =
            loan != Loan::Take && matches!(arg, Expr::Lambda(..) | Expr::Function(_));
        let mut value = self.argument_value(scope, arg, formal.ty, exclusive)?;
        self.lends_lambda = false;
        if exclusive && value.access != Access::Write {
            // An incoming writable loan may be forwarded without inventing
            // a new mutable right for a bare owning value.
            if matches!(arg, Expr::Name(name) if Self::local(scope, name)?.access == Access::Write)
            {
                self.audit_write(scope, arg);
                value = self.acquire_write(scope, value, &previous_reads)?;
            } else {
                return Err(error(format!(
                    "E_BORROW_MUT_REQUIRED: mutable formal {} requires an exclusive borrow!",
                    formal.name
                )));
            }
        }
        if loan == Loan::Take {
            if value.access == Access::Write {
                return Err(error("cannot consume an exclusive loan"));
            }
            if value.access == Access::Read {
                return Err(error("cannot consume a borrowed value"));
            }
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
                    let called = self.declarations.callable(*index);
                    called.result == value.ty
                        && called.named_lifetime.is_none()
                        && !called.suspends
                        && !called.routine
                }
                _ => false,
            };
        if let Some(audit) = &mut self.audit
            && matches!(loan, Loan::Borrow | Loan::BorrowMut)
            && formal.ty.owner()
        {
            if let Some(root) = value.root {
                let local = match &value.value {
                    Value::Local(local) => Some(*local),
                    _ => None,
                };
                audit.call_borrow(local, root, exclusive);
            } else if fresh_temporary {
                audit.call_temporary_borrow(exclusive);
            } else {
                audit.unsupported("unrooted borrowed call operand");
            }
        }
        if let (Ty::Row(row), Ty::Class(class)) = (value.ty, formal.ty)
            && row == class
            && loan != Loan::Take
        {
            return Ok(value.value);
        }
        self.expect_value(value, formal.ty, loan == Loan::Take)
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
            let loan = formal.loan_for(arg);
            let value = self.call_argument(scope, arg, formal, synchronous)?;
            if prior_loan && before != self.suspension_count {
                return Err(error(
                    "E_BORROW_ACROSS_SUSPENSION: earlier call argument loan crosses a later argument suspension",
                ));
            }
            prior_loan |= formal.ty.owner() && matches!(loan, Loan::Borrow | Loan::BorrowMut);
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
        // `name()` also reads the type `void` and the receiver, which is a parameter.
        if name == "void" || name == "self" && self.locals >= self.signature.params.len() {
            return Err(error(format!("E_RESERVED: {name} is a reserved word")));
        }
        if self.locals >= MAX_LOCALS
            || (scope.contains_key(&name) && !scalar_shadow)
            || self.declarations.units[self.signature.unit]
                .imports
                .contains_key(&name)
        {
            return Err(error("duplicate, shadowed or excessive local"));
        }
        // A local that holds a socket owns it, so it may read and write. A
        // parameter does what its signature says.
        let flavor = if ty.nio_capability() && self.locals >= self.signature.params.len() {
            BindingFlavor::MutableValue
        } else {
            flavor
        };
        let index = self.locals;
        self.locals += 1;
        self.local_types.push(ty);
        if let Some(site) = self.site {
            let unit = self.signature.unit;
            self.declarations.note_local(unit, site, &name, ty);
        }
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
                lenders: BTreeSet::new(),
                loan_field: None,
                loan_expired: false,
                named_loan: false,
                loan_ended: false,
                widened: false,
                lender_gone: false,
                task_as_future: false,
                returned_read_loan: false,
            },
        );
        if let Some(audit) = &mut self.audit {
            audit.bind(index, ty, access, loan_root, flavor.rebinds());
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
        if binding.loan_ended {
            return Err(error(format!(
                "E_BORROW: the loan {name} ended before this use"
            )));
        }
        if binding.lender_gone {
            return Err(error(format!(
                "E_LIFETIME: {name} borrows a local that went out of scope; move the value with take!"
            )));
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
                binding.end_loans();
            }
        }
        // The awaited operation reports its failure when it resumes.
        if let Some(audit) = &mut self.audit {
            audit.may_throw(scope);
        }
        Ok(())
    }
    fn check_loop_loan(original: &Binding, after: &Binding) -> Result<(), String> {
        if !original.loan_expired && after.loan_expired {
            return Err(error(
                "E_BORROW_ACROSS_SUSPENSION: loop-carried local loan requires a fresh loan each iteration",
            ));
        }
        Ok(())
    }
    fn require_suspendable_cleanup(&self) -> Result<(), String> {
        if self.cleanup_suspends {
            return Ok(());
        }
        Err(error(
            "E_DEFER_SUSPENDS: a braced defer cannot suspend; write susp defer",
        ))
    }
    fn trap_call(&mut self, value: TypedValue, preserve: bool) -> Result<TypedValue, String> {
        if value.ty.owner() && value.access != Access::Own {
            return Err(error("trap! requires an owned or Copy result"));
        }
        if matches!(value.ty, Ty::Result(_))
            && self.declarations.sum_payload(value.ty, false)? == Ty::Error
        {
            let schema = Declarations::sum_schema(value.ty).expect("Result schema");
            let payload = self.declarations.sum_payload(value.ty, true)?;
            let value = Value::TrapCall(schema, true, Box::new(value.value));
            return self.present(payload, value, preserve);
        }
        let wrapped = self.trapped_schema(value.ty);
        self.trapped(
            value.ty,
            Value::TrapCall(wrapped, false, Box::new(value.value)),
            preserve,
        )
    }
    /// The schema of `Result<ty, Error>`.
    fn trapped_schema(&self, ty: Ty) -> i64 {
        let ty = self.declarations.result_type(ty, Ty::Error);
        Declarations::sum_schema(ty).expect("Result schema")
    }
    /// What `trap!` yields for `value`, a `Result<operand, Error>`. An outer
    /// Option gives its payload or an absence error, and an outer Result
    /// keeps its single layer. `trap!?` keeps the Option.
    fn trapped(&self, operand: Ty, value: Value, preserve: bool) -> Result<TypedValue, String> {
        let option = matches!(operand, Ty::Option(_));
        if (option && preserve) || !matches!(operand, Ty::Option(_) | Ty::Result(_)) {
            let ty = self.declarations.result_type(operand, Ty::Error);
            return Ok(TypedValue::owned(ty, value));
        }
        if !option
            && !matches!(
                self.declarations.sum_payload(operand, false)?,
                Ty::Error | Ty::ErrorClass(_)
            )
        {
            return Err(error(
                "E_TRAP_ERROR: trap! cannot widen this Result error type",
            ));
        }
        let payload = self.declarations.sum_payload(operand, true)?;
        let ty = self.declarations.result_type(payload, Ty::Error);
        let layers = TrapLayers {
            target: self.trapped_schema(payload),
            wrapped: self.trapped_schema(operand),
            inner: Declarations::sum_schema(operand).expect("sum schema"),
            option,
        };
        let value = Value::TrapFlat(layers, Box::new(value));
        if option {
            return Ok(TypedValue::owned(ty, value));
        }
        self.present(payload, value, preserve)
    }
    /// Unwraps the Option inside `value`, a `Result<payload, Error>`.
    fn present(&self, payload: Ty, value: Value, preserve: bool) -> Result<TypedValue, String> {
        if preserve || !matches!(payload, Ty::Option(_)) {
            let ty = self.declarations.result_type(payload, Ty::Error);
            return Ok(TypedValue::owned(ty, value));
        }
        self.trapped(payload, value, false)
    }
    /// The operand of `throw!`, `raise!` or `panic!`. Error implements
    /// Throwable, Raisable and Panicable, and its subclasses inherit them.
    fn failure_value(
        &mut self,
        scope: &mut Scope,
        expression: &Expr,
        capability: errors::Capability,
    ) -> Result<Value, String> {
        let value = match expression {
            Expr::Name(name)
                if matches!(Self::local(scope, name)?.ty, Ty::Error | Ty::ErrorClass(_)) =>
            {
                self.consume(scope, name)?
            }
            // `Error("...")` and `new Error("...")` are the same value.
            Expr::Call(callee, args) if matches!(callee.as_ref(), Expr::Name(name) if name == "Error") =>
            {
                let [message] = args.as_slice() else {
                    return Err(error("Error requires one message"));
                };
                self.note_builtin("Error/1", "Error.constructor");
                self.uses_text = true;
                let message = self.expression(scope, message)?.expect(Ty::Text, false)?;
                return Ok(Value::Product(ERROR_SCHEMA, vec![Value::Int(0), message]));
            }
            Expr::Call(callee, args)
                if matches!(callee.as_ref(), Expr::Name(name)
                    if self.declarations.named_error(self.signature.unit, name, self.signature.unit)?.is_some()) =>
            {
                let Expr::Name(name) = callee.as_ref() else {
                    unreachable!("checked callee")
                };
                let class = self.declarations.error_names[&(self.signature.unit, name.clone())];
                self.new_error(scope, class, args)?
            }
            _ => self.expression(scope, expression)?,
        };
        self.capable(value, capability, matches!(expression, Expr::New(..)))
    }
    /// Checks a cleanup in the scope it was registered in. Everything the
    /// protected statements may have moved is gone by the time it runs. For a
    /// `task scope`, `ends` is the local with its handle, and the cleanup waits
    /// for its tasks.
    fn protect(
        &mut self,
        scope: &mut Scope,
        body: &[Stmt],
        cleanup: &Cleanup,
        ends: Option<usize>,
        result: &mut Vec<Instruction>,
    ) -> Result<bool, String> {
        if mail::contains_return(&cleanup.body) {
            return Err(error("E_CLEANUP_CONTROL: a cleanup cannot return"));
        }
        let mut captured = Vec::new();
        for (name, ty, value) in &cleanup.captures {
            let ty = self.declarations.resolve_type(self.signature.unit, ty)?;
            if ty.owner() {
                return Err(error("defer factory captures Copy values only"));
            }
            let value = self
                .expression_expected(scope, value, Some(ty))?
                .expect(ty, false)?;
            let mut inner = scope.clone();
            inner.remove(name);
            let index = self.bind(
                &mut inner,
                name.clone(),
                ty,
                Access::Copy,
                BindingFlavor::Read,
                None,
            )?;
            captured.push((name.clone(), inner[name].clone()));
            result.push(Instruction::Let(index, value));
        }
        let mut pending = [0; 2];
        for slot in &mut pending {
            let name = format!("$pending{}", self.locals);
            let mut inner = scope.clone();
            *slot = self.bind(
                &mut inner,
                name,
                Ty::Int,
                Access::Copy,
                BindingFlavor::Rebind,
                None,
            )?;
        }
        self.loan_control_depth += 1;
        let mut normal = scope.clone();
        self.exceptional_ownership.push(scope.clone());
        if let Some(audit) = &mut self.audit {
            audit.protect_enter(scope);
        }
        let (body, body_returns) = self.arm(&mut normal, body)?;
        let audited = self
            .audit
            .as_mut()
            .map(|audit| audit.cleanup_enter(&normal));
        let mut on_exit = self.exceptional_ownership.pop().expect("checked cleanup");
        Self::merge_moves(&mut on_exit, &normal);
        on_exit.extend(captured);
        let loops = std::mem::take(&mut self.loop_edges);
        let suspends = self.cleanup_suspends;
        self.cleanup_suspends = suspends && cleanup.suspends;
        let nested = std::mem::replace(&mut self.in_cleanup, true);
        let before = on_exit.clone();
        let (mut code, cleanup_ends) = self.handler(&mut on_exit, &cleanup.body)?;
        if let (Some(audit), Some(audited)) = (&mut self.audit, &audited) {
            if ends.is_some() {
                // It waits for the tasks of the scope.
                audit.park(&on_exit, false);
            }
            audit.cleanup_leave(&on_exit, audited);
        }
        if let Some(handle) = ends {
            code.push(Instruction::Eval(Value::Cli(
                CliOp::TaskScopeClose,
                vec![Value::Local(handle), Value::Local(pending[0])],
            )));
        }
        self.cleanup_suspends = suspends;
        self.in_cleanup = nested;
        self.loop_edges = loops;
        // A loop edge inside the body passes the cleanup before it arrives.
        if let Some(edges) = self.loop_edges.last_mut() {
            for edge in [&mut edges.breaks, &mut edges.continues]
                .into_iter()
                .flatten()
            {
                for (name, binding) in edge.iter_mut() {
                    if let (Some(after), Some(before)) = (on_exit.get(name), before.get(name)) {
                        binding.moved |= after.moved && !before.moved;
                        binding.join_change(before, after);
                    }
                }
            }
        }
        self.uses_cleanup = true;
        self.loan_control_depth -= 1;
        // The code after this runs only when the body ended normally. What the
        // other exits did matters to the cleanup, but not here.
        if !body_returns {
            let outside = arrow::locals(scope);
            for (name, binding) in scope.iter_mut() {
                let states = (normal.get(name), before.get(name), on_exit.get(name));
                let (Some(end), Some(before), Some(after)) = states else {
                    continue;
                };
                if end.index == binding.index {
                    let changed = before.differs(after);
                    binding.clone_from(if changed { after } else { end });
                    binding.end_lost_loans(&outside);
                }
            }
        }
        self.record_exceptional_ownership(scope);
        result.push(Instruction::Protect(
            body,
            pending[0],
            pending[1],
            code,
            cleanup.finally,
        ));
        Ok(body_returns || cleanup_ends)
    }
    /// A failed task stops this body like a cancellation, so only code outside
    /// the scope can catch that failure.
    fn task_scope(
        &mut self,
        scope: &mut Scope,
        body: &[Stmt],
        result: &mut Vec<Instruction>,
    ) -> Result<bool, String> {
        self.require_suspendable_cleanup()?;
        if !self.can_suspend() || self.state_guard.is_some() {
            return Err(error(
                "E_EFFECT: a task scope waits for its tasks; use it in a susp function, outside critical code",
            ));
        }
        self.expire_local_loans(scope)?;
        let handle = self.bind(
            &mut scope.clone(),
            format!("$tasks{}", self.locals),
            Ty::Int,
            Access::Copy,
            BindingFlavor::Read,
            None,
        )?;
        let open = Value::Cli(CliOp::TaskScopeOpen, Vec::new());
        result.push(Instruction::Let(handle, open));
        self.uses_cli = true;
        self.uses_arrays = true; // the typed task runtime has the scopes
        let cleanup = Cleanup {
            captures: Vec::new(),
            body: Vec::new(),
            suspends: true,
            finally: false,
        };
        self.task_blocks += 1;
        let returns = self.protect(scope, body, &cleanup, Some(handle), result);
        self.task_blocks -= 1;
        returns
    }
    /// `return p` of a local that owns its value means `return take! p`, also
    /// inside `Some`, `Ok`, `Err` or the variant of an enum, and in the arms of a
    /// conditional or `match`. The
    /// local ends here, so the caller can only receive ownership. A borrowed
    /// name stays as it is and is rejected by the owned result.
    fn returned(&self, scope: &Scope, value: &Expr) -> Expr {
        match value {
            Expr::Name(name)
                if scope
                    .get(name)
                    .is_some_and(|local| local.ty.owner() && local.access == Access::Own) =>
            {
                Expr::Prefix("take!".into(), Box::new(value.clone()))
            }
            Expr::Call(callee, args) if matches!(callee.as_ref(), Expr::Name(name) if matches!(name.as_str(), "Some" | "Ok" | "Err")) => {
                Expr::Call(
                    callee.clone(),
                    args.iter().map(|arg| self.returned(scope, arg)).collect(),
                )
            }
            Expr::Variant(callee, fields) if self.names_variant(scope, callee) => Expr::Variant(
                callee.clone(),
                fields
                    .iter()
                    .map(|(name, value)| (name.clone(), self.returned(scope, value)))
                    .collect(),
            ),
            Expr::Call(callee, args) if self.names_variant(scope, callee) => Expr::Call(
                callee.clone(),
                args.iter().map(|arg| self.returned(scope, arg)).collect(),
            ),
            Expr::Choose(condition, yes, no) => Expr::Choose(
                condition.clone(),
                Box::new(self.returned(scope, yes)),
                Box::new(self.returned(scope, no)),
            ),
            // An arm with its own bindings decides in its own scope.
            Expr::Arm(before, arm) => Expr::Arm(
                before.clone(),
                Box::new(Expr::Prefix("return".into(), arm.clone())),
            ),
            // An arm binds names of its own, so its scope decides.
            Expr::Match(result, subject, arms) => Expr::Match(
                result.clone(),
                subject.clone(),
                arms.iter()
                    .map(|(pattern, arm)| {
                        let returned = |value: &Expr| {
                            Box::new(Expr::Prefix("return".into(), Box::new(value.clone())))
                        };
                        // The counter of an arm stays outermost.
                        let arm = match arm {
                            Expr::Cover(site, value) => Expr::Cover(*site, returned(value)),
                            value => *returned(value),
                        };
                        (pattern.clone(), arm)
                    })
                    .collect(),
            ),
            Expr::Try(attempt) => attempts::returned(attempt),
            _ => value.clone(),
        }
    }
    /// `Tree.Node` where `Tree` is an enum.
    fn names_variant(&self, scope: &Scope, callee: &Expr) -> bool {
        matches!(callee, Expr::Member(owner, _)
            if matches!(self.enum_of(scope, owner), Ok(Some(_))))
    }
    fn consume(&mut self, scope: &mut Scope, name: &str) -> Result<TypedValue, String> {
        // Recorded first, so that the graph shows a second move as well.
        if let (Some(audit), Some(binding)) = (&mut self.audit, scope.get(name)) {
            audit.take(binding);
        }
        if let Some(list) = self.take_targets(scope, name)? {
            return Ok(list);
        }
        let binding = Self::local(scope, name)?.clone();
        self.stays_kept(name, &binding)?;
        // The controls that are left may move to another name here. Everyone else
        // would expect the result too.
        if binding.task_result_consumed && !self.moves_controls {
            return Err(error("task result already consumed"));
        }
        // `take!` ends the use of a value too, such as a string or an int.
        if binding.access == Access::Copy
            && (self.signature.copy
                || matches!(
                    binding.ty,
                    Ty::Int
                        | Ty::Double
                        | Ty::Bool
                        | Ty::Text
                        | Ty::Enum(_)
                        | Ty::Data(_)
                        | Ty::Worker(_)
                        | Ty::ActorRef(_)
                ))
        {
            if self
                .capture_limit
                .is_some_and(|limit| binding.index < limit)
            {
                self.external_reads.insert(binding.index);
            }
            scope.get_mut(name).expect("checked binding").moved = true;
            self.record_exceptional_ownership(scope);
            return Ok(TypedValue::plain(binding.ty, Value::Local(binding.index)));
        }
        if !binding.ty.owner()
            || binding.access != Access::Own
            || !binding.moved_fields.is_empty()
            || self.temporary_loans.contains(&binding.index)
            || self
                .temporary_field_loans
                .iter()
                .any(|(root, _)| *root == binding.index)
            || self.lent_for_writing(binding.index, None)
            || scope.values().any(|other| other.borrows(binding.index))
        {
            return Err(error(format!("{TAKES_OWNER}: {name}")));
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
    /// `take! a.b` and `take! a.b.c`: moves a field out of an object that this
    /// callable owns. The field of the local that holds it counts as moved, so
    /// after `take! a.b.c` nothing in `a.b` can be used.
    fn take_field(
        &mut self,
        scope: &mut Scope,
        place: &Expr,
    ) -> Result<Option<TypedValue>, String> {
        let mut names = Vec::new();
        let mut root = place;
        while let Expr::Member(receiver, field) = root {
            names.push(field);
            root = receiver;
        }
        let Expr::Name(name) = root else {
            return Ok(None);
        };
        if names.is_empty() {
            return Ok(None);
        }
        let binding = Self::local(scope, name)?;
        let mut ty = binding.ty;
        if !matches!(ty, Ty::Class(_)) {
            return Ok(None);
        }
        let mut value = Value::Local(binding.index);
        let mut first = None;
        for name in names.into_iter().rev() {
            // Only an object that is held by one owner gives up its fields.
            let Ty::Class(class) = ty else {
                return Err(error("take requires a local owner place"));
            };
            let declaration = &self.declarations.classes[class];
            let (index, field) = declaration
                .fields
                .iter()
                .enumerate()
                .find(|(_, field)| field.name == *name)
                .ok_or_else(|| error("unknown moved field"))?;
            if !field.ty.owner()
                || (self.signature.owner != Some(class)
                    && !self.opens(field.public, declaration.unit))
            {
                return Err(error(
                    "field move requires exclusive disjoint owner projection",
                ));
            }
            first.get_or_insert((index, &field.name));
            ty = field.ty;
            value = Value::Field(class, index, Box::new(value));
        }
        let (index, field) = first.expect("a place with a field");
        if binding.moved_fields.contains(&index) {
            return Err(error(format!("E_MOVED: field {name}.{field} was moved")));
        }
        if binding.access != Access::Own
            || self.temporary_loans.contains(&binding.index)
            || self.lent_for_writing(binding.index, None)
            || self.temporary_field_loans.contains(&(binding.index, index))
            || scope.values().any(|other| other.borrows(binding.index))
        {
            return Err(error(
                "field move requires exclusive disjoint owner projection",
            ));
        }
        self.stays_kept(name, binding)?;
        if let Some(audit) = &mut self.audit {
            audit.unsupported("move of a part outside ownership graph profile");
        }
        scope
            .get_mut(name)
            .expect("checked binding")
            .moved_fields
            .insert(index);
        self.record_exceptional_ownership(scope);
        Ok(Some(TypedValue::owned(ty, value)))
    }
    /// Record that `place` is about to be written or lent for writing.
    fn audit_method_write(&mut self, scope: &Scope, callee: &Expr) {
        if let Expr::Member(receiver, _) = callee {
            self.audit_write(scope, receiver);
        }
    }
    fn audit_write(&mut self, scope: &Scope, place: &Expr) {
        if let Some(audit) = &mut self.audit
            && let Expr::Name(name) = place
            && let Some(binding) = scope.get(name)
        {
            audit.write(binding);
        }
    }
    /// Whether a call that is being written has `root` for writing, or a part
    /// of it that overlaps `field`.
    pub(super) fn lent_for_writing(&self, root: usize, field: Option<usize>) -> bool {
        self.temporary_exclusive.iter().any(|(owner, lent)| {
            *owner == root && (field.is_none() || lent.is_none() || *lent == field)
        })
    }
    /// The field of the local `root` that `place` is, or is inside of.
    fn part_of(&self, scope: &Scope, root: Option<usize>, place: &Expr) -> Option<usize> {
        let mut part = Self::first_value(place).0;
        while let Expr::Member(object, _) | Expr::Index(object, _) = part {
            if let Expr::Name(name) = object.as_ref() {
                if let Some((local, field)) = self.field_of_local(scope, part) {
                    return (root == Some(local)).then_some(field);
                }
                return Self::field_behind(scope, root, name);
            }
            part = object;
        }
        match part {
            Expr::Name(name) => Self::field_behind(scope, root, name),
            _ => None,
        }
    }
    /// The name of a loop over a field is a loan of that field.
    fn field_behind(scope: &Scope, root: Option<usize>, name: &str) -> Option<usize> {
        scope
            .get(name)
            .filter(|binding| root.is_some() && binding.loan_root == root)?
            .loan_field
    }
    /// Lends `place` for writing until the call ends. Of `local.field`, and of
    /// anything inside it, that is only the field. `fields` and
    /// `previous_reads` are the loans from before `place` was read.
    fn lend_place(
        &mut self,
        scope: &Scope,
        value: TypedValue,
        place: &Expr,
        previous_reads: &HashSet<usize>,
        fields: &HashSet<(usize, usize)>,
    ) -> Result<TypedValue, String> {
        let field = self.part_of(scope, value.root, place);
        if let Some(index) = field {
            self.temporary_field_loans.clone_from(fields);
            if let Some(audit) = &mut self.audit
                && let Some(root) = value.root
                && (fields
                    .iter()
                    .any(|(owner, lent)| *owner == root && *lent != index)
                    || scope
                        .values()
                        .any(|other| other.borrows(root) && other.loan_field.is_some()))
            {
                audit
                    .unsupported("write beside a lent field outside bounded ownership observation");
            }
        }
        self.acquire_field_write(scope, value, previous_reads, field)
    }
    fn acquire_write(
        &mut self,
        scope: &Scope,
        value: TypedValue,
        previous_reads: &HashSet<usize>,
    ) -> Result<TypedValue, String> {
        self.acquire_field_write(scope, value, previous_reads, None)
    }
    /// The same for a store into one `field` of the root, or into any part of
    /// it if that is `None`. Loans of its other fields do not matter.
    fn acquire_field_write(
        &mut self,
        scope: &Scope,
        mut value: TypedValue,
        previous_reads: &HashSet<usize>,
        field: Option<usize>,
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
        self.calling.writes(&value);
        if let Some(root) = value.root {
            if previous_reads.contains(&root)
                || self
                    .temporary_field_loans
                    .iter()
                    .any(|(owner, lent)| *owner == root && field.is_none_or(|field| field == *lent))
                || self.lent_for_writing(root, field)
                || scope
                    .values()
                    .filter(|other| other.borrows(root) && Some(other.index) != value.place)
                    .any(|other| {
                        field.is_none() || other.loan_field.is_none_or(|lent| Some(lent) == field)
                    })
            {
                return Err(error("E_BORROW: conflicting rooted mutable loan"));
            }
            self.temporary_loans.remove(&root);
            self.temporary_exclusive.insert((root, field));
        }
        if value.root == Some(RECEIVER)
            && let Some(effects) = &mut self.receiver_effects
        {
            effects.writes = true;
        }
        value.access = Access::Write;
        Ok(value)
    }
    /// The local that `place` names, if that is an object and not a loan of a
    /// part of another one.
    fn whole_local(scope: &Scope, place: &Expr) -> Option<usize> {
        let Expr::Name(name) = Self::first_value(place).0 else {
            return None;
        };
        let binding = scope.get(name)?;
        (matches!(binding.ty, Ty::Class(_)) && !binding.lends()).then_some(binding.index)
    }
    /// The local and the field of `local.field`.
    fn field_of_local(&self, scope: &Scope, place: &Expr) -> Option<(usize, usize)> {
        let Expr::Member(object, name) = Self::first_value(place).0 else {
            return None;
        };
        let root = Self::whole_local(scope, object)?;
        let Ty::Class(class) = self.local_types[root] else {
            return None;
        };
        let fields = &self.declarations.classes[class].fields;
        let field = fields.iter().position(|field| field.name == *name)?;
        Some((root, field))
    }
    /// `object`, if all that is lent for writing of it are fields other than
    /// `name`. Every other use of it is refused then, so nothing else can change
    /// that field meanwhile: a loop over `object.rows` may read and set it, and
    /// so may an argument of `object.rows.put(..)`. The second part is the loan
    /// that a read of the field makes, if it holds an object.
    fn beside_lent_fields(
        &mut self,
        scope: &Scope,
        object: &Expr,
        name: &str,
    ) -> Option<(TypedValue, Option<(usize, usize)>)> {
        let place = Expr::Member(Box::new(object.clone()), name.to_string());
        let (root, field) = self.field_of_local(scope, &place)?;
        let bound = scope
            .values()
            .filter(|other| other.borrows(root) && other.access == Access::Write)
            .map(|other| other.loan_field);
        let called = self.temporary_exclusive.iter();
        let mut lent = called
            .filter_map(|(owner, lent)| (*owner == root).then_some(*lent))
            .chain(bound)
            .peekable();
        lent.peek()?;
        if !lent.all(|lent| lent.is_some_and(|lent| lent != field)) {
            return None;
        }
        let owned = matches!(self.local_types[root], Ty::Class(class)
            if self.declarations.classes[class].fields[field].ty.owner());
        if !self.temporary_exclusive.is_empty()
            && let Some(audit) = &mut self.audit
        {
            audit.unsupported("read beside a lent field outside bounded ownership observation");
        }
        let owner = scope.values().find(|binding| binding.index == root)?;
        if self.capture_limit.is_some_and(|limit| root < limit) {
            self.external_reads.insert(root);
        }
        let mut value = TypedValue::borrowed(owner.ty, Value::Local(root));
        value.root = Some(root);
        value.place = Some(root);
        value.writable = owner.access == Access::Write
            || (owner.access == Access::Own && owner.flavor.writable());
        Some((value, owned.then_some((root, field))))
    }
    /// Values that a plain store can move. Handles with their own retirement
    /// rules (sockets, bytes, channels) are not.
    fn exchangeable(&self, ty: Ty) -> bool {
        match ty {
            Ty::Int
            | Ty::Double
            | Ty::Bool
            | Ty::Text
            | Ty::Enum(_)
            | Ty::Class(_)
            | Ty::Shared(_)
            | Ty::Function(_)
            | Ty::Worker(_)
            | Ty::Channel(_)
            // A stored task belongs to its scope, not to the place that holds it.
            | Ty::Future(_)
            | Ty::TaskFuture(_)
            | Ty::Owning(_) => true,
            Ty::Array(kind) => self.exchangeable(self.declarations.array_element(kind)),
            Ty::Product(_) => true,
            Ty::OwningProduct(id) => {
                let parts = self.declarations.product_types.borrow()[id].clone();
                parts.into_iter().all(|part| self.exchangeable(part))
            }
            Ty::Option(_) => self
                .declarations
                .sum_payload(ty, true)
                .is_ok_and(|payload| self.exchangeable(payload)),
            Ty::Result(_) => [true, false].into_iter().all(|side| {
                self.declarations
                    .sum_payload(ty, side)
                    .is_ok_and(|payload| payload == Ty::Void || self.exchangeable(payload))
            }),
            _ => false,
        }
    }
    fn mutable_field(
        &self,
        receiver: &TypedValue,
        name: &str,
        exchanged: bool,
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
            || !self.sees_field(class, field)
            || (field.ty.owner()
                && !(exchanged && self.replaceable(field.ty))
                && !matches!(field.ty, Ty::Array(kind) if !self.declarations.array_element(kind).owner()))
        {
            return Err(error(
                "field is private, fixed, or requires owned replacement lowering",
            ));
        }
        Ok((class, index, field.ty))
    }
    /// Reads the field `name` of `receiver`, an object of `class`.
    fn class_field(
        &self,
        receiver: TypedValue,
        class: usize,
        name: &str,
        moved: Option<&HashSet<usize>>,
        part: bool,
    ) -> Result<TypedValue, String> {
        let (index, field) = self.declarations.classes[class]
            .fields
            .iter()
            .enumerate()
            .find(|(_, field)| field.name == *name)
            .ok_or_else(|| error(format!("unknown field {name}")))?;
        if moved.is_some_and(|moved| moved.contains(&index)) {
            return Err(error("use after field move"));
        }
        if !self.sees_field(class, field) {
            return Err(error("private field"));
        }
        // The temporary object lives until the whole value has been read.
        let temporary = receiver.access == Access::Own || receiver.temporary;
        if temporary && field.ty.owner() && !part {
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
        value.temporary = temporary;
        if field.ty.owner() {
            value.root = receiver.root;
            value.place = receiver.place;
            value.writable =
                receiver.writable && field.writable_ref && !matches!(field.ty, Ty::Shared(_));
        }
        Ok(value)
    }
    /// The graph lends an array while the other values of its call are computed.
    fn lend_array(&mut self, array: &TypedValue) -> Option<usize> {
        let (audit, root) = (self.audit.as_mut()?, array.root?);
        let local = match array.value {
            Value::Local(local) => Some(local),
            _ => None,
        };
        let mark = audit.call_begin();
        audit.call_borrow(local, root, false);
        Some(mark)
    }
    fn array_lent(&mut self, lent: Option<usize>) {
        if let (Some(audit), Some(mark)) = (&mut self.audit, lent) {
            audit.call_end(mark, None, true);
        }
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
        let lent = self.lend_array(&array);
        let index = self.expression(scope, index)?.expect(Ty::Int, false)?;
        self.array_lent(lent);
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
    /// `to_string(value)` and `value.to_string()`.
    fn scalar_text(&mut self, value: TypedValue) -> Result<TypedValue, String> {
        if value.ty == Ty::Text {
            return Ok(value);
        }
        if !matches!(value.ty, Ty::Int | Ty::Double | Ty::Bool) {
            return Err(error("to_string requires scalar value"));
        }
        self.uses_text = true;
        self.uses_double_text |= value.ty == Ty::Double;
        Ok(TypedValue::plain(
            Ty::Text,
            Value::ToText(value.ty, Box::new(value.value)),
        ))
    }
    fn expression_expected(
        &mut self,
        scope: &mut Scope,
        expr: &Expr,
        expected: Option<Ty>,
    ) -> Result<TypedValue, String> {
        if let Expr::Prefix(marker, value) = expr
            && marker == "return"
        {
            let value = self.returned(scope, value);
            return self.expression_expected(scope, &value, expected);
        }
        if let Some(value) = self.open_variant(scope, expr, expected)? {
            return Ok(value);
        }
        if let Some(ty) = expected
            && let Some(value) = self.function_value(scope, expr, ty)?
        {
            return Ok(value);
        }
        if let (Expr::Task(None, body), Some(Ty::Future(at) | Ty::TaskFuture(at))) =
            (expr, expected)
        {
            let result = self.declarations.future_types.borrow()[at];
            return self.generic_task(scope, result, body);
        }
        if let Some(value) = self.cancelled_error(expr, expected) {
            return Ok(value);
        }
        if let (Expr::Call(callee, args), Some(Ty::Product(at) | Ty::OwningProduct(at))) =
            (expr, expected)
            && matches!(callee.as_ref(), Expr::Name(name) if name == "tuple")
        {
            self.builtin_as_written(callee);
            return self.tuple(scope, args, Some(at));
        }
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
            self.note_builtin(&format!("{variant}/1"), variant);
            let (ty, tag, payload) = if variant == "Some" {
                let (ty, payload) = match expected {
                    Some(ty @ Ty::Option(_)) => {
                        let element = self.declarations.sum_payload(ty, true)?;
                        (
                            ty,
                            self.expression_expected(scope, payload, Some(element))
                                .map(|value| self.share_copy_sum(value))?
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
                        let value = self.share_copy_sum(value);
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
                    .expression_expected(scope, payload, Some(element))
                    .map(|value| self.share_copy_sum(value))?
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
                    self.expression_expected(scope, item, Some(element))
                        .map(|value| self.share_copy_sum(value))?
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
        if let Expr::Try(attempt) = expr {
            return self.try_expression(scope, attempt, expected);
        }
        if let Expr::Arm(before, arm) = expr {
            return self.value_arm_block(scope, before, arm, expected);
        }
        if let Expr::Choose(condition, yes, no) = expr
            && expected.is_some()
        {
            return self.choose_expected(scope, condition, yes, no, expected);
        }
        let value = self.expression(scope, expr)?;
        if let Some(expected) = expected {
            // A row stands for its object as long as it is only borrowed.
            if let (Ty::Row(row), Ty::Class(class)) = (value.ty, expected)
                && row == class
            {
                return Ok(value);
            }
            // Whoever asked decides whether the handle may stay here, as for a task.
            if fresh_task_as_future(&value, expected) {
                return Ok(value);
            }
            self.coerce(value, expected)
        } else {
            Ok(value)
        }
    }
    /// The arm's bindings end with the arm, so its value may not borrow from them.
    fn value_arm_block(
        &mut self,
        scope: &mut Scope,
        before: &[Stmt],
        arm: &Expr,
        expected: Option<Ty>,
    ) -> Result<TypedValue, String> {
        if let Some(audit) = &mut self.audit
            && audit.pending() > 0
        {
            // The arm's statements would end what the whole one still holds.
            audit.unsupported("statements inside an argument outside ownership graph profile");
        }
        let mut inner = scope.clone();
        let first = self.locals;
        let code = self.arm_bindings(&mut inner, before, arm)?;
        let value = self.value_arm(&mut inner, arm, expected, &None)?;
        if value.root.is_some_and(|root| root >= first) {
            return Err(error(
                "E_LIFETIME: the value of an if arm cannot borrow a binding of that arm",
            ));
        }
        if let Some(audit) = &mut self.audit {
            audit.leave_scope(&inner, scope);
        }
        Self::merge_moves(scope, &inner);
        Ok(TypedValue {
            value: Value::Block(code, Box::new(value.value)),
            ..value
        })
    }
    fn choose_expected(
        &mut self,
        scope: &mut Scope,
        condition: &Expr,
        yes: &Expr,
        no: &Expr,
        expected: Option<Ty>,
    ) -> Result<TypedValue, String> {
        let after = self.value_needs.take();
        let condition = self.expression(scope, condition)?.expect(Ty::Bool, false)?;
        let mut alternate = scope.clone();
        let paths = self.audit.as_mut().map(|audit| {
            let moves = audit.pending();
            let (yes, no) = audit.split();
            audit.enter(yes);
            (moves, no)
        });
        let mut loans = ArmLoans::before(self);
        let taken = self.state_taken.clone();
        let yes = self.value_arm(scope, yes, expected, &after)?;
        loans.next_arm(self);
        let yes_taken = std::mem::replace(&mut self.state_taken, taken);
        let yes_end = match (&mut self.audit, paths) {
            (Some(audit), Some((moves, no))) => {
                let end = audit.leave_value(moves);
                audit.enter(no);
                end
            }
            _ => None,
        };
        let no = self.value_arm(&mut alternate, no, expected.or(Some(yes.ty)), &after)?;
        if let (Some(audit), Some((moves, _))) = (&mut self.audit, paths) {
            let no_end = audit.leave_value(moves);
            audit.join(yes_end, no_end);
        }
        loans.after(self, yes.ty);
        let no_taken = std::mem::take(&mut self.state_taken);
        self.join_state_taken(yes_taken, false, no_taken, false)?;
        if yes.ty != no.ty
            || yes.access != no.access
            || (yes.ty.owner() && yes.access != Access::Own && yes.root != no.root)
        {
            return Err(error("conditional expression type/ownership mismatch"));
        }
        if matches!(yes.ty, Ty::Row(_)) {
            return Err(error(
                "E_INVERTED_CHOICE: choose the row index, then read that row",
            ));
        }
        self.check_request_join(scope, scope, &alternate)?;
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
            temporary: yes.temporary || no.temporary,
            value: Value::Choose(Box::new(condition), Box::new(yes.value), Box::new(no.value)),
        })
    }
    /// `Integer` names the built-in module, not something this unit declares.
    fn builtin_integer(&self, receiver: &Expr) -> bool {
        let unit = self.signature.unit;
        matches!(receiver, Expr::Name(module) if module == "Integer")
            && !self.declarations.units[unit]
                .imports
                .contains_key("Integer")
            && !self
                .declarations
                .class_names
                .contains_key(&(unit, "Integer".into()))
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
            // `Poll<int>.Pending`, or `Poll.Pending` before its type is known.
            Expr::Member(owner, _)
                if matches!(owner.as_ref(), Expr::Type(_))
                    || inference::open_site(owner).is_some() =>
            {
                true
            }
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
            Stmt::Set(place, rhs) => {
                matches!(Self::first_value(place).0, Expr::Member(receiver, _)
                    if matches!(receiver.as_ref(), Expr::Name(binding) if binding == name))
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

    /// Whether an expression gives a loan, also as an arm of a conditional or a match.
    /// A guard gives out copies only, even of a type for which a loan would be a copy.
    fn writes_loan(expr: &Expr) -> bool {
        match expr {
            Expr::Prefix(op, _) => matches!(op.as_str(), "borrow!" | "borrow! mut"),
            Expr::Choose(_, yes, no) => Self::writes_loan(yes) || Self::writes_loan(no),
            Expr::Match(_, _, arms) => arms.iter().any(|(_, arm)| Self::writes_loan(arm)),
            Expr::Cover(_, value) => Self::writes_loan(value),
            _ => false,
        }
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
        if result.is_some_and(Self::writes_loan) {
            return Err(error("critical state arm cannot leak borrowed state"));
        }
        let effects = self.state_effects();
        if (write && !effects.1) || (!write && !effects.0) {
            return Err(error("critical state loan lacks the declared effect"));
        }
        self.state_guard = Some((name.to_owned(), write));
        self.state_taken.clear();
        let lowered = (|| {
            let mut guard_scope = scope.clone();
            let needs = self.needs.clone();
            let (body, returned) = self.argument_block(&mut guard_scope, body, needs)?;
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
                    | Ty::Double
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
            let (mut instructions, after) = self.bind_state_owners()?;
            let (body, output) = self.close_state_loan(body, after, ty, output.value)?;
            instructions.extend(body);
            let value = Value::StateGuard(instructions, Box::new(output));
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
        if selected.public != Visibility::Public || selected.ty != Ty::Int {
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
        Self::no_rows(&actuals)?;
        Ok(Some(TypedValue::plain(
            Ty::Int,
            Value::Field(class, field_index, Box::new(Value::Call(index, actuals))),
        )))
    }
    fn expression(&mut self, scope: &mut Scope, expr: &Expr) -> Result<TypedValue, String> {
        if !matches!(expr, Expr::Member(..) | Expr::Index(..)) {
            return self.expression_context(scope, expr, false);
        }
        let reads = self.temporary_loans.clone();
        let fields = self.temporary_field_loans.clone();
        let value = self.expression_context(scope, expr, false)?;
        if value.access == Access::Copy
            && matches!(
                value.ty,
                Ty::Int | Ty::Double | Ty::Bool | Ty::Text | Ty::Enum(_)
            )
        {
            // The value was read. Nothing holds the objects that it came from, so
            // `c.x + c.grow()` may change `c`.
            self.temporary_loans = reads;
            self.temporary_field_loans = fields;
        }
        Ok(value)
    }

    /// Does the ownership graph show this call of a member in full? A method of a
    /// local object lends the receiver, and `call_arguments` shows the rest.
    /// `name.send(value)` lends nothing, and the value is a move, a new object or
    /// plain data. Anything else must have plain data only.
    fn records_method(&self, scope: &Scope, callee: &Expr, args: &[Expr]) -> bool {
        let Expr::Member(receiver, method) = callee else {
            return false;
        };
        let plain = args.iter().all(|arg| Self::plain_argument(scope, arg));
        let Expr::Name(name) = receiver.as_ref() else {
            return plain && Self::plain_argument(scope, receiver);
        };
        match scope.get(name).map(|local| local.ty) {
            Some(Ty::Class(class)) => {
                args.is_empty()
                    || self.declarations.method_names.contains_key(&(
                        class,
                        method.clone(),
                        args.len(),
                    ))
            }
            Some(Ty::ActorRef(_)) if method == "send" => match args {
                [Expr::Name(value)] => scope.get(value).is_some_and(|value| !value.ty.owner()),
                args => args.len() == 1,
            },
            Some(Ty::Text) => args.iter().all(|arg| Self::gives_plain_data(scope, arg)),
            Some(Ty::Array(_)) => matches!(
                method.as_str(),
                "get" | "get_copy" | "set" | "add" | "push" | "pop" | "size" | "length"
            ),
            Some(ty) => plain && !ty.owner(),
            None if matches!(name.as_str(), "stdio" | "Integer" | "Double") => {
                args.iter().all(|arg| Self::gives_plain_data(scope, arg))
            }
            None => plain,
        }
    }
    /// An argument of a function that takes plain data only. What it contains
    /// shows its own uses, so this must not be an owner that the call itself uses.
    fn gives_plain_data(scope: &Scope, value: &Expr) -> bool {
        match value {
            Expr::Name(_) => Self::plain_argument(scope, value),
            Expr::Prefix(op, _) => {
                !op.starts_with("borrow!") && !matches!(op.as_str(), "mut" | "take!")
            }
            _ => true,
        }
    }
    /// Is this clearly a value that owns and borrows nothing?
    fn plain_argument(scope: &Scope, value: &Expr) -> bool {
        match value {
            Expr::Int(_) | Expr::Double(_) | Expr::Bool(_) | Expr::Text(_) => true,
            Expr::Binary(_, left, right) => {
                Self::plain_argument(scope, left) && Self::plain_argument(scope, right)
            }
            Expr::Prefix(op, value) => {
                matches!(op.as_str(), "!" | "not" | "-") && Self::plain_argument(scope, value)
            }
            Expr::Name(name) => scope.get(name).is_some_and(|local| !local.ty.owner()),
            Expr::Cover(_, value) => Self::plain_argument(scope, value),
            _ => false,
        }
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
        let shown = self.audit.is_none()
            || !matches!(expr, Expr::Call(callee, args) if !self.records_method(scope, callee, args));
        if let Some(audit) = &mut self.audit {
            audit.source_node();
            if !matches!(
                expr,
                Expr::Int(_)
                    | Expr::Double(_)
                    | Expr::Bool(_)
                    | Expr::Text(_)
                    | Expr::Name(_)
                    | Expr::Member(..)
                    | Expr::Index(..)
                    | Expr::Call(..)
                    | Expr::Variant(..)
                    | Expr::Cover(..)
                    | Expr::Sleep(..)
                    | Expr::New(..)
                    | Expr::Prefix(..)
                    | Expr::Binary(..)
                    | Expr::Task(..)
                    | Expr::Spawn(..)
                    | Expr::StateGuard(..)
                    | Expr::IsError(..)
                    | Expr::Caught(..)
                    | Expr::Choose(..)
                    | Expr::Match(..)
                    | Expr::Arm(..)
                    | Expr::Try(..)
            ) {
                audit.unsupported("expression outside bounded ownership observation");
            }
            if let Expr::Prefix(op, _) = expr
                && !matches!(
                    op.as_str(),
                    "borrow!"
                        | "borrow! mut"
                        | "mut"
                        | "take!"
                        | "await"
                        | FINISH
                        | "copy!"
                        | "stop!"
                        | "trap!"
                        | "trap"
                        | "trap!?"
                        | "!"
                        | "not"
                        | "-"
                )
            {
                audit.unsupported("prefix outside bounded ownership observation");
            }
            if let Expr::Call(callee, _) = expr
                && !matches!(callee.as_ref(), Expr::Name(_))
                && !matches!(callee.as_ref(), Expr::Member(receiver, method) if matches!(receiver.as_ref(), Expr::Name(name) if name == "process") && method == "sleep_async")
                && !shown
            {
                audit.unsupported("call outside bounded ownership observation");
            }
        }
        if let Expr::Call(callee, args) = expr
            && let Some((callee, site)) = inference::open_site(callee)
        {
            return self.open_call(scope, callee, site, args);
        }
        if let Some(value) = self.open_variant(scope, expr, None)? {
            return Ok(value);
        }
        if let Some(value) = self.struct_literal(scope, expr)? {
            return Ok(value);
        }
        if let Some(value) = self.enum_literal(scope, expr)? {
            return Ok(value);
        }
        let result = match expr {
            Expr::Match(..) | Expr::Arm(..) | Expr::Try(..) => {
                return self.expression_expected(scope, expr, None);
            }
            Expr::Type(_) | Expr::Generic(..) => {
                return Err(error("a generic type is not a value"));
            }
            Expr::Cover(..) => return Err(error("a counter is not a value")),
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
            Expr::Variant(..) => unreachable!("resolved field literal"),
            Expr::Int(n) => TypedValue::plain(Ty::Int, Value::Int(*n)),
            Expr::Double(bits) => TypedValue::plain(Ty::Double, Value::Int(*bits)),
            Expr::Bool(n) => TypedValue::plain(Ty::Bool, Value::Int(i64::from(*n))),
            Expr::Text(s) => TypedValue::plain(Ty::Text, Value::Text(s.clone())),
            Expr::Spawn(actor, args, capacity, selection) => {
                return self.generic_spawn(scope, actor, args, *capacity, *selection);
            }
            Expr::PipeBuffer(..) => {
                return Err(error("buffer must be connected into a typed actor pipe"));
            }
            Expr::Task(Some(ty), body) => {
                let result = self.declarations.resolve_type(self.signature.unit, ty)?;
                return self.generic_task(scope, result, body);
            }
            Expr::Task(None, body) => {
                if returns_value(body) {
                    return Err(error(
                        "E_TASK_RETURN_TYPE: write the result type of this task, as in task<int> { … }, or give it to a Future<T>",
                    ));
                }
                return self.generic_task(scope, Ty::Void, body);
            }
            Expr::ChannelNew(ty, capacity) => return self.cli_channel_new(scope, ty, capacity),
            Expr::TryChannelWrite(channel, value) => {
                return self.cli_try_channel_write(scope, channel, value);
            }
            Expr::StartChannelWrite(channel, value) => {
                return self.start_channel_write(scope, channel, value);
            }
            Expr::List(_) => return Err(error("a list literal needs a declared Array type here")),
            Expr::Function(syntax) => return self.lambda(scope, syntax, None),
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
                    if matches!(local.ty, Ty::Row(_)) {
                        return Err(error(
                            "E_INVERTED_ESCAPE: a task cannot capture a stored row",
                        ));
                    }
                    self.external_reads.insert(local.index);
                }
                let place = match local.ty {
                    Ty::Row(_) => Self::bound_row(local.index),
                    _ => Value::Local(local.index),
                };
                let mut value = TypedValue::borrowed(local.ty, place);
                if local.ty.owner() {
                    let root = local.loan_root.unwrap_or(local.index);
                    if self.lent_for_writing(root, local.loan_field)
                        || scope.values().any(|other| {
                            other.borrows(root)
                                && other.access == Access::Write
                                && other.index != local.index
                        })
                    {
                        return Err(error("E_BORROW: read conflicts with exclusive object loan"));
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
                let reads = self.temporary_loans.clone();
                let part = std::mem::take(&mut self.reads_part);
                if let Some(value) = self.named_lifetime_projection(scope, receiver, name)? {
                    self.note_property(None, name);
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
                    let binding = binding.clone();
                    if let Some(root) = binding.loan_root {
                        self.temporary_loans.insert(root);
                    }
                    return self.enum_case_member(id, ordinal, &binding, name);
                }
                if let Some(value) = self.pipe_mail_member(scope, receiver, name, false)? {
                    self.note_property(None, name);
                    return Ok(value);
                }
                if let Some(value) = self.old_state(receiver, name)? {
                    self.note_property(None, name);
                    return Ok(value);
                }
                if let Some(value) = self.mail_member(scope, receiver, name, false)? {
                    self.note_property(None, name);
                    return Ok(value);
                }
                if let Some((index, ty, mutable)) = self.state_member(receiver, name)? {
                    self.note_property(None, name);
                    if self
                        .signature
                        .actor
                        .is_some_and(|id| self.declarations.actors[id].owned_state())
                    {
                        return self.generic_state_read(scope, index, ty, mutable);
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
                if let Expr::Name(module) = receiver.as_ref()
                    && !scope.contains_key(module)
                    && self.declarations.units[self.signature.unit]
                        .imports
                        .contains_key(module)
                {
                    return Err(error(format!(
                        "E_UNBOUND: {module} has no constant {name} that this file may use"
                    )));
                }
                let direct = if let Expr::Name(local) = receiver.as_ref() {
                    Self::local(scope, local)
                        .ok()
                        .filter(|b| matches!(b.ty, Ty::Class(_)))
                        .cloned()
                } else {
                    None
                };
                let receiver = if let Some((object, lent)) =
                    self.beside_lent_fields(scope, receiver, name)
                {
                    self.temporary_field_loans.extend(lent);
                    object
                } else if let Some(binding) = &direct
                    && !binding.moved_fields.is_empty()
                {
                    let root = binding.loan_root.unwrap_or(binding.index);
                    if self.lent_for_writing(root, None)
                        || scope.values().any(|other| {
                            other.borrows(root)
                                && other.access == Access::Write
                                && other.index != binding.index
                        })
                    {
                        return Err(error("E_BORROW: read conflicts with exclusive object loan"));
                    }
                    self.temporary_loans.insert(root);
                    let mut value = TypedValue::borrowed(binding.ty, Value::Local(binding.index));
                    value.root = Some(root);
                    value.place = Some(binding.index);
                    value.writable = binding.access == Access::Write
                        || (binding.access == Access::Own && binding.flavor.writable());
                    value
                } else {
                    self.reads_part = matches!(receiver.as_ref(), Expr::Member(..));
                    let receiver = self.expression(scope, receiver);
                    self.reads_part = false;
                    receiver?
                };
                self.note_property(Some(receiver.ty), name);
                if self.extension(receiver.ty, name).is_some() {
                    return Err(error(format!(
                        "E_UNSUPPORTED: an extension is not a value; call {name}(...) or write a lambda"
                    )));
                }
                if receiver.ty.http_receiver() {
                    return self.http_member(receiver, name);
                }
                if let Ty::Row(class) = receiver.ty {
                    return self.row_field(receiver, class, name);
                }
                if self.declarations.stored_rows(receiver.ty).is_some() && name == "size" {
                    return self.store_size(receiver);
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
                if matches!(receiver.ty, Ty::Array(_))
                    && (name == "size"
                        || name == "length" && self.declarations.is_list(receiver.ty))
                {
                    self.uses_arrays = true;
                    // The number is known then, and the list free again.
                    self.temporary_loans = reads;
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
                    Ty::Error | Ty::ErrorClass(_) | Ty::IoError | Ty::DbError | Ty::SendError
                ) {
                    if let Ty::ErrorClass(class) = receiver.ty
                        && let Some(field) = self.error_field(class, name, &receiver.value)?
                    {
                        return Ok(field);
                    }
                    let (field, ty) = match name.as_str() {
                        "code" => (0, Ty::Int),
                        "message" => (1, Ty::Text),
                        _ => return Err(error("unknown Error field")),
                    };
                    let schema = match receiver.ty {
                        Ty::IoError => IO_ERROR_SCHEMA,
                        Ty::DbError => DB_ERROR_SCHEMA,
                        Ty::SendError => SEND_ERROR_SCHEMA,
                        _ => ERROR_SCHEMA,
                    };
                    let read = Value::Field((schema - 1) as usize, field, Box::new(receiver.value));
                    return Ok(TypedValue::plain(
                        ty,
                        if schema == ERROR_SCHEMA && field == 0 {
                            Self::error_code(read)
                        } else {
                            read
                        },
                    ));
                }
                if receiver.ty == Ty::RequestError {
                    // The record begins with whether the send or the answer failed.
                    let (field, ty) = match name.as_str() {
                        "code" => (1, Ty::Int),
                        "message" => (2, Ty::Text),
                        _ => {
                            return Err(error(
                                "E_TYPE: RequestError has only the members code and message",
                            ));
                        }
                    };
                    let record = (REQUEST_ERROR_SCHEMA - 1) as usize;
                    let read = Value::Field(record, field, Box::new(receiver.value));
                    return Ok(TypedValue::plain(ty, read));
                }
                let class = match receiver.ty {
                    Ty::Class(id) | Ty::Shared(id) => id,
                    _ => return Err(error("field receiver must be nominal")),
                };
                let moved = direct.as_ref().map(|binding| &binding.moved_fields);
                self.class_field(receiver, class, name, moved, part)?
            }
            Expr::Index(array, index) => {
                let array = self.expression(scope, array)?;
                if let Some(audit) = &mut self.audit
                    && !matches!(array.ty, Ty::Array(_))
                {
                    audit.unsupported("row or tuple part outside bounded ownership observation");
                }
                if let Ty::Product(product) | Ty::OwningProduct(product) = array.ty {
                    self.tuple_index(scope, array, product, index)?
                } else if let Some(class) = self.declarations.stored_rows(array.ty) {
                    let index = self.expression(scope, index)?.expect(Ty::Int, false)?;
                    self.row_place(array, class, index, true)?
                } else {
                    self.array_get(scope, array, index, true)?
                }
            }
            Expr::IsError(name, ty) => self.is_error(scope, name, ty)?,
            Expr::Caught(name, ty) => self.caught(scope, name, ty.as_ref())?,
            Expr::New(written, arguments) => {
                let ty = self
                    .declarations
                    .resolve_type(self.signature.unit, written)?;
                if matches!(ty, Ty::Array(_)) {
                    if !arguments.is_empty() {
                        return Err(error("Array constructor requires no arguments"));
                    }
                    self.note_builtin("Array.constructor/0", "Array.constructor");
                    self.uses_arrays = true;
                    return Ok(TypedValue::owned(ty, Value::ArrayNew(Vec::new())));
                }
                if ty == Ty::Error {
                    let [message] = arguments.as_slice() else {
                        return Err(error("Error constructor requires one String"));
                    };
                    self.note_builtin("Error.constructor/1", "Error.constructor");
                    let message = self.expression(scope, message)?.expect(Ty::Text, false)?;
                    return Ok(TypedValue::owned(
                        ty,
                        Value::Product(ERROR_SCHEMA, vec![Value::Int(0), message]),
                    ));
                }
                if let Ty::ErrorClass(class) = ty {
                    let value = self.new_error(scope, class, arguments)?;
                    self.note_built(written, ty, self.error_fields(class, arguments.len()));
                    return Ok(value);
                }
                let Ty::Class(class) = ty else {
                    return Err(error("new requires nominal class"));
                };
                if let Some(constructor) = self.declarations.constructors.get(&class).copied() {
                    let signature = &self.declarations.functions[constructor];
                    // Like a function, a constructor without `pub` belongs to its module.
                    let own_module = signature.unit == self.signature.unit
                        && !self.declarations.class_only_constructors.contains(&class);
                    if !self.opens(signature.public, signature.unit)
                        && !own_module
                        && self.signature.owner != Some(class)
                    {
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
                    let value = self.row_call(constructor, values, None)?;
                    return Ok(TypedValue::owned(ty, value));
                }
                if self.declarations.classes[class].value_type {
                    let name = &self.declarations.classes[class].name;
                    return Err(error(format!(
                        "E_STRUCT: {name} is a struct; build it with {name} {{ field: value }}"
                    )));
                }
                let fields = self.declarations.classes[class].fields.clone();
                let expected = fields.iter().filter(|f| f.init.is_none()).count();
                if arguments.len() != expected {
                    return Err(error("constructor arity mismatch"));
                }
                let given = fields.iter().filter(|field| field.init.is_none());
                let given = given.map(|field| Some(field.name.clone())).collect();
                self.note_built(written, ty, given);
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
                            // It has also admitted only literals, `None`, channels,
                            // variants of an enum and objects of the same file.
                            _ => self.expression_expected(scope, &initial, Some(field.ty))?,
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
                    if self.mail_actor().is_some() && self.state_guard.is_some() {
                        let inner = self.expression(scope, operand)?;
                        return self
                            .copied_state(inner, true)?
                            .ok_or_else(|| error("copy!! copies an object of the actor's state"));
                    }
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
                "await" => {
                    self.require_suspendable_cleanup()?;
                    return self.await_value(scope, operand);
                }
                FINISH => {
                    self.require_suspendable_cleanup()?;
                    return self.finish_call(scope, operand);
                }
                "readch" => return self.cli_read(scope, operand),
                "try readch" => return self.cli_try_read(scope, operand),
                "nb readch" => return self.start_channel_read(scope, operand),
                "stop!" => return self.generic_stop(scope, operand),
                "trap!" | "trap" | "trap!?" => {
                    let preserve = op == "trap!?";
                    let value = self.expression(scope, operand)?;
                    if let Value::Cli(CliOp::ThreadRun, args) = value.value {
                        let ty = self.declarations.result_type(value.ty, Ty::Error);
                        return Ok(self.cli_value(
                            ty,
                            CliOp::ThreadRunResult(Declarations::sum_schema(ty).unwrap()),
                            args,
                        ));
                    }
                    if let Value::Cli(CliOp::ChannelTryRead(option), args) = value.value {
                        self.uses_text = true;
                        let ty = self.declarations.result_type(value.ty, Ty::Error);
                        let read = self.cli_value(
                            ty,
                            CliOp::ChannelTryReadResult(option, self.trapped_schema(value.ty)),
                            args,
                        );
                        return self.trapped(value.ty, read.value, preserve);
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
                    self.uses_text = true;
                    if !matches!(value.value, Value::Await(..)) {
                        return self.trap_call(value, preserve);
                    }
                    function::stays_here(value.ty)?;
                    let wrapped = self.trapped_schema(value.ty);
                    return self.trapped(
                        value.ty,
                        Value::TrapAwait(wrapped, Box::new(value.value)),
                        preserve,
                    );
                }
                "take!" => {
                    if let Expr::Member(receiver, name) = operand.as_ref()
                        && let Some(value) = self.pipe_mail_member(scope, receiver, name, true)?
                    {
                        return Ok(value);
                    }
                    if let Expr::Member(receiver, name) = operand.as_ref()
                        && let Some(value) = self.mail_member(scope, receiver, name, true)?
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
                    if let Some(value) = self.take_field(scope, operand)? {
                        return Ok(value);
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
                    // Lending a value, such as a string, gives a value.
                    if inner.access == Access::Copy && !inner.ty.owner() {
                        return Ok(inner);
                    }
                    inner.access = Access::Read;
                    inner.writable = false;
                    inner
                }
                "borrow! mut" | "mut" => {
                    let before = self.temporary_loans.clone();
                    let fields = self.temporary_field_loans.clone();
                    let inner = self.expression(scope, operand)?;
                    self.audit_write(scope, operand);
                    self.lend_place(scope, inner, operand, &before, &fields)?
                }
                "copy!" => {
                    let inner = self.expression(scope, operand)?;
                    if self.declarations.copy_sum(inner.ty) {
                        self.share_copy_sum(inner)
                    } else if inner.ty.owner() {
                        if let Some(copy) = self.copied_state(inner, false)? {
                            return Ok(copy);
                        }
                        return Err(error("object copy requires typed copy lowering"));
                    } else {
                        inner
                    }
                }
                "!" | "not" => TypedValue::plain(
                    Ty::Bool,
                    Value::Unary(
                        Unary::Not,
                        Box::new(self.expression(scope, operand)?.expect(Ty::Bool, false)?),
                    ),
                ),
                "-" => {
                    let inner = self.expression(scope, operand)?;
                    if inner.ty == Ty::Double {
                        double::negate(inner)
                    } else {
                        let value = Box::new(inner.expect(Ty::Int, false)?);
                        TypedValue::plain(Ty::Int, Value::Unary(Unary::Negate, value))
                    }
                }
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
                if double::applies(op, lhs.ty, rhs.ty) {
                    return double::binary(op, lhs, rhs);
                }
                // Two channels can be compared whatever they carry: it asks whether they
                // are one channel.
                let channels = matches!((lhs.ty, rhs.ty), (Ty::Channel(_), Ty::Channel(_)));
                if lhs.ty != rhs.ty && !channels {
                    return Err(error("binary operand type mismatch"));
                }
                if matches!(lhs.ty, Ty::Owning(_)) {
                    return Err(error(
                        "E_EQUALITY: an enum that holds an object, an array or itself cannot be compared yet; use match",
                    ));
                }
                if let ("==" | "eq" | "!=" | "neq", Ty::Data(id)) = (op.as_str(), lhs.ty) {
                    let equal = matches!(op.as_str(), "==" | "eq");
                    return self.enum_equality(id, equal, lhs.value, rhs.value);
                }
                let (operation, ty) = match (op.as_str(), lhs.ty) {
                    ("is", Ty::Shared(_)) => (Binary::Eq, Ty::Bool),
                    ("==" | "eq", Ty::Int | Ty::Bool | Ty::Enum(_) | Ty::Channel(_)) => {
                        (Binary::Eq, Ty::Bool)
                    }
                    ("!=" | "neq", Ty::Int | Ty::Bool | Ty::Enum(_) | Ty::Channel(_)) => {
                        (Binary::Ne, Ty::Bool)
                    }
                    ("==" | "eq", Ty::Text) => (Binary::TextEq, Ty::Bool),
                    ("!=" | "neq", Ty::Text) => (Binary::TextNe, Ty::Bool),
                    ("+", Ty::Text) => (Binary::Concat, Ty::Text),
                    ("+", Ty::Int) => (Binary::Add, Ty::Int),
                    ("-", Ty::Int) => (Binary::Sub, Ty::Int),
                    ("*", Ty::Int) => (Binary::Mul, Ty::Int),
                    ("&", Ty::Int) => (Binary::BitAnd, Ty::Int),
                    ("|", Ty::Int) => (Binary::BitOr, Ty::Int),
                    ("^^", Ty::Int) => (Binary::BitXor, Ty::Int),
                    ("^^" | "xor", Ty::Bool) => (Binary::Ne, Ty::Bool),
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
            Expr::Sleep(duration) if self.signature.actor.is_none() => {
                // A wait is never early, so part of a millisecond counts as one.
                let milliseconds = Expr::Int((duration + 999_999) / 1_000_000);
                return self.plain_sleep(scope, milliseconds);
            }
            Expr::Sleep(duration) => {
                if !self.can_suspend() || self.state_guard.is_some() {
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
            Expr::Call(callee, args)
                if args.len() == 1
                    && matches!(callee.as_ref(), Expr::Name(name) if name == "sleep"
                        && !scope.contains_key(name)
                        && !self.declares_function(name, 1)) =>
            {
                if self.signature.actor.is_some() {
                    return Err(error("timer requires an explicit duration unit"));
                }
                return self.plain_sleep(scope, args[0].clone());
            }
            Expr::Call(callee, args) => {
                // Inside an actor the name is the actor's own guard. A call that
                // is not one is an error, not a function outside the actor.
                if self.signature.actor.is_some()
                    && matches!(callee.as_ref(), Expr::Name(name) if name == "handle_state")
                {
                    return Err(error(
                        "E_ACTOR_STATE_GUARD: use handle_state(critical-read |s| -> ...) or handle_state(critical-write |s| -> { ... })",
                    ));
                }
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
                let public = self.declarations.classes[class].public;
                if !self
                    .declarations
                    .admits((*unit, name, None), current, public)
                {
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
        if !generic
            && !matches!(
                result_ty,
                Ty::Void | Ty::Bool | Ty::Int | Ty::Double | Ty::Text
            )
        {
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
                || (param.loan != Loan::Default || param.rebind)
                    && !(generic && Self::moves_in(param))
            {
                return Err(error(
                    "native actor member currently requires scalar parameters",
                ));
            }
            let value = self
                .expression_expected(scope, arg, Some(ty))
                .map(|value| self.share_copy_sum(value))?
                .expect(ty, ty.owner())?;
            self.declarations
                .note_parameter(self.signature.unit, &member.body, &param.name, ty);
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
        let enclosing = self.site;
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
            // The result is part of the last statement.
            let last = body.iter().rev().find_map(|statement| match statement {
                Stmt::Cover(site) => Some(*site),
                _ => None,
            });
            self.site = last.or(self.site);
            let result = result.map(|value| self.returned(&member_scope, &value));
            let value = match result {
                Some(value) => self
                    .expression_expected(&mut member_scope, &value, Some(result_ty))
                    .map(|value| self.share_copy_sum(value))?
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
        self.site = enclosing;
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
        let outer = std::mem::take(&mut self.calling);
        let value = self.checked_call(scope, callee, args, immediately_awaited);
        let found = std::mem::replace(&mut self.calling, outer);
        if value.is_ok() {
            self.note_call(callee, args.len(), found);
        }
        value
    }
    fn checked_call(
        &mut self,
        scope: &mut Scope,
        callee: &Expr,
        args: &[Expr],
        immediately_awaited: bool,
    ) -> Result<TypedValue, String> {
        let unit = self.signature.unit;
        // Resolve the family before free functions or builtins. A lexical callable
        // wins, while another local of that name prevents implicit receiver lookup.
        // Use the explicit member path for visibility, loans and write inference.
        if let Expr::Name(name) = callee
            && self.signature.instance_receiver
            && let Some(class) = self.signature.owner
            && self
                .declarations
                .method_families
                .contains(&(class, name.clone()))
        {
            if let Some(local) = scope.get(name) {
                if !matches!(local.ty, Ty::Function(_) | Ty::Worker(_)) {
                    return Err(error(format!("local '{name}' shadows an instance method")));
                }
            } else {
                if !self
                    .declarations
                    .method_names
                    .contains_key(&(class, name.clone(), args.len()))
                {
                    return Err(error(format!("unknown method or arity {name}")));
                }
                let receiver = Expr::Name(self.signature.params[RECEIVER].name.clone());
                let member = Expr::Member(Box::new(receiver), name.clone());
                return self.call(scope, &member, args, immediately_awaited);
            }
        }
        // A completed ordinary call cannot retain a caller-side argument loan.
        // Preserve any earlier enclosing-expression loans and only release
        // the new receiver/argument loans after a non-borrowed result.
        let enclosing_reads = self.temporary_loans.clone();
        let enclosing_fields = self.temporary_field_loans.clone();
        let enclosing_writes = self.temporary_exclusive.clone();
        if let Some((step, args)) = self.protocol_call(scope, callee, args)? {
            return self.call(scope, &step, &args, immediately_awaited);
        }
        let function_value = match callee {
            Expr::Name(name) => scope
                .get(name)
                .is_some_and(|binding| matches!(binding.ty, Ty::Function(_) | Ty::Worker(_))),
            Expr::Call(..) | Expr::Index(..) => true,
            _ => false,
        };
        if function_value {
            let receiver = self.expression(scope, callee)?;
            if matches!(receiver.ty, Ty::Worker(_)) && !immediately_awaited {
                return self.worker_call(scope, callee, args);
            }
            let value = self.function_call(scope, receiver, args)?;
            if matches!(value.ty, Ty::CallFuture(_)) {
                if immediately_awaited {
                    return Ok(value);
                }
                return self.wait_here(
                    scope,
                    value,
                    (enclosing_reads, enclosing_fields, enclosing_writes),
                );
            }
            self.temporary_loans = enclosing_reads;
            self.temporary_field_loans = enclosing_fields;
            self.temporary_exclusive = enclosing_writes;
            return Ok(value);
        }
        if let Some(value) = self.store_with_capacity(scope, callee, args)? {
            return Ok(value);
        }
        if matches!(callee,Expr::Name(name) if name=="emit") {
            return self.pipe_emit(scope, args);
        }
        if let Some(value) = self.future_operation(scope, callee, args)? {
            return Ok(value);
        }
        if let Some(value) = self.target_call(scope, callee, args)? {
            return Ok(value);
        }
        if let Some(value) = self.stream_global(scope, callee, args)? {
            return Ok(value);
        }
        if let Some(value) = self.mail_output(scope, callee, args)? {
            return Ok(value);
        }
        if let Some(value) = self.mail_reply(scope, callee, args)? {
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
            self.builtin_as_written(callee);
            return Ok(value);
        }
        if let Some(value) = self.thread_global(scope, callee, args)? {
            self.builtin_as_written(callee);
            return Ok(value);
        }
        if let Some(value) = self.cli_global(scope, callee, args)? {
            self.builtin_as_written(callee);
            return Ok(value);
        }
        if matches!(callee, Expr::Name(name) if name == "tuple")
            || matches!(callee, Expr::Member(root,method) if matches!(root.as_ref(),Expr::Name(name) if name=="Tuple") && method=="of")
        {
            self.builtin_as_written(callee);
            return self.tuple(scope, args, None);
        }
        if matches!(callee, Expr::Name(name) if name == "to_string") {
            if args.len() != 1 {
                return Err(error("to_string arity"));
            }
            self.builtin_as_written(callee);
            let value = self.expression(scope, &args[0])?;
            return self.scalar_text(value);
        }
        let mut actuals = Vec::new();
        let index = match callee {
            Expr::Name(name) => self
                .resolve_source_callable(scope, unit, name, args)?
                .ok_or_else(|| {
                    let extension = self.declarations.unbound_extension(unit, name);
                    extension.unwrap_or_else(|| error(format!("unknown function or arity {name}")))
                })?,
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
                    self.builtin_as_written(callee);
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
                if matches!(name.as_str(), "configure_pool" | "request" | "forward")
                    && matches!(receiver.as_ref(), Expr::Name(alias) if self.declarations.units[unit].imports.get(alias).is_some_and(|id|self.declarations.units[*id].provider == Some(cli::Provider::HttpClient)))
                {
                    return self.http_client_global(scope, name, args);
                }
                if self.builtin_integer(receiver) && !scope.contains_key("Integer") {
                    self.builtin_as_written(callee);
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
                if matches!(receiver.as_ref(), Expr::Name(alias) if alias == "http")
                    && (http::SERVER_OPERATIONS.contains(&name.as_str())
                        || !self.declarations.units[unit].imports.contains_key("http"))
                {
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
                    && matches!(name.as_str(), "print" | "println" | "log")
                {
                    if self.state_guard.is_some() {
                        return Err(error("stdio output cannot park while holding a state loan"));
                    }
                    let [arg] = args else {
                        return Err(error("stdio output arity"));
                    };
                    self.builtin_as_written(callee);
                    let value = self.expression(scope, arg)?;
                    if !matches!(value.ty, Ty::Int | Ty::Double | Ty::Bool | Ty::Text) {
                        return Err(error("unsupported stdio output value"));
                    }
                    self.uses_stdout = true;
                    self.uses_text = true;
                    self.uses_double_text |= value.ty == Ty::Double;
                    return Ok(TypedValue::plain(
                        Ty::Void,
                        Value::Print(value.ty, false, name != "print", Box::new(value.value)),
                    ));
                }
                if matches!(receiver.as_ref(), Expr::Name(alias) if alias == "String")
                    && name == "from_codepoints"
                {
                    let [points] = args else {
                        return Err(error("String.from_codepoints arity"));
                    };
                    self.builtin_as_written(callee);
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
                    self.builtin_as_written(callee);
                    let mut values = Vec::new();
                    let mut element = None;
                    for arg in args {
                        let value = self.expression(scope, arg)?;
                        let ty = *element.get_or_insert(value.ty);
                        if let Some(unused) = self.declarations.must_use(ty) {
                            return Err(error(format!("{unused}, so an array cannot hold it")));
                        }
                        if ty == Ty::Void {
                            return Err(error("Array.of cannot contain void"));
                        }
                        let value = self.share_copy_sum(value);
                        values.push(value.expect(ty, ty.owner())?);
                    }
                    let element = element
                        .ok_or_else(|| error("empty Array.of requires explicit Array type"))?;
                    self.declarations.check_array_element(element)?;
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
                    if self.signature.owner != Some(class) && !self.opens_function(index) {
                        return Err(error("private static method"));
                    }
                    index
                } else if let Expr::Name(alias) = receiver.as_ref()
                    && let Some(imported) = self.declarations.units[unit].imports.get(alias)
                {
                    let index = self
                        .declarations
                        .function_names
                        .get(&(*imported, name.clone(), args.len()))
                        .copied()
                        .or_else(|| {
                            self.declarations
                                .qualified_extension(*imported, name, args.len())
                        })
                        .ok_or_else(|| self.declarations.units[*imported].no_member(alias, name))?;
                    let public = self.declarations.functions[index].public;
                    let target = (*imported, name.as_str(), Some(args.len()));
                    if !self.declarations.admits(target, unit, public) {
                        return Err(error("E_PRIVATE: private imported function"));
                    }
                    index
                } else {
                    let previous_reads = self.temporary_loans.clone();
                    let mut receiver = if let Expr::Name(local) = receiver.as_ref()
                        && scope.get(local).is_some_and(|binding| {
                            binding.ty.thread_receiver()
                                || binding.ty.nio_receiver()
                                    && matches!(
                                        name.as_str(),
                                        "split" | "close" | "close_async" | "take"
                                    )
                        }) {
                        self.consume(scope, local)?
                    } else {
                        self.expression(scope, receiver)?
                    };
                    if let Some(index) = self.extension(receiver.ty, name) {
                        if self.declarations.functions[index].params[0].loan == Loan::BorrowMut {
                            if let Expr::Member(source, _) = callee {
                                self.audit_write(scope, source);
                            }
                            receiver = self.acquire_write(scope, receiver, &previous_reads)?;
                        }
                        return self.direct_call(
                            scope,
                            index,
                            (vec![receiver.value], args),
                            (enclosing_reads, enclosing_fields, enclosing_writes),
                            immediately_awaited,
                        );
                    }
                    self.builtin_method(&receiver, name);
                    if receiver.ty.thread_receiver() {
                        return self.thread_method(receiver, name, args);
                    }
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
                        if contract.suspends {
                            self.may_wait(&contract, args)?;
                        }
                        if contract.receiver_mut {
                            receiver = self.acquire_write(scope, receiver, &previous_reads)?;
                        }
                        let arguments = self.call_arguments(
                            scope,
                            args,
                            &contract.params,
                            true,
                            None,
                            !contract.suspends,
                        )?;
                        Self::no_rows(&arguments)?;
                        let mut targets = self
                            .declarations
                            .implements
                            .iter()
                            .filter(|(_, implemented)| *implemented == interface)
                            .map(|(class, _)| {
                                // Bodies are read once before the check that
                                // every class has every method.
                                self.declarations
                                    .method_names
                                    .get(&(*class, name.clone(), args.len()))
                                    .map(|function| (*class, *function))
                                    .ok_or_else(|| {
                                        error(format!("missing interface implementation {name}"))
                                    })
                            })
                            .collect::<Result<Vec<_>, _>>()?;
                        targets.sort_unstable();
                        self.uses_dispatch |= targets.len() > 1;
                        let ty = contract.result;
                        if contract.suspends {
                            let call = self.waiting_call(
                                ty,
                                receiver,
                                (&contract.params, arguments),
                                &targets,
                            )?;
                            if immediately_awaited {
                                return Ok(call);
                            }
                            return self.wait_here(
                                scope,
                                call,
                                (enclosing_reads, enclosing_fields, enclosing_writes),
                            );
                        }
                        let value = Value::InterfaceCall(
                            Targets::of(targets),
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
                        Ty::ActorRef(_)
                            | Ty::GenericMail(_)
                            | Ty::UnionMail(_)
                            | Ty::TaskFuture(_)
                            | Ty::Future(_)
                    ) {
                        return self.generic_actor_method(scope, receiver, name, args);
                    }
                    if receiver.ty.cli_receiver() {
                        return self.cli_method(scope, receiver, name, args, &previous_reads);
                    }
                    if matches!(receiver.ty, Ty::Channel(_)) && name == "is_closed" {
                        return self.channel_is_closed(receiver, args);
                    }
                    if matches!(receiver.ty, Ty::Channel(_)) && name == "close" {
                        return self.cli_channel_close(receiver, args);
                    }
                    if let Some(schema) = Declarations::sum_schema(receiver.ty) {
                        if name == "expect" {
                            let [message] = args else {
                                return Err(error("expect requires one String message"));
                            };
                            return self.expect_success(scope, receiver, message);
                        }
                        if let Some(wrong) = self.shared_member_arity(receiver.ty, name, args.len())
                        {
                            return Err(wrong);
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
                            // A value without a name ends here, with what it holds.
                            if receiver.access == Access::Own
                                && receiver.place.is_none()
                                && let Some(unused) = self.declarations.must_use(receiver.ty)
                            {
                                return Err(error(format!(
                                    "{unused}; {name} only looks at it, so give it a name first"
                                )));
                            }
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
                            if let Some(audit) = &mut self.audit {
                                audit.may_throw(scope);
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
                                self.audit_method_write(scope, callee);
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
                                let lent = self.lend_array(&receiver);
                                let index =
                                    self.expression(scope, index)?.expect(Ty::Int, false)?;
                                self.array_lent(lent);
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
                                let lent = self.lend_array(&receiver);
                                let index =
                                    self.expression(scope, index)?.expect(Ty::Int, false)?;
                                let element =
                                    self.expression_expected(scope, element, Some(element_type))?;
                                let element =
                                    self.expect_value(element, element_type, element_type.owner())?;
                                self.array_lent(lent);
                                self.audit_method_write(scope, callee);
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
                            "add" | "push"
                                if name == "add" || self.declarations.is_list(Ty::Array(kind)) =>
                            {
                                let [element] = args else {
                                    return Err(error(format!("Array.{name} arity")));
                                };
                                let element_type = self.declarations.array_element(kind);
                                let lent = self.lend_array(&receiver);
                                let element =
                                    self.expression_expected(scope, element, Some(element_type))?;
                                let element =
                                    self.expect_value(element, element_type, element_type.owner())?;
                                self.array_lent(lent);
                                self.audit_method_write(scope, callee);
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
                    if receiver.ty == Ty::Text
                        && matches!(name.as_str(), "contains_literal" | "split_literal")
                    {
                        let [other] = args else {
                            return Err(error(format!("{name} arity")));
                        };
                        let other = self.expression(scope, other)?.expect(Ty::Text, false)?;
                        let (receiver, other) = (Box::new(receiver.value), Box::new(other));
                        self.uses_text = true;
                        if name == "contains_literal" {
                            return Ok(TypedValue::plain(
                                Ty::Bool,
                                Value::TextContains(receiver, other),
                            ));
                        }
                        self.uses_arrays = true;
                        self.uses_split = true;
                        return Ok(TypedValue::owned(
                            self.declarations.array_type(Ty::Text),
                            Value::TextSplit(receiver, other),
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
                    if let Some(value) =
                        self.store_call(scope, &mut receiver, name, args, &previous_reads)?
                    {
                        return Ok(value);
                    }
                    let class = match receiver.ty {
                        Ty::Class(id) | Ty::Shared(id) | Ty::Row(id) => id,
                        Ty::Int | Ty::Double | Ty::Bool | Ty::Text
                            if name == "to_string" && args.is_empty() =>
                        {
                            return self.scalar_text(receiver);
                        }
                        _ => return Err(error("method receiver must be a class")),
                    };
                    if matches!(receiver.ty, Ty::Row(_))
                        && name == "snapshot"
                        && args.is_empty()
                        && !self
                            .declarations
                            .method_names
                            .contains_key(&(class, name.clone(), 0))
                    {
                        return self.snapshot(class, receiver.value);
                    }
                    let fields = &self.declarations.classes[class].fields;
                    if fields
                        .iter()
                        .any(|field| field.name == *name && matches!(field.ty, Ty::Worker(_)))
                        && !immediately_awaited
                    {
                        return self.worker_call(scope, callee, args);
                    }
                    if fields.iter().any(|field| {
                        field.name == *name && matches!(field.ty, Ty::Function(_) | Ty::Worker(_))
                    }) {
                        // The loan of the field lasts until the call has finished.
                        let function = self.class_field(receiver, class, name, None, false)?;
                        let value = self.function_call(scope, function, args)?;
                        if matches!(value.ty, Ty::CallFuture(_)) {
                            if immediately_awaited {
                                return Ok(value);
                            }
                            return self.wait_here(
                                scope,
                                value,
                                (enclosing_reads, enclosing_fields, enclosing_writes),
                            );
                        }
                        self.temporary_loans = enclosing_reads;
                        self.temporary_field_loans = enclosing_fields;
                        self.temporary_exclusive = enclosing_writes;
                        return Ok(value);
                    }
                    let index = *self
                        .declarations
                        .method_names
                        .get(&(class, name.clone(), args.len()))
                        .ok_or_else(|| error(format!("unknown method or arity {name}")))?;
                    self.declarations.uses_method(index);
                    if self.signature.owner != Some(class) && !self.opens_function(index) {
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
                        if let Expr::Member(source, _) = callee {
                            self.audit_write(scope, source);
                        }
                        let Expr::Member(source, _) = callee else {
                            unreachable!("a method is called on a member")
                        };
                        receiver = self.lend_place(
                            scope,
                            receiver,
                            source,
                            &previous_reads,
                            &enclosing_fields,
                        )?;
                    } else if receiver.root == Some(RECEIVER)
                        && self.declarations.functions[index].implicit_receiver
                        && let Some(effects) = &mut self.receiver_effects
                    {
                        effects.calls.insert(index);
                    }
                    if let Some(audit) = &mut self.audit
                        && !args.is_empty()
                        && let Some(root) = receiver.root
                    {
                        let local = match receiver.value {
                            Value::Local(local) => Some(local),
                            _ => None,
                        };
                        let exclusive = signature.params[0].loan == Loan::BorrowMut;
                        audit.lend_receiver(local, root, exclusive);
                    }
                    actuals.push(receiver.value);
                    index
                }
            }
            _ => return Err(error("unsupported callable expression")),
        };
        self.direct_call(
            scope,
            index,
            (actuals, args),
            (enclosing_reads, enclosing_fields, enclosing_writes),
            immediately_awaited,
        )
    }
    /// Calls a known function. `actuals` holds the receiver if there is one; the
    /// other arguments are still unread. The loans are those from before the
    /// call, which a finished call leaves as they were.
    fn direct_call(
        &mut self,
        scope: &mut Scope,
        index: usize,
        (mut actuals, args): (Vec<Value>, &[Expr]),
        (enclosing_reads, enclosing_fields, enclosing_writes): EnclosingLoans,
        immediately_awaited: bool,
    ) -> Result<TypedValue, String> {
        let receiver = self.audit.as_mut().and_then(Audit::receiver_lent);
        let signature = &self.declarations.functions[index];
        // A suspending call without `await` waits where it is written.
        let waits_here = signature.suspends && !immediately_awaited;
        let immediately_awaited = immediately_awaited || waits_here;
        self.builtin_function(signature);
        if let Some(contract) = &signature.named_lifetime {
            if let (Some(audit), Some(mark)) = (&mut self.audit, receiver) {
                audit.call_end(mark, None, true);
                audit.unsupported("method that returns a loan outside ownership graph profile");
            }
            return self.returned_loan_call(scope, index, args, signature, contract);
        }
        if signature.suspends && self.state_guard.is_some() {
            return Err(error("suspending helper in state guard"));
        }
        if signature.suspends
            && let Some(class) = signature.owner
        {
            self.declarations
                .class_goes_to_tasks(class, &signature.name)?;
        }
        // The receiver, then the arguments. A named argument is looked up again
        // later, and only a synchronous call admits one.
        let lends = |loan: Loan| {
            let offset = actuals.len();
            signature.params.iter().enumerate().any(|(slot, formal)| {
                let used = slot
                    .checked_sub(offset)
                    .and_then(|argument| args.get(argument))
                    .map_or(formal.loan, |arg| formal.loan_for(arg));
                formal.ty.owner() && used == loan
            })
        };
        if lends(Loan::BorrowMut) {
            // This bounded frontend does not prove exclusive loans remain
            // pinned and nonescaping throughout a suspending call frame
            // or a blocking routine's implicit park.
            if signature.suspends
                && !(immediately_awaited && waiting::never_waits(self.declarations, signature))
            {
                return Err(error(waiting::CHANGING_LOAN));
            }
            if signature.routine {
                return Err(error(
                    "exclusive call loan requires proof of nonparking routine",
                ));
            }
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
            if let (Some(audit), Some(mark)) = (&mut self.audit, receiver) {
                audit.call_end(mark, None, true);
            }
            self.temporary_loans = enclosing_reads;
            self.temporary_field_loans = enclosing_fields;
            self.temporary_exclusive = enclosing_writes;
            let ty = signature.result;
            let value = self.row_call(index, actuals, Some(slots))?;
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
        if let (Some(audit), Some(mark)) = (&mut self.audit, receiver) {
            audit.call_end(mark, None, !signature.suspends && !signature.routine);
        }
        let ty = signature.result;
        if signature.suspends {
            if !self.can_suspend() {
                return Err(error(NEEDS_SUSP));
            }
            function::stays_here(ty)?;
            let Ty::Future(id) = self.declarations.future_type(ty) else {
                unreachable!()
            };
            self.uses_cli = true;
            Self::no_rows(&actuals)?;
            let call = TypedValue::owned(Ty::CallFuture(id), Value::SuspCall(index, actuals));
            if waits_here {
                return self.wait_here(
                    scope,
                    call,
                    (enclosing_reads, enclosing_fields, enclosing_writes),
                );
            }
            return Ok(call);
        }
        if !signature.routine {
            self.temporary_loans = enclosing_reads;
            self.temporary_field_loans = enclosing_fields;
            self.temporary_exclusive = enclosing_writes;
        }
        let value = self.row_call(index, actuals, None)?;
        Ok(if ty.owner() {
            TypedValue::owned(ty, value)
        } else {
            TypedValue::plain(ty, value)
        })
    }
    /// A suspending call gives its declared result, also without `await`. The
    /// call is over then, so the loans of its arguments end.
    fn wait_here(
        &mut self,
        scope: &mut Scope,
        call: TypedValue,
        (reads, fields, writes): EnclosingLoans,
    ) -> Result<TypedValue, String> {
        self.require_suspendable_cleanup()?;
        self.expire_local_loans(scope)?;
        let value = self.generic_await(call)?;
        self.temporary_loans = reads;
        self.temporary_field_loans = fields;
        self.temporary_exclusive = writes;
        Ok(value)
    }
    fn merge_moves(scope: &mut Scope, alternate: &Scope) {
        let locals = arrow::locals(scope);
        for (name, binding) in scope {
            if let Some(other) = alternate.get(name)
                && binding.index == other.index
            {
                binding.moved |= other.moved;
                binding
                    .moved_fields
                    .extend(other.moved_fields.iter().copied());
                binding.task_result_consumed |= other.task_result_consumed;
                binding.join_loans(other);
                binding.end_lost_loans(&locals);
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
        if let Some(audit) = &mut self.audit {
            audit.may_throw(scope);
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
            .last()
            .ok_or_else(|| error("loop control outside loop"))?;
        if self.state_taken != loop_edges.state_taken {
            return Err(error(
                "critical state take must be reinitialized in its loop",
            ));
        }
        self.require_consumed_try_writes(scope, loop_edges.local_start)?;
        if let Some(recorded) = &loop_edges.breaks
            && !continuing
        {
            self.check_request_join(recorded, recorded, scope)?;
        }
        let loop_edges = self.loop_edges.last_mut().expect("checked loop");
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
    /// What a round of a loop leaves must fit what the next one starts with. The
    /// result frees the arrays that this round made for names that were empty.
    fn check_loop_backedge(
        &mut self,
        before: &Scope,
        after: &Scope,
    ) -> Result<Vec<Instruction>, String> {
        let mut refilled = Vec::new();
        for (name, original) in before {
            let Some(next) = after.get(name).filter(|next| next.index == original.index) else {
                continue;
            };
            Self::check_loop_loan(original, next)?;
            // Empty or not needed at the start of a round, so what the round
            // before left there does not matter. An object has nothing to free.
            if (original.moved || original.loan_ended || self.set_in_each_round(name))
                && matches!(original.ty, Ty::Class(_))
            {
                continue;
            }
            // The name was empty when the round began, so nothing but this round
            // used the array.
            if original.moved
                && !next.moved
                && next.access == Access::Own
                && !next.lender_gone
                && next.lent_by().next().is_none()
                && matches!(original.ty, Ty::Array(_))
            {
                refilled.push(next.index);
                continue;
            }
            if !original.ty.owner()
                && next.moved
                && !original.moved
                && let Some(audit) = &mut self.audit
            {
                audit.needed_later(next);
            }
            arrow::check_round(name, original, next, before)?;
            // A taken target list is no owner, but its name ended as well, and so
            // did the value of mail that was taken.
            if next.moved && !original.moved
                || next.moved_fields != original.moved_fields
                || original.ty.owner()
                    && (next.moved != original.moved
                        || next.task_result_consumed != original.task_result_consumed)
            {
                if let Some(audit) = &mut self.audit {
                    audit.needed_later(next);
                }
                return Err(error("loop-carried owner move has no ownership join"));
            }
        }
        refilled.sort_unstable();
        Ok(refilled
            .into_iter()
            .map(|index| Instruction::DropArray(Value::Local(index)))
            .collect())
    }
    /// The same for a `continue` that goes to the next round directly. Nothing
    /// runs on the way there, so nothing can free an array.
    fn check_loop_continue(&mut self, before: &Scope, after: &Scope) -> Result<(), String> {
        if self.check_loop_backedge(before, after)?.is_empty() {
            return Ok(());
        }
        Err(error("loop-carried owner move has no ownership join"))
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
                matches!(field.ty, Ty::Int | Ty::Double | Ty::Bool | Ty::Enum(_))
                    || (!field.mutable && (matches!(field.ty, Ty::Channel(_)) || matches!(field.ty, Ty::Array(array) if self.declarations.array_element(array).persistent_array_element())))
            }),
            Ty::Option(_) => self.declarations.byte_option_schema(ty).is_some(),
            Ty::Interface(_) | Ty::Function(_) | Ty::Shared(_) | Ty::Result(_) | Ty::Owning(_) | Ty::OwningProduct(_) => false,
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
    fn check_request_join(
        &self,
        before: &Scope,
        left: &Scope,
        right: &Scope,
    ) -> Result<(), String> {
        for (name, binding) in before {
            if let Some(unused) = self.unfinished(binding.ty)
                && let (Some(left), Some(right)) = (left.get(name), right.get(name))
                && left.moved != right.moved
            {
                return Err(error(format!("{unused} on every continuing branch")));
            }
        }
        Ok(())
    }
    fn require_consumed_try_writes(&self, scope: &Scope, minimum: usize) -> Result<(), String> {
        for binding in scope.values() {
            // The runtime keeps an admitted request until its result is taken.
            if binding.index >= minimum
                && binding.access == Access::Own
                && !binding.moved
                && let Some(unused) = self.unfinished(binding.ty)
            {
                return Err(error(format!("{unused} or transferred")));
            }
        }
        if scope.values().any(|binding| {
            binding.index >= minimum
                && self.declarations.holds_unsent(binding.ty)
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
            Value::Await(ty, _) => matches!(ty, Ty::Int | Ty::Double | Ty::Bool),
            Value::Binary(
                Binary::Add
                | Binary::Sub
                | Binary::Mul
                | Binary::Div
                | Binary::BitAnd
                | Binary::BitOr
                | Binary::LogicalShiftRight
                | Binary::Eq
                | Binary::Ne
                | Binary::Lt
                | Binary::Le
                | Binary::Gt
                | Binary::Ge
                | Binary::Double(_),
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
        Self::no_rows(&actuals)?;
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
            Expr::Type(_) => false,
            Expr::Cover(_, value) => Self::expression_may_use(value, name),
            Expr::Variant(callee, fields) => {
                Self::expression_may_use(callee, name)
                    || fields
                        .iter()
                        .any(|(_, value)| Self::expression_may_use(value, name))
            }
            Expr::Match(_, subject, arms) => {
                Self::expression_may_use(subject, name)
                    || arms.iter().any(|(pattern, arm)| {
                        Self::expression_may_use(arm, name)
                            || pattern
                                .guard()
                                .is_some_and(|guard| Self::expression_may_use(guard, name))
                    })
            }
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
            Stmt::Return(None) | Stmt::Cover(_) => false,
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
                binding.end_loans();
                // The alias cannot be read again after releasing the owner.
                binding.loan_expired = true;
            }
        }
    }

    /// `let T old = take! self.field;` directly followed by
    /// `self.field = value;`, where `self` is a mutable loan. The two are one
    /// exchange: `value` is evaluated first, so when that fails the caller's
    /// object still owns its field. No other use can see the field empty.
    fn exchange_field(
        &mut self,
        scope: &mut Scope,
        take: &Stmt,
        next: Option<&Stmt>,
        code: &mut Vec<Instruction>,
    ) -> Result<bool, String> {
        let Stmt::Let(name, annotation, Expr::Prefix(op, place), flavor) = take else {
            return Ok(false);
        };
        let ("take!", Expr::Member(object, field)) = (op.as_str(), place.as_ref()) else {
            return Ok(false);
        };
        let Expr::Name(owner) = object.as_ref() else {
            return Ok(false);
        };
        let Some(binding) = scope.get(owner).cloned() else {
            return Ok(false);
        };
        if binding.access != Access::Write || !matches!(binding.ty, Ty::Class(_)) {
            return Ok(false);
        }
        let value = match next {
            Some(Stmt::Set(Expr::Member(object, target), value))
                if target == field
                    && matches!(object.as_ref(), Expr::Name(name) if name == owner) =>
            {
                value
            }
            Some(Stmt::InitField(target, value)) if target == field && owner == "self" => value,
            _ => {
                return Err(error(
                    "E_BORROW: a field taken from a mutable loan must be set again by the next statement",
                ));
            }
        };
        if Self::expression_may_use(value, name) {
            return Err(error(format!(
                "E_BORROW: {name} cannot be part of the value that replaces it"
            )));
        }
        if let Some(audit) = &mut self.audit {
            audit.unsupported("field exchange outside bounded ownership observation");
        }
        let before = self.temporary_loans.clone();
        let receiver = self.expression(scope, object)?;
        let (class, index, ty) = self.mutable_field(&receiver, field, true)?;
        if !ty.owner() && !self.signature.copy {
            return Err(error("take requires an owned field"));
        }
        if let Some(annotation) = annotation
            && self
                .declarations
                .resolve_type(self.signature.unit, annotation)?
                != ty
        {
            return Err(error("binding type mismatch"));
        }
        // While `value` is checked, the field counts as moved.
        if let Some(binding) = scope.get_mut(owner) {
            binding.moved_fields.insert(index);
        }
        let value = self
            .expression_expected(scope, value, Some(ty))
            .map(|value| self.share_copy_sum(value))?
            .expect(ty, ty.owner())?;
        if let Some(binding) = scope.get_mut(owner) {
            binding.moved_fields.remove(&index);
        }
        let receiver = self.acquire_write(scope, receiver, &before)?;
        let access = if ty.owner() {
            Access::Own
        } else {
            Access::Copy
        };
        let mut bind = |scope: &mut Scope, name: String, flavor| {
            self.bind(scope, name, ty, access, flavor, None)
        };
        let replacement = bind(
            &mut Scope::new(),
            "$replacement".into(),
            BindingFlavor::Read,
        )?;
        let old = bind(scope, name.clone(), *flavor)?;
        code.push(Instruction::Let(replacement, value));
        code.push(Instruction::Let(
            old,
            Value::Field(class, index, Box::new(receiver.value.clone())),
        ));
        code.push(Instruction::SetField(
            class,
            index,
            ty,
            receiver.value,
            Value::Local(replacement),
            true,
        ));
        Ok(true)
    }
    fn statements(
        &mut self,
        scope: &mut Scope,
        body: &[Stmt],
    ) -> Result<(Vec<Instruction>, bool), String> {
        let enclosing = self.site;
        let needs = self.needs.clone();
        let arms = std::mem::take(&mut self.arm_needs);
        let handler = std::mem::take(&mut self.handler_needs);
        let around = self.around_value.clone();
        let checked = self.statements_in(scope, body);
        self.around_value = around;
        if checked.is_err()
            && let Some(audit) = &mut self.audit
        {
            audit.stopped(scope);
        }
        (self.needs, self.arm_needs, self.handler_needs) = (needs, arms, handler);
        self.site = enclosing;
        checked
    }
    fn statements_in(
        &mut self,
        scope: &mut Scope,
        body: &[Stmt],
    ) -> Result<(Vec<Instruction>, bool), String> {
        let block_local_start = self.locals;
        let needs = self.needs.clone();
        let mut result = Vec::new();
        let mut returned = false;
        let statement_count = body.len();
        // How many of the next statements an exchange has already lowered.
        let mut exchanged = 0;
        for (statement_index, statement) in body.iter().enumerate() {
            if exchanged > 0 {
                exchanged -= 1;
                continue;
            }
            Self::end_unused_returned_read_loans(scope, &body[statement_index..]);
            self.needs.clone_from(&needs);
            self.end_unused_loans(scope, &body[statement_index..]);
            self.enter_statement(scope, &body[statement_index..]);
            self.widen_for_rounds(scope, statement);
            self.end_call_loans();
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
                        | Stmt::Give(..)
                        | Stmt::Loop(..)
                        | Stmt::For(..)
                        | Stmt::ForEach(..)
                        | Stmt::Break
                        | Stmt::Continue
                        | Stmt::Try(..)
                        | Stmt::Protect(..)
                        | Stmt::Throw(..)
                        | Stmt::Raise(..)
                        | Stmt::Panic(..)
                        | Stmt::TaskScope(..)
                        | Stmt::Eval(..)
                        | Stmt::Set(..)
                        | Stmt::EnumMatch(..)
                ) {
                    audit.unsupported("statement outside bounded ownership observation");
                }
            }
            let early = self.early_statement(scope, statement, &mut result)?;
            let statement = early.as_ref().unwrap_or(statement);
            let (counter, next) = match body.get(statement_index + 1) {
                Some(Stmt::Cover(site)) => (Some(*site), body.get(statement_index + 2)),
                next => (None, next),
            };
            let start = result.len();
            // An exchange belongs to the second statement, as its counter does.
            let enclosing = self.site;
            self.site = counter.or(enclosing);
            let exchange = self.exchange_field(scope, statement, next, &mut result)?;
            if exchange {
                exchanged = if let Some(site) = counter {
                    result.insert(start, Instruction::Cover(site));
                    2
                } else {
                    1
                };
                continue;
            }
            self.site = enclosing;
            match statement {
                Stmt::Cover(site) => {
                    self.site = Some(*site);
                    result.push(Instruction::Cover(*site));
                }
                Stmt::TupleLet(names, value, flavor) => {
                    result.extend(self.destructure(scope, names, value, *flavor)?)
                }
                Stmt::Let(name, annotation, expression, flavor) => {
                    let (expression, lent) = arrow::lent(expression);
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
                    self.moves_controls = !matches!(annotation, Some(Ty::Future(_)))
                        && matches!(expression, Expr::Prefix(op, task)
                            if op == "take!" && matches!(task.as_ref(), Expr::Name(_)));
                    let value = self.expression_expected(scope, expression, annotation);
                    self.moves_controls = false;
                    let value = value?;
                    // The name keeps the task, and with it every rule about where
                    // a task may go. It only loses the controls.
                    let as_future = annotation.is_some_and(|ty| fresh_task_as_future(&value, ty));
                    let ty = match (value.ty, annotation) {
                        (Ty::Row(row), Some(Ty::Class(class))) if row == class => value.ty,
                        _ if as_future => value.ty,
                        (found, annotation) => annotation.unwrap_or(found),
                    };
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
                    // `val b = a;` copies a value, as it does for an int or an enum.
                    let value = if lent || explicit_shared_loan {
                        value
                    } else {
                        self.share_copy_sum(value)
                    };
                    let returned_read_loan = matches!(&value.value, Value::Call(index, _)
                        if self.declarations.callable(*index).named_lifetime.is_some());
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
                            || lent
                            || returned_read_loan
                            // A function never changes, so a loan of it can only read.
                            || matches!(ty, Ty::Function(_)))
                        && value.root.is_some()
                    {
                        (Access::Read, value.root)
                    } else {
                        return Err(error(
                            "local object binding requires an owner or an admitted scoped loan",
                        ));
                    };
                    if let Some(audit) = &mut self.audit
                        && let Value::Local(source) = &value.value
                    {
                        audit.next_bind_from = Some(*source);
                    }
                    if let Ty::Row(class) = ty {
                        let index = self.bind(scope, name.clone(), ty, access, *flavor, root)?;
                        scope.get_mut(name).expect("checked binding").named_loan = root.is_some();
                        self.bind_row_index(class, index)?;
                        self.bind_row(class, index, value.value, &mut result)?;
                        continue;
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
                    scope.get_mut(name).expect("checked binding").named_loan = root.is_some();
                    scope.get_mut(name).expect("checked binding").task_as_future = as_future;
                    if returned_read_loan {
                        scope
                            .get_mut(name)
                            .expect("checked binding")
                            .returned_read_loan = true;
                    }
                    result.push(Instruction::Let(index, expression));
                }
                Stmt::Set(target, value) => match Self::first_value(target).0 {
                    Expr::Name(name) => {
                        let binding = scope
                            .get(name)
                            .ok_or_else(|| error(format!("unbound name {name}")))?
                            .clone();
                        arrow::refuse_self_move(name, value)?;
                        // To the catch of a `try` around this, the old value has moved.
                        for seen in &mut self.caught {
                            seen.remove(name);
                        }
                        if binding.flavor.rebinds()
                            && binding.access == Access::Own
                            && let Some(schema) = self.declarations.byte_option_schema(binding.ty)
                        {
                            if scope.values().any(|other| other.borrows(binding.index)) {
                                return Err(error("byte option rebind conflicts with live loan"));
                            }
                            let rhs = self
                                .expression_expected(scope, value, Some(binding.ty))
                                .map(|value| self.share_copy_sum(value))?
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
                            if scope.values().any(|other| other.borrows(binding.index)) {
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
                        if binding.flavor.rebinds() && self.replaceable(binding.ty) {
                            self.set_owner(scope, name, value, &mut result)?;
                            continue;
                        }
                        if !binding.flavor.rebinds() || binding.ty.owner() {
                            return Err(error(format!("set requires a rebindable scalar: {name}")));
                        }
                        let value = self.expression(scope, value)?.expect(binding.ty, false)?;
                        let value = self.hoist_numeric_continuations(value, &mut result)?;
                        result.push(Instruction::Set(binding.index, value));
                        if let Some(audit) = &mut self.audit {
                            audit.set_plain(&binding);
                        }
                        scope.get_mut(name).expect("checked binding").moved = false;
                    }
                    Expr::Member(receiver, name) => {
                        if let Some((index, ty, mutable)) = self.state_member(receiver, name)? {
                            let first = Self::first_value(target).1;
                            if !(mutable || first)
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
                                    .expression_expected(scope, value, Some(ty))
                                    .map(|value| self.share_copy_sum(value))?
                                    .expect(ty, ty.owner())?;
                                if scope
                                    .values()
                                    .any(|binding| binding.borrows(MAX_LOCALS + index))
                                {
                                    return Err(error(
                                        "E_BORROW: a borrowed state field cannot be replaced",
                                    ));
                                }
                                let write = vec![Instruction::Eval(
                                    self.generic_state_set(index, ty, rhs)?.value,
                                )];
                                result.extend(if first {
                                    self.keep_after_restart(write)
                                } else {
                                    write
                                });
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
                        // A field that was moved out may be set again, also while
                        // other fields are still empty.
                        let empty = self.emptied_field(scope, receiver, name);
                        let moved = empty.as_ref().map(|(local, _)| {
                            let binding = scope.get_mut(local).expect("checked binding");
                            std::mem::take(&mut binding.moved_fields)
                        });
                        let receiver = match self.beside_lent_fields(scope, receiver, name) {
                            Some((object, _)) => object,
                            None => self.expression(scope, receiver)?,
                        };
                        if let (Some((local, _)), Some(moved)) = (&empty, moved) {
                            let binding = scope.get_mut(local).expect("checked binding");
                            binding.moved_fields = moved;
                        }
                        if matches!(receiver.ty, Ty::Row(_)) {
                            let code = self.set_row_field(scope, receiver, name, value, &before)?;
                            result.push(code);
                            continue;
                        }
                        let (class, index, ty) = self.mutable_field(&receiver, name, true)?;
                        // Evaluate the target once. A RHS may read the same
                        // receiver before the write, but cannot move it.
                        let rhs = self.field_source(scope, name, value, ty)?;
                        if let Some(audit) = &mut self.audit {
                            match Self::first_value(target).0 {
                                Expr::Member(place, _)
                                    if let Expr::Name(local) = place.as_ref()
                                        && let Some(binding) = scope.get(local) =>
                                {
                                    audit.write(binding);
                                }
                                _ => audit.unsupported(
                                    "write into a nested place outside bounded ownership observation",
                                ),
                            }
                        }
                        let whole = match Self::first_value(target).0 {
                            Expr::Member(place, _) => Self::whole_local(scope, place),
                            _ => None,
                        };
                        let stored = whole
                            .filter(|root| receiver.root == Some(*root))
                            .map(|_| index)
                            .or_else(|| self.part_of(scope, receiver.root, target));
                        if let Some(audit) = &mut self.audit
                            && let Some(root) = receiver.root
                            && stored.is_some()
                            && scope
                                .values()
                                .any(|other| other.borrows(root) && other.loan_field.is_some())
                        {
                            audit.unsupported(
                                "write beside a lent field outside bounded ownership observation",
                            );
                        }
                        let receiver =
                            self.acquire_field_write(scope, receiver, &before, stored)?;
                        result.push(Instruction::SetField(
                            class,
                            index,
                            ty,
                            receiver.value,
                            rhs,
                            empty.is_some(),
                        ));
                        if let Some((local, field)) = empty {
                            let binding = scope.get_mut(&local).expect("checked binding");
                            binding.moved_fields.remove(&field);
                        }
                    }
                    Expr::Index(rows, index) => {
                        // `set rows[i] <- row` replaces every column of one row.
                        if let Some(audit) = &mut self.audit {
                            audit.unsupported("row store outside bounded ownership observation");
                        }
                        let before = self.temporary_loans.clone();
                        let list = rows.as_ref();
                        let mut rows = self.expression(scope, list)?;
                        if matches!(rows.ty, Ty::Array(_)) {
                            // `set xs[i] <- x` is `xs.set(i, x)`.
                            self.temporary_loans = before;
                            let set = Expr::Member(Box::new(list.clone()), "set".into());
                            let args = [index.as_ref().clone(), value.clone()];
                            let stored = self.call(scope, &set, &args, false)?;
                            result.push(Instruction::Eval(stored.value));
                            continue;
                        }
                        if self.declarations.stored_rows(rows.ty).is_none() {
                            return Err(error("set requires a mutable local or field place"));
                        }
                        let args = [index.as_ref().clone(), value.clone()];
                        let stored = self
                            .store_call(scope, &mut rows, "set", &args, &before)?
                            .expect("store operation");
                        result.push(Instruction::Eval(stored.value));
                    }
                    _ => return Err(error("set requires a mutable local or field place")),
                },
                Stmt::For(init, condition, step, body) => {
                    self.loan_control_depth += 1;
                    let mut loop_scope = scope.clone();
                    let (init, _) =
                        self.statements(&mut loop_scope, std::slice::from_ref(init.as_ref()))?;
                    Self::merge_moves(scope, &loop_scope);
                    self.end_call_loans();
                    let before = loop_scope.clone();
                    if let Some(audit) = &mut self.audit {
                        audit.loop_enter(&before);
                    }
                    let condition = self
                        .expression(&mut loop_scope, condition)?
                        .expect(Ty::Bool, false)?;
                    self.check_loop_backedge(&before, &loop_scope)?;
                    if let Some(audit) = &mut self.audit {
                        audit.loop_test();
                    }
                    let mut body_scope = loop_scope.clone();
                    let reads_before = self.tail_initial_reads;
                    let channel_reads_before = self.channel_reads;
                    let body_local_start = self.locals;
                    self.enter_loop_edges();
                    let (body, body_terminates) = self.arm(&mut body_scope, body)?;
                    if let Some(audit) = &mut self.audit {
                        audit.loop_step(&body_scope);
                    }
                    let edges = self.leave_loop_edges(body_terminates)?;
                    if !body_terminates {
                        self.check_loop_backedge(&before, &body_scope)?;
                    }
                    if let Some(continuing) = &edges.continues {
                        self.check_loop_backedge(&before, continuing)?;
                    }
                    let scoped_ingress = if self.tail_initial_reads != reads_before {
                        LoopScratch::Tail
                    } else if self.channel_reads != channel_reads_before
                        && matches!(
                            self.signature.result,
                            Ty::Void | Ty::Int | Ty::Double | Ty::Bool
                        )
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
                    // The step starts with what the end of the body or a
                    // `continue` left.
                    let body_end = (!body_terminates).then_some(body_scope);
                    let mut step_scope = loop_scope;
                    Self::join_arms(&mut step_scope, body_end.into_iter().chain(edges.continues));
                    let (mut step, _) = self.statements(&mut step_scope, step)?;
                    self.loan_control_depth -= 1;
                    // A backedge must preserve live outer owners. A break
                    // may consume one, so its state is joined at loop exit.
                    step.extend(self.check_loop_backedge(&before, &step_scope)?);
                    if let Some(audit) = &mut self.audit {
                        audit.loop_exit(&step_scope);
                        audit.leave_scope(&before, scope);
                    }
                    if let Some(breaking) = &edges.breaks {
                        self.check_request_join(scope, scope, breaking)?;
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
                Stmt::ForEach(name, exclusive, array, body) => {
                    self.loan_control_depth += 1;
                    let before = self.temporary_loans.clone();
                    let lent_field = self.field_of_local(scope, array);
                    let mut array = self.expression(scope, array)?;
                    let lent_field = lent_field
                        .filter(|(root, _)| array.root == Some(*root))
                        .map(|(_, field)| field);
                    if *exclusive {
                        array = self.acquire_write(scope, array, &before)?;
                    }
                    if let Some(class) = self.declarations.stored_rows(array.ty) {
                        if let Some(audit) = &mut self.audit {
                            audit.unsupported("row loop outside bounded ownership observation");
                        }
                        let store = (array, lent_field);
                        let code =
                            self.row_statement(scope, name, *exclusive, store, class, body)?;
                        self.loan_control_depth -= 1;
                        result.push(code);
                        continue;
                    }
                    let Ty::Array(kind) = array.ty else {
                        return Err(error("for-of requires Array"));
                    };
                    let element = self.declarations.array_element(kind);
                    if *exclusive && (!matches!(element, Ty::Class(_)) || array.root.is_none()) {
                        return Err(error(
                            "a `borrow! mut` element is an object of a named Array",
                        ));
                    }
                    let mut loop_scope = scope.clone();
                    if let (Some(audit), Value::Local(source)) = (&mut self.audit, &array.value)
                        && !*exclusive
                        && array.root.is_some()
                    {
                        audit.next_bind_from = Some(*source);
                    }
                    let array_index = self.bind(
                        &mut loop_scope,
                        format!("$array{}", self.locals),
                        array.ty,
                        Access::Read,
                        BindingFlavor::Read,
                        // The element holds the exclusive loan instead.
                        array.root.filter(|_| !*exclusive),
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
                    let around = loop_scope.clone();
                    if let Some(audit) = &mut self.audit {
                        audit.loop_enter(&around);
                        audit.read_through(array_index);
                        audit.loop_element();
                        audit.next_bind_from = match (*exclusive, &array.value) {
                            (false, _) => Some(array_index),
                            (true, Value::Local(source)) => Some(*source),
                            (true, _) => None,
                        };
                    }
                    let element_index = self.bind(
                        &mut loop_scope,
                        name.clone(),
                        element,
                        if *exclusive {
                            Access::Write
                        } else if element.owner() {
                            Access::Read
                        } else {
                            Access::Copy
                        },
                        if *exclusive {
                            BindingFlavor::MutableValue
                        } else {
                            BindingFlavor::Read
                        },
                        if element.owner() { Some(root) } else { None },
                    )?;
                    for binding in loop_scope.values_mut() {
                        if [array_index, element_index].contains(&binding.index) {
                            binding.loan_field = lent_field;
                        }
                    }
                    self.enter_loop_edges();
                    let (mut body, body_terminates) = self.arm(&mut loop_scope, body)?;
                    if let Some(audit) = &mut self.audit {
                        audit.loop_exit(&loop_scope);
                        audit.leave_array_loop(&around, scope, array_index);
                    }
                    let edges = self.leave_loop_edges(body_terminates)?;
                    self.loan_control_depth -= 1;
                    if !body_terminates {
                        body.extend(self.check_loop_backedge(scope, &loop_scope)?);
                    }
                    if let Some(continuing) = &edges.continues {
                        self.check_loop_continue(scope, continuing)?;
                    }
                    if let Some(breaking) = &edges.breaks {
                        self.check_request_join(scope, scope, breaking)?;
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
                    let (mut body, body_terminates) = self.arm(&mut inner, body)?;
                    if let Some(audit) = &mut self.audit {
                        audit.loop_exit(&inner);
                    }
                    let edges = self.leave_loop_edges(body_terminates)?;
                    self.loan_control_depth -= 1;
                    if !body_terminates {
                        body.extend(self.check_loop_backedge(scope, &inner)?);
                    }
                    if let Some(continuing) = &edges.continues {
                        self.check_loop_continue(scope, continuing)?;
                    }
                    // Only a `break` leads to the code after the loop.
                    Self::join_arms(scope, edges.breaks.into_iter());
                    returned = statement_index + 1 == statement_count && !loop_can_exit(&body);
                    let scoped = self.channel_reads != channel_reads_before
                        && matches!(
                            self.signature.result,
                            Ty::Void | Ty::Int | Ty::Double | Ty::Bool
                        )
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
                    self.uses_text = true;
                    self.loan_control_depth += 1;
                    let mut normal = scope.clone();
                    self.exceptional_ownership.push(scope.clone());
                    if let Some(audit) = &mut self.audit {
                        audit.try_enter(scope);
                    }
                    let outside = protocol::takes_every_error(catch).then_some(self.caught.len());
                    if outside.is_some() {
                        self.caught.push(scope.keys().cloned().collect());
                    }
                    let (body, body_returns) = self.arm(&mut normal, body)?;
                    self.caught.truncate(outside.unwrap_or(self.caught.len()));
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
                    let (catch, catch_returns) = self.handler(&mut on_failure, catch)?;
                    if !body_returns && !catch_returns {
                        self.check_request_join(scope, &normal, &on_failure)?;
                    }
                    if let Some(audit) = &mut self.audit {
                        let catch_end = audit.leave_branch(&on_failure, scope);
                        audit.join(normal_end, catch_end);
                    }
                    self.loan_control_depth -= 1;
                    let ends = [(body_returns, normal), (catch_returns, on_failure)];
                    Self::join_arms(
                        scope,
                        ends.into_iter()
                            .filter_map(|(returns, end)| (!returns).then_some(end)),
                    );
                    returned = body_returns && catch_returns;
                    result.push(Instruction::Try(body, failure_slot, catch));
                }
                Stmt::Protect(body, cleanup) => {
                    returned = self.protect(scope, body, cleanup, None, &mut result)?;
                }
                Stmt::TaskScope(body) => {
                    returned = self.task_scope(scope, body, &mut result)?;
                }
                // Outside an actor's own turn, a sleep of zero does the same: it ends
                // the turn and lets the other tasks run.
                Stmt::Cooperate if self.signature.actor.is_none() => {
                    if !self.can_suspend() || self.state_guard.is_some() {
                        return Err(error("rt cooperate requires a function that can suspend"));
                    }
                    let sleep =
                        Expr::Member(Box::new(Expr::Name("process".into())), "sleep_async".into());
                    let sleep = Expr::Call(Box::new(sleep), vec![Expr::Int(0)]);
                    let pause = Stmt::Eval(Expr::Prefix("await".into(), Box::new(sleep)));
                    let (mut code, _) = self.statements(scope, &[pause])?;
                    result.append(&mut code);
                }
                Stmt::Cooperate => {
                    self.require_suspendable_cleanup()?;
                    if !self.can_suspend() || self.state_guard.is_some() {
                        return Err(error("rt cooperate requires a suspendable actor frame"));
                    }
                    self.expire_local_loans(scope)?;
                    self.uses_http = true;
                    result.push(Instruction::Eval(Value::Await(
                        Ty::Void,
                        Box::new(Value::Http(HttpOp::Cooperate, Vec::new())),
                    )));
                }
                Stmt::Panic(expression) | Stmt::Throw(expression) | Stmt::Raise(expression) => {
                    let capability = match statement {
                        Stmt::Throw(_) => errors::Capability::Throwable,
                        Stmt::Raise(_) => errors::Capability::Raisable,
                        _ => errors::Capability::Panicable,
                    };
                    let failure = self.failure_value(scope, expression, capability)?;
                    self.require_finished(scope, statement)?;
                    if let Some(audit) = &mut self.audit {
                        audit.throw_edge(scope);
                    }
                    result.push(match statement {
                        Stmt::Throw(_) => Instruction::Throw(failure),
                        Stmt::Raise(_) => Instruction::Raise(failure),
                        _ => Instruction::Panic(failure),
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
                                &self.returned(scope, value),
                                Some(self.signature.result),
                            )?;
                            if self.task_blocks > 0
                                && matches!(value.ty, Ty::Future(_) | Ty::TaskFuture(_))
                            {
                                return Err(error(IN_TASK_SCOPE));
                            }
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
                    self.require_consumed_try_writes(scope, 0)?;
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
                    let (yes, yes_returns) = self.arm(&mut yes_scope, yes)?;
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
                    let (no, no_returns) = self.arm(&mut no_scope, no)?;
                    let no_taken = std::mem::take(&mut self.state_taken);
                    self.join_state_taken(yes_taken, yes_returns, no_taken, no_returns)?;
                    if let Some(audit) = &mut self.audit {
                        let no_end = audit.leave_branch(&no_scope, scope);
                        audit.join(yes_end, no_end);
                    }
                    self.claimed_http =
                        (!yes_returns && yes_claimed) || (!no_returns && self.claimed_http);
                    if !yes_returns && !no_returns {
                        self.check_request_join(scope, &yes_scope, &no_scope)?;
                    }
                    for (name, binding) in scope.iter() {
                        if self.declarations.holds_unsent(binding.ty)
                            && !yes_returns
                            && !no_returns
                            && yes_scope[name].moved != no_scope[name].moved
                        {
                            return Err(error(
                                "immediate write outcome owner must be consumed on both continuing branches",
                            ));
                        }
                    }
                    let arms = [(yes_returns, yes_scope), (no_returns, no_scope)];
                    Self::join_arms(
                        scope,
                        arms.into_iter()
                            .filter_map(|(returns, arm)| (!returns).then_some(arm)),
                    );
                    returned = yes_returns && no_returns;
                    result.push(Instruction::If(condition, yes, no));
                }
                Stmt::Give(value) => {
                    let code = self.give(scope, value)?;
                    result.push(code);
                }
                Stmt::Eval(value) => {
                    let value = self.expression(scope, value)?;
                    // A send or a reply is also written as a statement of its own.
                    let sent = [(Ty::SendAck, Ty::SendError), (Ty::Void, Ty::ReplyError)]
                        .into_iter()
                        .any(|(ok, failed)| value.ty == self.declarations.result_type(ok, failed));
                    // The answer to a send has no name and holds no loan.
                    if value.ty.owner()
                        && !sent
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
                    if let Some(unused) = self.declarations.must_use(value.ty) {
                        return Err(error(format!("{unused} or transferred")));
                    }
                    // An error that nobody looks at is a bug (atto-spec
                    // pipeline-effect-proof-v1, "Static must-handle policy").
                    if matches!(value.ty, Ty::Result(_)) && !sent {
                        return Err(error(
                            "E_UNUSED: a Result must be used: match it, return it, or call unwrap or is_err",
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
                        // A task when it turns out that the call returned one.
                        result.push(Instruction::Eval(Value::Http(
                            HttpOp::FutureDiscard,
                            vec![value.value],
                        )));
                    } else {
                        result.push(Instruction::Eval(value.value));
                    }
                }
            }
            if let Some(audit) = &mut self.audit {
                audit.statement_end();
            }
        }
        self.require_consumed_try_writes(scope, block_local_start)?;
        if !returned {
            self.needs = needs;
            self.end_unused_loans_after(scope, block_local_start);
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
                    .expression_expected(scope, initial, Some(field.ty))
                    .map(|value| self.share_copy_sum(value))?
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
            // A counter must not decide when the object is allocated.
            if let Stmt::Cover(site) = stmt {
                self.site = Some(*site);
                body.push(Instruction::Cover(*site));
                continue;
            }
            self.temporary_loans.clear();
            self.temporary_field_loans.clear();
            self.temporary_exclusive.clear();
            self.keep_loans_of(scope, &self.signature.body[at..]);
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
                        .expression_expected(scope, value, Some(field.ty))
                        .map(|value| self.share_copy_sum(value))?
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
            self.finish_built(scope, class, local, &mut body);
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
        self.finish_constructor(scope, class, mask, values, &mut body);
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
        || !matches!(backend, "llvm" | "cranelift" | "rs")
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
        let Err(message) = result else {
            return Err(error("no checked functions available for borrow report"));
        };
        report
            .rows
            .push(borrow_audit::not_analysed(&report, &message));
    }
    Ok(report.rows.join("\n") + "\n")
}

fn checked(
    source: &str,
    imports: &[LinkedUnit],
    require_entry: bool,
    report: Option<&mut BorrowReport<'_>>,
) -> Result<Option<Program>, String> {
    let dotted = namespace::DottedModules::of(imports)?;
    let scope = imports
        .iter()
        .find_map(|unit| unit.importer_scope.as_deref());
    let root = Parser::with_modules(source, imports, dotted.seen_from(scope))?
        .unit(false, !require_entry)?;
    checked_root(root, imports, require_entry, report, &mut None)
}

fn checked_root(
    mut root: RawUnit,
    imports: &[LinkedUnit],
    require_entry: bool,
    mut report: Option<&mut BorrowReport<'_>>,
    cover: &mut Option<coverage::Plan>,
) -> Result<Option<Program>, String> {
    let mut graph = ModuleGraph {
        cover: cover.take(),
        dotted: namespace::DottedModules::of(imports)?,
        ..ModuleGraph::default()
    };
    let library_module = root.module.is_some();
    if !require_entry
        && !library_module
        && root.classes.is_empty()
        && root.interfaces.is_empty()
        && root.actors.is_empty()
        && root.functions.is_empty()
        && root.file_modules.is_empty()
        && root.reexports.is_empty()
    {
        return Err(error("source library has no declarations"));
    }
    targets::wrap_result_main(&mut root);
    graph.bind_imports(&mut root, imports)?;
    *cover = graph.cover.take();
    root.reach.scope = imports.iter().find_map(|unit| unit.importer_scope.clone());
    root.reach.package = imports
        .iter()
        .find_map(|unit| unit.importer_package.clone());
    let mut names: HashSet<&str> = root.imports.keys().map(String::as_str).collect();
    for module in &root.file_modules {
        if let Some((name, _)) = &module.module
            && !names.insert(name)
        {
            return Err(error("duplicate module binding"));
        }
    }
    let root_id = graph.add_root(root)?;
    graph.check_whole_namespaces(root_id)?;
    graph.check_shared_names()?;
    // A check of a library reads all that it publishes.
    if require_entry {
        graph.leave_out_unused(root_id);
    }
    graph.share_modules();
    graph.add_pairs()?;
    graph.add_members()?;
    let mut pass = |units, answers: &_, found| {
        checked_units(
            units,
            (root_id, library_module, require_entry),
            report.as_deref_mut(),
            answers,
            found,
        )
    };
    let mut answers = inference::Answers::default();
    let generic = |unit: &RawUnit| {
        let mut functions = unit.functions.iter();
        let mut enums = unit.enums.iter();
        let mut methods = unit.classes.iter().flat_map(|class| &class.methods);
        functions.any(|function| !function.type_parameters.is_empty())
            || methods.any(|method| !method.type_parameters.is_empty())
            || enums.any(|item| !item.type_parameters.is_empty())
    };
    if !graph.units.iter().any(generic) {
        return pass(graph.units, &answers, Rc::default());
    }
    // Each pass answers calls that the one before could not reach.
    for _ in 0..inference::MAX_PASSES {
        let found = Rc::new(RefCell::new(inference::Answers::default()));
        let result = pass(graph.units.clone(), &answers, found.clone());
        let found = found.take();
        if found.is_empty() {
            return result;
        }
        answers.extend(found);
    }
    Err(error(
        "E_GENERIC_LIMIT: too many calls wait for each other's type arguments; write some of them",
    ))
}

/// Checks the whole program once. What it learns about calls without type
/// arguments is left in `found`; the result counts only when that is empty.
fn checked_units(
    units: Vec<RawUnit>,
    (root_id, library_module, require_entry): (usize, bool, bool),
    mut report: Option<&mut BorrowReport<'_>>,
    answers: &inference::Answers,
    found: Rc<RefCell<inference::Answers>>,
) -> Result<Option<Program>, String> {
    if let Some(report) = &mut report {
        report.rows.clear();
    }
    let mut declarations = Declarations::build(units, answers, found)?;
    // Reading bodies for their loans also reads methods that nothing calls.
    declarations.found.borrow_mut().clear();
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
        if signature.public != Visibility::Public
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
    let mut functions: Vec<Option<Function>> = Vec::new();
    functions.resize_with(declarations.functions.len(), || None);
    let mut queue: VecDeque<usize> = (0..declarations.functions.len())
        .filter(|index| !declarations.functions[*index].checked_on_call)
        .collect();
    let mut mail_tasks = HashMap::new();
    let mut uses_text = declarations
        .actors
        .iter()
        .any(|actor| actor.fields.iter().any(|field| field.ty == Ty::Text));
    let mut uses_arrays = false;
    let mut uses_stdout = false;
    let mut uses_process = false;
    let mut uses_http = false;
    let mut awaits_future = false;
    let mut uses_cli = false;
    let mut uses_channel_probe = false;
    let mut starts_channels = false;
    let mut uses_futures = false;
    let mut uses_nio = false;
    let mut uses_files = false;
    let mut uses_http_get = false;
    // What the library's `http` file uses, apart from what the program itself uses.
    let mut web_client = BTreeSet::new();
    let (mut web_cli, mut web_get) = (false, false);
    let mut uses_durable_calls = false;
    let mut uses_env = false;
    let mut uses_cleanup = false;
    let mut tasks = Vec::new();
    let mut lambdas = Vec::new();
    let mut uses_pop = false;
    let mut uses_codepoints = false;
    let mut uses_double_text = false;
    let mut uses_split = false;
    let mut uses_dispatch = false;
    let mut uses_array_set = false;
    let mut serve_callbacks = HashSet::new();
    let mut scheduled = HashSet::new();
    declarations.request_row_methods()?;
    // Checking a body may ask for copies of generic functions, which have a place
    // already, and for row variants, which follow the declared functions.
    loop {
        let function_index = match queue.pop_front() {
            Some(index) => index,
            None if declarations.variant(functions.len()).is_some() => {
                functions.push(None);
                functions.len() - 1
            }
            None => break,
        };
        let variant = declarations.variant(function_index);
        let signature = match &variant {
            Some(variant) => variant.as_ref(),
            None => &declarations.functions[function_index],
        };
        let mut checker = Checker::new(&declarations, signature);
        checker.task_base = tasks.len();
        checker.lambda_base = lambdas.len();
        checker.audit = report.as_ref().map(|_| Audit::new());
        if let Some(audit) = &mut checker.audit
            && let Some(reason) = declarations.without_graph(signature)
        {
            audit.unsupported(reason);
        }
        let mut mail_task = None;
        let method_effects = match variant {
            Some(_) => None,
            None => declarations.mail_method_effects(function_index),
        };
        checker.member_effects = method_effects;
        let checked_body = checker.callable(&mut mail_task);
        if let (Some(report), Some(audit)) = (&mut report, checker.audit.take()) {
            let local = checked_body.as_ref().map(|_| ()).map_err(Clone::clone);
            let row = audit.report(&signature.name, function_index + 1, report, &local);
            report.rows.push(row);
        }
        let body = checked_body?;
        let called = std::mem::take(&mut *declarations.called_copies.borrow_mut());
        queue.extend(called.into_iter().filter(|index| scheduled.insert(*index)));
        functions[function_index] = Some(Function {
            routine: signature.routine,
            suspends: signature.suspends,
            spawns_tasks: !checker.tasks.is_empty() || checker.starts_channels,
            gives_task: false,
            actor: signature.actor.filter(|_| method_effects.is_none()),
            result: signature.result,
            parameters: signature.operands(),
            locals: checker.locals,
            local_types: checker.local_types,
            body,
        });
        uses_text |= checker.uses_text;
        uses_arrays |= checker.uses_arrays;
        uses_stdout |= checker.uses_stdout;
        uses_process |= checker.uses_process;
        uses_http |= checker.uses_http;
        awaits_future |= checker.awaits_future;
        let unit = &declarations.units[signature.unit];
        if unit.library.is_some() && unit.provider == Some(cli::Provider::HttpClient) {
            web_client.insert(function_index);
            web_cli |= checker.uses_cli;
            web_get |= checker.uses_http_get;
        } else {
            uses_cli |= checker.uses_cli;
            uses_http_get |= checker.uses_http_get;
        }
        uses_channel_probe |= checker.uses_channel_probe;
        starts_channels |= checker.starts_channels;
        uses_futures |= checker.uses_futures;
        uses_nio |= checker.uses_nio;
        uses_files |= checker.uses_files;
        uses_durable_calls |= checker.uses_durable_calls;
        uses_env |= checker.uses_env;
        uses_cleanup |= checker.uses_cleanup;
        tasks.extend(checker.tasks);
        lambdas.extend(checker.lambdas);
        if let Some(task) = mail_task {
            mail_tasks.insert(function_index, tasks.len());
            tasks.push(task);
        }
        uses_pop |= checker.uses_pop;
        uses_codepoints |= checker.uses_codepoints;
        uses_double_text |= checker.uses_double_text;
        uses_split |= checker.uses_split;
        uses_dispatch |= checker.uses_dispatch;
        uses_array_set |= checker.uses_array_set;
        serve_callbacks.extend(checker.serve_callbacks);
    }
    // Indexes stay stable, so a method that nothing calls keeps its place.
    let mut functions: Vec<_> = functions
        .into_iter()
        .enumerate()
        .map(|(at, checked)| checked.unwrap_or_else(|| declarations.functions[at].never_called()))
        .collect();
    uses_dispatch |= declarations.link_lambdas(lambdas, &mut functions);
    held::settle_layouts(&declarations, &mut functions, &mut tasks)?;
    let needs = held::resolve(&mut functions, &mut tasks)?;
    uses_cli |= needs.awaits_task || needs.discards_task || needs.keeps_task;
    uses_nio |= needs.discards_task;
    uses_http |= awaits_future && needs.awaits_runtime || needs.discards_response;
    // A server imports the same file for its proxy client. The functions that wait as
    // a command-line program does are part of it only if the server can reach one.
    if uses_http && !purity::reaches(&functions, &tasks, &web_client) {
        for index in web_client {
            functions[index] = declarations.functions[index].never_called();
        }
    } else {
        uses_cli |= web_cli;
        uses_http_get |= web_get;
    }
    purity::task_scopes(&declarations, &mut functions, &mut tasks, entry)?;
    purity::check(&declarations, &functions, &tasks)?;
    // A suspending main without HTTP is a CLI root even if nothing in it
    // names a CLI operation.
    if root_suspends && !uses_http {
        uses_cli = true;
    }
    // Errors that pass an `await` have a text, also when `main` is ordinary.
    uses_text |= uses_cli;
    if uses_cli && !uses_http {
        waits::bind(&declarations, &mut functions, &mut tasks)?;
    }
    // A function joins the tasks it started before it returns. That scope is
    // part of the typed task runtime, which also carries array access.
    if functions
        .iter()
        .enumerate()
        .any(|(index, function)| function.spawns_tasks && Some(index) != entry)
    {
        uses_arrays = true;
    }
    // A thread starts its function with the one argument it was given.
    let threads: Vec<usize> = declarations
        .thread_entries
        .borrow()
        .iter()
        .map(|thread| thread.function)
        .collect();
    let uses_array_view = columns::load_once(
        &declarations,
        &mut functions,
        &mut tasks,
        &mail_tasks.values().copied().collect(),
        serve_callbacks.iter().copied().chain(entry).chain(threads),
    );
    let channels = declarations
        .channel_types
        .borrow()
        .iter()
        .map(|ty| {
            let mut layout = declarations.task_value_layout(*ty)?;
            declarations.settle_functions(&mut layout)?;
            Ok(layout)
        })
        .collect::<Result<Vec<_>, String>>()?;
    uses_arrays |= declarations.actors.iter().any(ActorSignature::owned_state)
        || tasks.iter().any(|task| task.layout.is_some())
        || !channels.is_empty()
        || !declarations.thread_entries.borrow().is_empty();
    if uses_http && !mail_tasks.is_empty() {
        return Err(error(
            "general actors are not available in an HTTP server program yet",
        ));
    }
    let mail_actors = declarations.mail_programs(&mail_tasks);
    let actor_interfaces = declarations.actor_interfaces()?;
    let local_layouts = declarations.local_layouts(&functions, &tasks);
    let error_layouts = declarations.error_layouts();
    let (widths, widths_with_errors) = (declarations.widths(false), declarations.widths(true));
    let array_free = declarations.array_free_types();
    let plain_classes = declarations.classes.iter();
    let plain_classes = plain_classes.map(|class| declarations.plain_class(class));
    let plain_classes = plain_classes.collect();
    let threads = declarations.thread_entries.take();
    // Another pass follows while a call waits for its type arguments.
    if declarations.templates.sites.is_empty() {
        for warning in declarations.warnings.take() {
            eprintln!("{warning}");
        }
    }
    Ok(entry.map(|entry| Program {
        plain_classes,
        local_types: declarations.local_types.take(),
        builtin_calls: declarations.builtin_calls.take(),
        function_values: declarations.function_values.take(),
        other_constants: std::mem::take(&mut declarations.constants),
        mail_actors,
        actor_interfaces,
        widths,
        widths_with_errors,
        local_layouts,
        error_layouts,
        errors: declarations.error_identities(),
        functions,
        array_free,
        entry,
        uses_text,
        uses_arrays,
        uses_stdout,
        uses_process,
        root_suspends,
        uses_http,
        uses_cli,
        uses_channel_probe,
        starts_channels,
        uses_futures,
        keeps_tasks: needs.keeps_task,
        uses_nio,
        uses_files,
        uses_http_get,
        uses_durable_calls,
        uses_env,
        uses_cleanup,
        uses_pop,
        uses_codepoints,
        uses_double_text,
        uses_split,
        uses_dispatch,
        uses_array_set,
        uses_array_view,
        actors: declarations.actors,
        tasks,
        channels,
        threads,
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
    fn a_host_learns_the_types_an_actor_takes_keeps_and_answers() {
        let program = parse(
            r#"
            define enum Job { Write { text: String }, Stop }
            define actor Clerk as
              state { let Job last = Job.Stop; let Array<int> seen = new Array<int>(); }
              init(String first): void { }
              receive(ActorMail<Job | String> mail): void { }
            end
            define class Ask implements UnaryRequest<int> as pub val int value; end
            define unary actor Adder receives Ask sends int as
              receive(ActorMail<Ask> mail): int { return mail.value.value; }
            end
            pub fnc main(): int { return 0; }
            "#,
            &[],
        )
        .unwrap();
        let names = |types: &[ActorType]| {
            let names: Vec<_> = types.iter().map(|ty| ty.name.clone()).collect();
            names.join(" ")
        };
        let [clerk, adder] = &program.actor_interfaces[..] else {
            panic!("two actors")
        };
        assert_eq!((clerk.actor, clerk.name.as_str()), (0, "Clerk"));
        assert!(matches!(clerk.kind, ActorKind::Mail(0)));
        assert_eq!(names(&clerk.init), "String");
        assert_eq!(clerk.messages.len(), 2);
        assert!(clerk.messages[0].name.contains("Job"));
        assert_eq!(clerk.messages[1].name, "String");
        assert!(clerk.replies.is_empty());
        let state: Vec<_> = clerk.state.iter().flatten().collect();
        assert_eq!(state[0].name, clerk.messages[0].name);
        assert_eq!(state[1].name, "[int]");
        assert!(matches!(adder.kind, ActorKind::Request));
        assert!(names(&adder.messages).contains("Ask"));
        assert_eq!(names(&adder.replies), "int");
    }

    #[test]
    fn an_actor_says_whether_it_implements_a_protocol() {
        let program = parse(
            r#"
            define protocol Counting as
              initial Idle
              state Idle as on Start -> Done replies bool end
              terminal state Done
            end
            define class Start implements UnaryRequest<bool> as pub val int base; end
            define actor Quick implements Counting as
              receive(ActorMail<Start> mail): void { mail.respond_with(true).unwrap(); }
            end
            define actor Slow implements Counting as
              susp receive(ActorMail<Start> mail): void { mail.respond_with(true).unwrap(); }
            end
            define serial actor Open receives Start sends bool as
              receive(ActorMail<Start> mail): void { mail.respond_with(true).unwrap(); }
            end
            pub fnc main(): int { return 0; }
            "#,
            &[],
        )
        .unwrap();
        let said: Vec<_> = program
            .actors
            .iter()
            .map(|a| (a.name.as_str(), a.converses))
            .collect();
        assert_eq!(said, [("Quick", true), ("Slow", true), ("Open", false)]);
    }

    #[test]
    fn suspending_functions_have_layouts_for_their_locals() {
        let program = parse(
            r#"
            define class Late extends Error as
              pub val int by;
              pub val String who;
            end
            fnc plain(String s): int { return 1; }
            susp fnc waits(String s, Array<int> seen): int { await process.sleep_async(1); return seen.size; }
            susp fnc fails(Error given): int {
              try { await process.sleep_async(1); throw! new Late("late", 3, "me"); }
              catch (Late late) { await process.sleep_async(late.by); return given.message.length; }
            }
            pub susp fnc main(): int {
              val later = task<int> { await process.sleep_async(1); return 2; };
              val first = await waits("a", [1]);
              return first + await later;
            }
            "#,
            &[],
        );
        let program = match program {
            Ok(program) => program,
            Err(error) => panic!("{error}"),
        };
        assert_eq!(
            program.local_layouts.len(),
            program.functions.len() + program.tasks.len()
        );
        let of = |function: usize| &program.local_layouts[function];
        let waits = (program.functions.iter())
            .position(|function| function.suspends && function.parameters == 2)
            .unwrap();
        let plain = (program.functions.iter())
            .position(|function| !function.suspends && function.parameters == 1)
            .unwrap();
        assert!(of(plain).is_empty());
        let kinds: Vec<_> = (of(waits)[..2].iter())
            .map(|layout| {
                let layout = layout.as_ref().unwrap();
                layout.nodes[layout.root as usize].kind
            })
            .collect();
        assert_eq!(kinds, [3, 8]);
        let fails = (program.functions.iter())
            .position(|function| function.suspends && function.parameters == 1)
            .unwrap();
        let errors = (of(fails).iter().flatten())
            .filter(|layout| layout.nodes[layout.root as usize].kind == 11)
            .count();
        assert!(errors >= 2);
        let [Some(late)] = &program.error_layouts[..] else {
            panic!("one error class")
        };
        let kinds: Vec<_> = late.iter().map(|field| field.nodes[0].kind).collect();
        assert_eq!(kinds, [1, 3]);
        // A future stays on its host.
        assert!(of(program.entry).iter().any(Option::is_none));
    }

    #[test]
    fn a_waiting_function_knows_which_records_its_values_can_be() {
        let source = r#"
            define interface Source as susp next(): int; end
            define class One implements Source as pub val int n; pub susp fnc next(): int { await process.sleep_async(1); return self.n; } end
            define class Two implements Source as pub val String s; pub susp fnc next(): int { return self.s.length; } end
            susp fnc later(String s, int n): int { await process.sleep_async(1); return n; }
            susp fnc uses(Source source, (susp fnc(int) => int) call, rebind Future<int> kept): int {
              return await source.next() + await call(1) + await take! kept;
            }
            pub susp fnc main(): int {
              val bool yes = true;
              val text = "a";
              val Source other = new Two("b");
              return await uses(new One(1), susp |int n| : int -> yes ? n : text.length, task { return await later("c", 2); }) + await other.next();
            }"#;
        let program = match parse(source, &[]) {
            Ok(program) => program,
            Err(error) => panic!("{error}"),
        };
        let uses = (program.functions.iter())
            .position(|function| function.suspends && function.parameters == 3)
            .unwrap();
        // For each parameter, the kinds of the fields of each record that it can be.
        // A task belongs to its scope, so a `Future` is not one of the records.
        assert!(program.local_layouts[uses][2].is_none());
        let records: Vec<Vec<Vec<u32>>> = (program.local_layouts[uses][..2].iter())
            .map(|layout| {
                let layout = layout.as_ref().expect("a layout");
                let below = |at: u64| {
                    let node = &layout.nodes[at as usize];
                    layout.edges[node.child_begin as usize..][..node.child_count as usize].to_vec()
                };
                assert_eq!(layout.nodes[layout.root as usize].kind, 12);
                let fields = |record: &u64| {
                    let fields = below(*record);
                    fields
                        .iter()
                        .map(|at| layout.nodes[*at as usize].kind)
                        .collect()
                };
                below(layout.root).iter().map(fields).collect()
            })
            .collect();
        let (int, bool, text) = (1, 2, 3);
        assert_eq!(
            records,
            [vec![vec![int], vec![text]], vec![vec![text, bool]]]
        );
    }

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
    fn actor_send_keeps_reply_ownership_and_type_checks() {
        let source = r#"
            define class Add implements UnaryRequest<int> as pub val int n; end
            define serial actor Calc receives Add sends int as
                receive(ActorMail<Add> mail): void { mail.reply(mail.value.n + 1).unwrap(); }
            end
            pub susp fnc main(): int {
                val target = await spawn Calc();
                val answer = await target.send(new Add(41));
                stop! target;
                await target.get_done();
                return answer.unwrap();
            }
        "#;
        assert_eq!(check(source, &[]), Ok(()));
        let timed = source.replace("new Add(41)", "new Add(41), timeout_ms: 5000");
        assert_eq!(check(&timed, &[]), Ok(()));
        for invalid in [
            timed.replace("timeout_ms: 5000", "5000"),
            timed.replace("timeout_ms: 5000", "timeout_ms: false"),
            timed.replace("target.send", "target.ask"),
            source.replace("target.send", "target.request"),
            source.replace("mail.value.n + 1", "false"),
            source.replace("new Add(41)", "41"),
            source.replace("mail.reply", "mail.respond_with(1).unwrap(); mail.reply"),
            source
                .replace("val answer = await target.send", "target.send")
                .replace("return answer.unwrap()", "return 0"),
        ] {
            assert!(check(&invalid, &[]).is_err(), "{invalid}");
        }
    }

    #[test]
    fn a_request_error_has_a_code_and_a_message() {
        let source = r#"
            define class Add implements UnaryRequest<int> as pub val int n; end
            define serial actor Calc receives Add sends int as
                receive(ActorMail<Add> mail): void { mail.respond_with(mail.value.n + 1).unwrap(); }
            end
            fnc show(Result<int, RequestError> got): String {
                return match got over on Ok(n) -> to_string(n), on Err(e) -> to_string(e.code) + e.message end;
            }
            pub susp fnc main(): int {
                val target = await spawn Calc();
                val asked = task<Result<int, RequestError>> { return await target.send(new Add(41)); };
                stdio.println(show(await asked));
                stop! target;
                await target.get_done();
                return 0;
            }
        "#;
        assert_eq!(check(source, &[]), Ok(()));
        for (from, to) in [("e.message", "e.phase"), ("to_string(e.code)", "e.code")] {
            assert!(check(&source.replace(from, to), &[]).is_err(), "{to}");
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
            "val reply = await child.send(new Ask(1));",
            "val pending = child.send(new Ask(1)); val reply = await pending;",
        ] {
            assert_eq!(check(&source(body), &[]), Ok(()), "{body}");
        }
        for body in [
            "child.send(new Ask(1));",
            "val pending = child.send(new Ask(1));",
            "val pending = child.send(new Ask(1)); if process.unix_ms() > 0 do val reply = await pending; fi",
            "for (let int i = 0; i < 300; set i <- i + 1) { child.send(new Ask(i)); }",
            "for (let int i = 0; i < 300; set i <- i + 1) { val pending = child.send(new Ask(i)); if i > 1 do break; fi val reply = await pending; }",
        ] {
            let failure = check(&source(body), &[]).unwrap_err();
            assert!(
                failure.contains("the answer of an actor must be awaited"),
                "{body}: {failure}"
            );
        }
    }

    #[test]
    fn suspending_calls_end_their_shared_loans() {
        let decl = r#"
          define class Parcel as pub val int value; end
          susp fnc read_later(Parcel p): int {
            await process.sleep_async(10);
            return p.value;
          }
          susp fnc take_later(rebind Parcel p): int {
            await process.sleep_async(10);
            return p.value;
          }
          fnc combine(Parcel p, int n): int { return p.value + n; }
        "#;
        let main = |body: &str| format!("{decl} pub susp fnc main(): int {{ {body} }}");
        for body in [
            "val p = new Parcel(21); val n = read_later(p); val moved = take! p; return n + moved.value;",
            "val p = new Parcel(21); read_later(borrow! p); val moved = take! p; return moved.value;",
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
        // The loan is open at the suspension and ends after the read.
        assert!(
            rejected.find(r#""op":"ReadThrough""#).unwrap()
                < rejected.find(r#""op":"EndBorrow""#).unwrap()
        );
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
                    "define class Parcel as pub val int value; end fnc eat(rebind Parcel p): int {{ return p.value; }} fnc risky(): int {{ throw! new Error(\"x\"); }} pub susp fnc main(): int {{ {body} }}"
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
            "define class Parcel as pub val int value; end fnc eat(rebind Parcel p): bool { return p.value eq 21; } pub fnc main(): int { val p = new Parcel(21); if eat(take! p) do return 42; fi return 0; }",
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
            scope: None,
            importer_scope: None,
            package: None,
            importer_package: None,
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
            fnc consume(rebind Item first, Item second): int { return first.value+second.value; }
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
    fn a_type_has_a_word_for_its_case_and_each_cell() {
        let source = "define enum Color { Red, Green }
define enum Shape { Dot, Box { wide: int, high: int }, Line { size: int, color: Color } }
fnc color(): Color { return Color.Red; }
fnc shape(): Shape { return Shape.Dot; }
fnc maybe(): Option<Shape> { return None; }
fnc both(): Result<Option<Option<int>>, Error> { return Ok(None); }
pub fnc main(): int { return 0; }";
        let program = parse(source, &[]).unwrap();
        let words: Vec<usize> = (program.functions.iter())
            .map(|function| program.widths.of(function.result))
            .collect();
        // The fields of `Line` use the places of `Box`.
        assert_eq!(words, [1, 3, 4, 4, 1]);
    }

    #[test]
    fn a_result_shares_no_word_between_text_and_a_number() {
        let source = "fnc number(): Result<int, String> { return Ok(1); }
fnc text(): Result<String, int> { return Ok(\"\"); }
fnc texts(): Result<String, String> { return Ok(\"\"); }
fnc checked(): Result<String, Error> { return Ok(\"\"); }
fnc inner(): Option<Result<Option<String>, int>> { return None; }
pub fnc main(): int { return 0; }";
        let program = parse(source, &[]).unwrap();
        let of = |index: usize| program.functions[index].result;
        let (int, text) = (Ty::Int, Ty::Text);
        let words: Vec<Vec<Ty>> = (0..5)
            .map(|index| program.widths.words(of(index)))
            .collect();
        let expected = [
            vec![int, int, text],
            vec![int, text, int],
            vec![int, text],
            vec![int, text],
            vec![int, int, int, text],
        ];
        // In the last one the `int` shares the word that says whether there is a string.
        assert_eq!(words, expected);
        let schema = Declarations::sum_schema(of(0)).unwrap();
        // First `Err` and then `Ok`.
        assert_eq!(
            [0, 1].map(|case| program.widths.part(schema, case)),
            [(2, 1), (1, 1)]
        );
    }

    #[test]
    fn an_error_has_words_for_whoever_looks_into_it() {
        let source = "define class Far extends Error as pub val int at; pub val String name; end
define class Away extends Far as pub val bool very; end
define class Other extends Error as pub val String text; end
fnc far(): Result<String, Far> { return Ok(\"\"); }
pub fnc main(): int { return 0; }";
        let program = parse(source, &[]).unwrap();
        let (silent, widths) = (&program.widths, &program.widths_with_errors);
        let (int, text) = (Ty::Int, Ty::Text);
        // The code and the message, then `at`, `name`, `very` and `text`. The last one is at the place of `at`, but a string.
        let error = [int, text, int, text, int, text];
        assert_eq!(widths.words(Ty::Error), error);
        assert_eq!(widths.words(Ty::ErrorClass(0)), error);
        assert_eq!(silent.words(Ty::Error), [Ty::Error]);
        let fields = |class: usize| (0..3).filter_map(move |at| widths.error_field(class, at));
        assert_eq!(fields(0).collect::<Vec<_>>(), [2, 3]);
        assert_eq!(fields(1).collect::<Vec<_>>(), [2, 3, 4]);
        assert_eq!(fields(2).collect::<Vec<_>>(), [5]);
        assert_eq!(silent.error_field(0, 0), None);
        let result = program.functions[0].result;
        let all = [[int, text].as_slice(), &error].concat();
        assert_eq!(
            (widths.words(result), silent.words(result)),
            (all, vec![int, text])
        );
    }

    #[test]
    fn the_words_of_an_array_and_of_its_elements() {
        let source = "define class Row as pub val int at; pub val String name; end
fnc rows(): Array<Row> { let Array<Row> rows = []; return rows; }
fnc found(): Result<Array<int>, String> { return Err(\"\"); }
pub fnc main(): int { return 0; }";
        let program = parse(source, &[]).unwrap();
        let widths = &program.widths;
        let (rows, found) = (program.functions[0].result, program.functions[1].result);
        assert_eq!(widths.element(rows), Some([Ty::Int, Ty::Text].as_slice()));
        // An array and a string have no word in common.
        let [Ty::Int, numbers @ Ty::Array(_), Ty::Text] = widths.words(found)[..] else {
            panic!("{:?}", widths.words(found));
        };
        assert_eq!(widths.element(numbers), Some([Ty::Int].as_slice()));
        assert_eq!(widths.element(Ty::Int), None);
        let schema = Declarations::sum_schema(found).unwrap();
        assert_eq!(widths.word_of_schema(schema, 1), Some(numbers));
    }

    #[test]
    fn every_case_of_a_match_may_reply_once() {
        let actor = |body: &str| {
            format!(
                "define class N implements UnaryRequest<R> as pub val int n; end define class R as pub val int r; end
                 define enum Way {{ Up, Down }}
                 fnc half(int n): Option<int> {{ if n > 3 {{ return Some(n); }} return None; }}
                 fnc way(int n): Way {{ if n > 3 {{ return Way.Up; }} return Way.Down; }}
                 define serial actor A receives N sends R as
                   state {{ let int n = 0; }}
                   receive(ActorMail<N> mail): void using state.read, state.write {{ {body} }}
                 end
                 pub fnc main(): int {{ return 0; }}"
            )
        };
        for (head, first, second) in [
            ("do match half(mail.value.n) over", "on Some(v)", "on None"),
            ("do match way(mail.value.n) over", "on Up", "on Down"),
        ] {
            let both = |one: &str, other: &str, after: &str| {
                actor(&format!(
                    "{head} {first} -> {{ {one} }} {second} -> {{ {other} }} end {after}"
                ))
            };
            let reply = "mail.respond_with(new R(1));";
            let leaving = "mail.respond_with(new R(1)); return;";
            for accepted in [
                both(reply, reply, ""),
                both(leaving, "", reply),
                both("", leaving, reply),
                both(leaving, leaving, ""),
            ] {
                parse(&accepted, &[]).unwrap_or_else(|failure| panic!("{accepted}: {failure}"));
            }
            for refused in [
                both(reply, "", reply),
                both("", reply, reply),
                both(reply, reply, reply),
                both(leaving, reply, reply),
            ] {
                let failure = parse(&refused, &[]).err().unwrap();
                assert!(failure.contains("explicit reply"), "{refused}: {failure}");
            }
        }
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
          fnc inspect(Cell target): int { return target.value; }
          fnc conflict(mut Cell target, Cell other): int {
            return target.value + other.value;
          }
          fnc reverse(Cell other, mut Cell target): int {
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
            "val cell = new Cell(); val view = borrow! cell; val Writer writer = new SetWriter(); writer.write(borrow! cell); return view.value;",
            "val cell = new Cell(); val view = borrow! cell; val probe = new CtorProbe(borrow! cell); return view.value;",
        ] {
            assert!(check(&main(body), &[]).is_err(), "{body}");
            // Without a later read, the loan is over before the write.
            if let Some(unused) = body.strip_suffix("return view.value;") {
                let unused = main(&format!("{unused} return 0;"));
                assert!(check(&unused, &[]).is_ok(), "{:?}", check(&unused, &[]));
            }
        }
        // A `mut` parameter may keep its value, but only when the call gives it up.
        let escape = |argument: &str| {
            format!(
                "{declarations} fnc escape(mut Cell target): Cell {{ return target; }} pub fnc main(): int {{ val cell = new Cell(); val kept = escape({argument}); return kept.value; }}"
            )
        };
        assert!(
            check(&escape("take! cell"), &[]).is_ok(),
            "{:?}",
            check(&escape("take! cell"), &[])
        );
        let diagnostic = check(&escape("borrow! cell"), &[]).unwrap_err();
        assert!(diagnostic.contains("E_OWNERSHIP"), "{diagnostic}");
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
            // The response future keeps the exchange, so the body needs it.
            diagnostic.contains("E_OWNERSHIP: the body keeps parameter exchange"),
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
        // Storing the response keeps the exchange, so only a loan is refused.
        let called = |argument: &str| {
            format!(
                r#"{store}
          define actor Echo as
            susp receive(ActorMail<String> mail): void {{
              val exchange = http.claim(mail.value);
              val stop = middleware({argument});
              return;
            }}
          end
        "#
            )
        };
        assert!(
            check(&called("take! exchange"), &[]).is_ok(),
            "{:?}",
            check(&called("take! exchange"), &[])
        );
        let diagnostic = check(&called("borrow! exchange"), &[]).unwrap_err();
        assert!(diagnostic.contains("E_OWNERSHIP"), "{diagnostic}");
        let independent_future = format!(
            r#"{declarations}
              fnc response(mut Cell target, rebind mut HttpExchange exchange): Future<void> {{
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
            let unit = Parser::new(source, &[])
                .unwrap()
                .unit(false, false)
                .unwrap();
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
            "val borrowed = mail.value; await emit(take! mail.value); val n = borrowed.n;",
            "await emit(mail.value);",
        ] {
            assert!(check(&source(body), &[]).is_err(), "{body}");
        }
        // The loan ends after its last use.
        let ended = "val borrowed = mail.value; val n = borrowed.n; await emit(take! mail.value);";
        assert!(check(&source(ended), &[]).is_ok());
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
  val first = await reader.send(new Ping(42));
  val second = await reader.send(new Probe(true));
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
                "susp fnc bad(NioReader input): void { await input.close_async(); }",
                &[]
            )
            .is_err()
        );
    }
    #[test]
    fn reading_or_writing_a_socket_parameter_needs_mut() {
        let read = "val b = await input.read_owned_bytes_async(8); b.close();";
        let write = "await output.write_owned_bytes_async(Bytes.empty());";
        let both =
            "val b = await c.read_owned_bytes_async(8); await c.write_owned_bytes_async(take! b);";
        let close = |name: &str| format!("await {name}.close_async();");
        let split = "val (input, output) = c.split();";
        let in_task = format!(
            "val t = task<int> {{ {read} {} return 0; }}; await t;",
            close("input")
        );
        let cases = [
            ("NioReader input", format!("{read} {}", close("input"))),
            ("NioWriter output", format!("{write} {}", close("output"))),
            ("NioConnection c", format!("{both} {}", close("c"))),
            ("NioReader input", in_task),
        ];
        for (parameter, body) in &cases {
            let source =
                |mode: &str| format!("susp fnc use_it({mode} {parameter}): void {{ {body} }}");
            let accepted = check(&source("mut"), &[]);
            assert!(accepted.is_ok(), "{body}: {accepted:?}");
            let refused = check(&source("rebind"), &[]).unwrap_err();
            assert!(refused.contains("E_MUTABILITY"), "{body}: {refused}");
        }
        // Closing and splitting consume the socket, so `rebind` is enough. The
        // halves of a split and an accepted connection are locals that own them.
        let halves = format!(
            "{split} {read} {write} {} {}",
            close("input"),
            close("output")
        );
        for (parameter, body) in [
            ("rebind NioReader input", close("input")),
            ("rebind NioConnection c", close("c")),
            ("rebind NioConnection c", halves),
        ] {
            let source = format!("susp fnc use_it({parameter}): void {{ {body} }}");
            assert!(
                check(&source, &[]).is_ok(),
                "{body}: {:?}",
                check(&source, &[])
            );
        }
        for declared in ["val", "let"] {
            let source = format!(
                "pub susp fnc main(): int {{ val l = await network.listen_async(\"127.0.0.1\", 0);
                 {declared} c = await l.accept_async(); {both} {} {} return 0; }}",
                close("c"),
                close("l")
            );
            assert!(
                check(&source, &[]).is_ok(),
                "{declared}: {:?}",
                check(&source, &[])
            );
        }
    }
    /// A loop lends the field that it reads, and no other one.
    #[test]
    fn a_loop_over_a_field_leaves_the_other_fields_free() {
        let program = |run: &str, main: &str| {
            format!(
                "define class C as pub let mut int x = 1; end
                 define class Bag as
                   pub let mut Array<C> items;
                   pub let mut Array<C> others;
                   pub let mut int total = 0;
                   pub let mut C last;
                   constructor() {{ self.items = [new C()]; self.others = [new C()]; self.last = new C(); }}
                   pub grow(mut self)(): void {{ self.items.add(new C()); }}
                   pub run(mut self)(): void {{ {run} }}
                 end
                 define class Box as
                   pub let mut int total = 0;
                   pub let mut Bag bag;
                   constructor() {{ self.bag = new Bag(); }}
                 end
                 pub fnc main(): int {{ {main} }}"
            )
        };
        let bag = "let mut Bag b = new Bag();";
        for run in [
            "for (const v of self.items) { self.total = self.total + v.x; }",
            "for (const v of self.items) { self.last = new C(); self.total = v.x; }",
            "for (const v of self.items) { for (const w of self.others) { self.total = v.x + w.x; } }",
            "for (const v of self.items) { self.total = v.x; } self.items = [new C()];",
        ] {
            let source = program(run, &format!("{bag} b.run(); return b.total;"));
            assert!(
                check(&source, &[]).is_ok(),
                "{run}: {:?}",
                check(&source, &[])
            );
        }
        for run in [
            "for (const v of self.items) { self.items = [new C()]; }",
            "for (const v of self.items) { self.grow(); }",
            "for (const v of self.items) { self.items.add(new C()); }",
            "for (const v of self.items) { for (const w of self.others) { self.items = [new C()]; } }",
            "for (const v of self.items) { for (const w of self.others) { self.others = [new C()]; } }",
        ] {
            let source = program(run, &format!("{bag} b.run(); return b.total;"));
            let error = check(&source, &[]).expect_err(run);
            assert!(error.contains("E_BORROW"), "{run}: {error}");
        }
        for (main, accepted) in [
            ("for (const v of b.items) { b.total = v.x; }", true),
            ("for (const v of b.items) { b.items = [new C()]; }", false),
            // A loan of a part: its fields are not those of the lender.
            (
                "let mut Box o = new Box(); val p = borrow! mut o.bag; for (const v of p.items) { o.bag = new Bag(); }",
                false,
            ),
            (
                "let mut Box o = new Box(); for (const v of o.bag.items) { o.bag = new Bag(); }",
                false,
            ),
        ] {
            let source = program("", &format!("{bag} {main} return b.total;"));
            let result = check(&source, &[]);
            assert_eq!(result.is_ok(), accepted, "{main}: {result:?}");
        }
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
            "val exclusive = borrow! mut m; return exclusive.reading + b.reading;",
        ] {
            let source = program(&format!("{shared_loans} {tail}"));
            assert!(check(&source, &[]).is_err(), "{tail}");
        }
        let unused = program(&format!(
            "{shared_loans} val exclusive = borrow! mut m; return exclusive.reading;"
        ));
        assert!(check(&unused, &[]).is_ok(), "{:?}", check(&unused, &[]));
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
          val size = pair.right.size;
          return size + loan.size;
        }"#;
        for end in ["return loan.size;", "return pair.right.size;"] {
            let positive = source
                .replace("val size = pair.right.size;", "")
                .replace("return size + loan.size;", end);
            assert!(check(&positive, &[]).is_ok(), "{:?}", check(&positive, &[]));
        }
        assert!(check(source, &[]).is_err());
    }
}
