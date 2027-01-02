// Shared bounded scalar syntax and direct-function graph parser.
use crate::frontend::{
    primitive_spelling::{canonical_after, is_type_name},
    skip_block_comment, validate_source_envelope,
};
use std::collections::{HashMap, HashSet};

const MAX_SOURCE: usize = 16 * 1024;
const MAX_FUNCTION_TOKENS: usize = 512;
const MAX_UNIT_TOKENS: usize = 4096;
const MAX_RETURN_GUARDS: usize = 16;
// Function-level `val` locals. Linked-native lowering gives each one SSA value
// evaluated exactly once in lexical order, so this is a parse budget only.
pub(crate) const FUNCTION_LOCAL_LIMIT: usize = 16;
// Functions per standalone linked translation unit (call depth is bounded
// separately by the linked core).
pub(crate) const LINKED_MAX_FUNCTIONS: usize = 32;
const MAX_SET_JOINS: usize = 16;
const MAX_DEPTH: usize = 32;
const MAX_EXPANSION: usize = 2048;

type IndexMetadata = Vec<Option<Vec<(String, IndexBindingKind)>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScalarType {
    Int,
    Bool,
    Text,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShiftOp {
    Left,
    LogicalRight,
    ArithmeticRight,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Raw {
    Literal(i64),
    Bool(bool),
    Text(String),
    Typed(ScalarType, Box<Raw>),
    ReplaceLiteral(Box<Raw>, Box<Raw>, Box<Raw>),
    Not(Box<Raw>),
    Eq(Box<Raw>, Box<Raw>),
    Ne(Box<Raw>, Box<Raw>),
    BitAnd(Box<Raw>, Box<Raw>),
    Shift(ShiftOp, Box<Raw>, Box<Raw>),
    Lt(Box<Raw>, Box<Raw>),
    Le(Box<Raw>, Box<Raw>),
    Gt(Box<Raw>, Box<Raw>),
    Ge(Box<Raw>, Box<Raw>),
    And(Box<Raw>, Box<Raw>),
    Or(Box<Raw>, Box<Raw>),
    Xor(Box<Raw>, Box<Raw>),
    If(Box<Raw>, Box<Raw>, Box<Raw>),
    Name(String),
    Add(Box<Raw>, Box<Raw>),
    Sub(Box<Raw>, Box<Raw>),
    Mul(Box<Raw>, Box<Raw>),
    Div(Box<Raw>, Box<Raw>),
    Call(String, Vec<Raw>),
    // Call-operand metadata; never admitted as an ordinary expression.
    NamedActual(String, Box<Raw>),
    Tuple(Vec<Raw>),
    TuplePattern(Vec<Raw>, Vec<Option<String>>, Box<Raw>),
    // Count one coverage hit, then evaluate the value. Only the coverage
    // parse creates this; the counter is the index into CoverPlan::sites.
    Cover(u32, Box<Raw>),
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Fn {
    pub(crate) public: bool,
    pub(crate) name: String,
    pub(crate) params: Vec<String>,
    pub(crate) param_types: Vec<ScalarType>,
    pub(crate) return_type: ScalarType,
    pub(crate) locals: Vec<(String, Raw)>,
    pub(crate) result: Raw,
}
// Keep the alternate scalar frontend aligned with the primary lexer.
// These are nominal sum types/constructors, never scalar callable aliases.
pub(crate) fn reserved_sum_name(word: &str) -> bool {
    matches!(word, "Option" | "Result" | "Some" | "None" | "Ok" | "Err")
}
/// `<-` is one token only after `set name`. In an expression, `a <-1` is
/// still a comparison with a negative number.
fn follows_set_target(tokens: &[String]) -> bool {
    let [.., set, target] = tokens else {
        return false;
    };
    set == "set" && target.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}
fn lex_scalar(text: &str, linked_text: bool) -> Result<Vec<String>, String> {
    if text.len() > MAX_SOURCE {
        return Err("E_PIPE_SOURCE_LIMIT".into());
    }
    if !linked_text && !text.is_ascii() {
        return Err("E_PIPE_ASCII_SUBSET".into());
    }
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' | b'\r' | b'\n' => {
                i += 1;
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                i += 2;
                while i < bytes.len() && !matches!(bytes[i], b'\n' | b'\r') {
                    i += 1;
                }
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i = skip_block_comment(bytes, i)?;
                continue;
            }
            _ => {}
        }
        if tokens.len() >= MAX_UNIT_TOKENS {
            return Err("E_PIPE_TOKEN_LIMIT".into());
        }
        let start = i;
        if linked_text && matches!(bytes[i], b'"' | b'\'') {
            i = crate::frontend::quoted_source::scan_quoted(text, i)?;
        } else if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            // The long marker is contiguous and only follows the exact word return.
            if &text[start..i] == "return" && bytes.get(i) == Some(&b'?') {
                i += 1;
                if bytes.get(i) == Some(&b'=') {
                    i += 1;
                }
            }
        } else if bytes[i..].starts_with(b"^^") {
            // Integer bitwise XOR (atto-spec ch. 22). Never the boolean xor.
            i += 2;
        } else if bytes[i..].starts_with(b"^?") {
            i += 2;
            if bytes.get(i) == Some(&b'=') {
                i += 1;
            }
        } else if bytes[i].is_ascii_digit() {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
        } else if bytes[i..].starts_with(b"<<<") || bytes[i..].starts_with(b">>>") {
            i += 3;
        } else if (bytes[i..].starts_with(b"<-") && follows_set_target(&tokens))
            || bytes[i..].starts_with(b"|>")
            || bytes[i..].starts_with(b"<|")
            || bytes[i..].starts_with(b"->")
            || bytes[i..].starts_with(b"&&")
            || bytes[i..].starts_with(b"||")
            || bytes[i..].starts_with(b"==")
            || bytes[i..].starts_with(b"!=")
            || bytes[i..].starts_with(b"<=")
            || bytes[i..].starts_with(b">=")
        {
            i += 2;
        } else if b"(){}[]:,;.+-*/=!|^&<>?".contains(&bytes[i]) {
            i += 1;
        } else {
            return Err("E_PIPE_LEX_UNSUPPORTED".into());
        }
        let token = &text[start..i];
        if reserved_sum_name(token) {
            return Err("E_PIPE_TAGGED_SUM_UNSUPPORTED: typed Option/Result/trap is unsupported by the Cranelift scalar backend".into());
        }
        let token = canonical_after(tokens.last().map(String::as_str), token);
        tokens.push(token.to_owned());
    }
    // Reserved fnc tokens identify declaration boundaries in valid source.
    // Check every segment before recursive parsing; malformed segments still
    // fail the grammar, and the aggregate lexer cap always applies.
    let mut start = 0;
    for i in 0..tokens.len() {
        let boundary = (tokens[i] == "pub" && tokens.get(i + 1).is_some_and(|t| t == "fnc"))
            || (tokens[i] == "fnc" && (i == 0 || tokens[i - 1] != "pub"));
        if boundary {
            if i - start > MAX_FUNCTION_TOKENS {
                return Err("E_PIPE_TOKEN_LIMIT".into());
            }
            start = i;
        }
    }
    if tokens.len() - start > MAX_FUNCTION_TOKENS {
        return Err("E_PIPE_TOKEN_LIMIT".into());
    }
    tokens.push("<eof>".into());
    Ok(tokens)
}
pub(crate) const LINKED_MAX_ARITY: usize = 12;
// Temporary control-flow tree. The source parser admits only returns and
// restricted scalar conditional statements and function-level integer rebindings.
// No branch-local assignments, addressable storage or effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IndexBindingKind {
    Immutable,
    Mutable,
    Set,
}
enum ReturnFlow {
    Return(Raw),
    // A checked, once-only integer declaration or new SSA version.
    Bind {
        name: String,
        init: Raw,
        index_kind: Option<IndexBindingKind>,
        tail: Box<ReturnFlow>,
    },
    If {
        condition: Raw,
        yes: Box<ReturnFlow>,
        no: Option<Box<ReturnFlow>>,
        after: Option<Box<ReturnFlow>>,
    },
    // Coverage only: count a hit, then run the flow. Without a flow it falls
    // through, which gives the missing else an outcome of its own.
    Cover(u32, Option<Box<ReturnFlow>>),
}
impl ReturnFlow {
    fn falls(&self) -> bool {
        match self {
            Self::Return(_) => false,
            Self::Bind { tail, .. } => tail.falls(),
            Self::Cover(_, flow) => flow.as_ref().is_none_or(|flow| flow.falls()),
            Self::If { yes, no, after, .. } => {
                (yes.falls() || no.as_ref().is_none_or(|branch| branch.falls()))
                    && after.as_ref().is_none_or(|suffix| suffix.falls())
            }
        }
    }
}
// Count expression nodes before cloning a continuation. Keep the same
// bounded expansion envelope even when nested paths duplicate a suffix.
fn raw_nodes(value: &Raw) -> usize {
    match value {
        Raw::Literal(_) | Raw::Bool(_) | Raw::Name(_) | Raw::Text(_) => 1,
        Raw::Not(v) | Raw::NamedActual(_, v) | Raw::Typed(_, v) => 1 + raw_nodes(v),
        // Probes must not change which programs fit the expansion budget.
        Raw::Cover(_, v) => raw_nodes(v),
        Raw::Add(a, b)
        | Raw::Sub(a, b)
        | Raw::Mul(a, b)
        | Raw::Div(a, b)
        | Raw::Eq(a, b)
        | Raw::Ne(a, b)
        | Raw::BitAnd(a, b)
        | Raw::Shift(_, a, b)
        | Raw::Lt(a, b)
        | Raw::Le(a, b)
        | Raw::Gt(a, b)
        | Raw::Ge(a, b)
        | Raw::And(a, b)
        | Raw::Or(a, b)
        | Raw::Xor(a, b) => 1 + raw_nodes(a) + raw_nodes(b),
        Raw::If(c, y, n) | Raw::ReplaceLiteral(c, y, n) => {
            1 + raw_nodes(c) + raw_nodes(y) + raw_nodes(n)
        }
        Raw::Call(_, args) | Raw::Tuple(args) => 1 + args.iter().map(raw_nodes).sum::<usize>(),
        Raw::TuplePattern(args, _, body) => {
            1 + raw_nodes(body) + args.iter().map(raw_nodes).sum::<usize>()
        }
    }
}
fn spend_flow_budget(budget: &mut usize, n: usize) -> Result<(), String> {
    *budget = budget.checked_sub(n).ok_or("E_PIPE_EXPANSION_LIMIT")?;
    Ok(())
}
fn lower_return_flow<'a>(
    flow: Option<&'a ReturnFlow>,
    mut continuation: Vec<&'a ReturnFlow>,
    budget: &mut usize,
    depth: usize,
) -> Result<Raw, String> {
    if depth > MAX_DEPTH {
        return Err("E_PIPE_DEPTH".into());
    }
    let flow = match flow {
        Some(flow) => flow,
        None => continuation.pop().ok_or("E_PIPE_PARSE expected return")?,
    };
    match flow {
        // Same depth and budget as the plain program. Paths that share a
        // suffix also share its counters, so clones count as one site.
        ReturnFlow::Cover(site, flow) => Ok(Raw::Cover(
            *site,
            Box::new(lower_return_flow(flow.as_deref(), continuation, budget, depth)?),
        )),
        ReturnFlow::Return(value) => {
            spend_flow_budget(budget, raw_nodes(value))?;
            Ok(value.clone())
        }
        ReturnFlow::Bind {
            name, init, tail, ..
        } => {
            // Reuse the existing checked once-only integer binding IR. The
            // initializer is evaluated only on the path reaching this node.
            spend_flow_budget(budget, 1 + raw_nodes(init))?;
            let body = lower_return_flow(Some(tail), continuation, budget, depth + 1)?;
            Ok(Raw::TuplePattern(
                vec![init.clone()],
                vec![Some(name.clone())],
                Box::new(body),
            ))
        }
        ReturnFlow::If {
            condition,
            yes,
            no,
            after,
        } => {
            spend_flow_budget(budget, 1 + raw_nodes(condition))?;
            if let Some(suffix) = after.as_deref() {
                continuation.push(suffix);
            }
            let y = lower_return_flow(Some(yes), continuation.clone(), budget, depth + 1)?;
            let n = lower_return_flow(no.as_deref(), continuation, budget, depth + 1)?;
            Ok(Raw::If(
                Box::new(condition.clone()),
                Box::new(y),
                Box::new(n),
            ))
        }
    }
}
/// One coverage site; `key` is the unit-local atto.tool-hooks.v1 site key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CoverSite {
    pub(crate) kind: &'static str,
    pub(crate) function: String,
    pub(crate) key: String,
}
// Ordinals of the function being parsed, counted in check order: a statement
// before its parts, an arm after its body, a missing else after every arm.
#[derive(Default)]
struct CoverPlan {
    sites: Vec<CoverSite>,
    function: String,
    statement: usize,
    guard: usize,
    event: usize,
}
impl CoverPlan {
    fn push(&mut self, kind: &'static str, key: String) -> u32 {
        self.event += 1;
        self.sites.push(CoverSite {
            kind,
            function: self.function.clone(),
            key,
        });
        // The unit token limit bounds the number of sites.
        (self.sites.len() - 1) as u32
    }
}
fn covered(site: Option<u32>, value: Raw) -> Raw {
    match site {
        Some(site) => Raw::Cover(site, Box::new(value)),
        None => value,
    }
}
fn covered_flow(site: Option<u32>, flow: ReturnFlow) -> ReturnFlow {
    match site {
        Some(site) => ReturnFlow::Cover(site, Some(Box::new(flow))),
        None => flow,
    }
}
enum LinkScope<'a> {
    Standalone,
    #[allow(dead_code)] // Standalone linked-text parser is CLI-owned.
    File,
    Entry {
        aliases: &'a HashSet<String>,
        exports: &'a HashMap<String, String>,
        direct: &'a HashMap<String, String>,
    },
    Module {
        prefix: &'a str,
        aliases: &'a HashSet<String>,
        exports: &'a HashMap<String, String>,
        direct: &'a HashMap<String, String>,
    },
}

struct Parser<'a> {
    cover: Option<CoverPlan>,
    tokens: Vec<String>,
    at: usize,
    max_arity: usize,
    source_tuple_or_named: bool,
    link_scope: LinkScope<'a>,
}
impl<'a> Parser<'a> {
    fn new(src: &str, max_arity: usize) -> Result<Self, String> {
        Self::with_scope(src, max_arity, LinkScope::Standalone)
    }
    fn with_scope(src: &str, max_arity: usize, link_scope: LinkScope<'a>) -> Result<Self, String> {
        let tokens = lex_scalar(src, !matches!(link_scope, LinkScope::Standalone))?;
        let modules = match link_scope {
            LinkScope::Entry { aliases, .. } | LinkScope::Module { aliases, .. } => Some(aliases),
            LinkScope::Standalone | LinkScope::File => None,
        };
        let modules = modules.into_iter().flatten().map(String::as_str);
        let tokens = crate::module_names::normalize(tokens, modules)?;
        Ok(Self {
            link_scope,
            ..Self::from_tokens(tokens, max_arity)
        })
    }
    fn from_tokens(tokens: Vec<String>, max_arity: usize) -> Self {
        Self {
            cover: None,
            tokens,
            at: 0,
            max_arity,
            source_tuple_or_named: false,
            link_scope: LinkScope::Standalone,
        }
    }
    fn cover_function(&mut self, name: &str, arity: usize) -> Option<u32> {
        let plan = self.cover.as_mut()?;
        plan.function = format!("{name}/{arity}");
        (plan.statement, plan.guard, plan.event) = (0, 0, 0);
        Some(plan.push("function", plan.function.clone()))
    }
    fn cover_statement(&mut self) -> Option<u32> {
        let plan = self.cover.as_mut()?;
        let key = format!("{}/site/{}", plan.function, plan.statement);
        plan.statement += 1;
        Some(plan.push("region", key))
    }
    /// Take the arm's number before its body: a nested if numbers its own.
    fn cover_guard(&mut self) -> usize {
        self.cover.as_mut().map_or(0, |plan| {
            plan.guard += 1;
            plan.guard - 1
        })
    }
    fn cover_arm(&mut self, guard: usize) -> Option<u32> {
        let plan = self.cover.as_mut()?;
        let key = format!("{}/g{guard}", plan.function);
        Some(plan.push("branch", key))
    }
    fn cover_missing_else(&mut self) -> Option<u32> {
        let plan = self.cover.as_mut()?;
        let key = format!("{}/coverage/{}", plan.function, plan.event);
        Some(plan.push("branch", key))
    }
    fn cover_refuses(&self, construct: &str) -> Result<(), String> {
        match self.cover {
            Some(_) => Err(format!(
                "E_COVERAGE_UNSUPPORTED: {construct} has no coverage hooks in this backend"
            )),
            None => Ok(()),
        }
    }
    fn peek(&self) -> &str {
        &self.tokens[self.at]
    }
    fn eat(&mut self, expected: &str) -> bool {
        if self.peek() != expected {
            return false;
        }
        self.at += 1;
        true
    }
    fn need(&mut self, expected: &str) -> Result<(), String> {
        if !self.eat(expected) {
            return Err(format!("E_PIPE_PARSE expected {expected}"));
        }
        Ok(())
    }
    fn name(&mut self) -> Result<String, String> {
        let word = self.peek();
        if !word
            .bytes()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
            || !word.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'.')
            || is_type_name(word)
            || matches!(
                word,
                "pub"
                    | "fnc"
                    | "int"
                    | "val"
                    | "let"
                    | "return"
                    | "true"
                    | "false"
                    | "bool"
                    | "boolean"
                    | "and"
                    | "or"
                    | "xor"
                    | "not"
                    | "eq"
                    | "neq"
                    | "if"
                    | "then"
                    | "do"
                    | "fi"
                    | "else"
                    | "actor"
                    | "unsafe"
                    | "await"
                    | "susp"
                    | "suspends"
                    | "async"
                    | "critical"
                    | "try"
                    | "catch"
                    | "finally"
                    | "trap"
                    | "panic"
                    | "raise"
                    | "throw"
                    | "take"
                    | "borrow"
                    | "copy"
                    | "share"
                    | "drop"
                    | "pin"
                    | "rt"
                    | "io"
                    | "stdio"
                    | "process"
                    | "spawn"
                    | "select"
                    | "import"
                    | "module"
                    | "define"
                    | "namespace"
                    | "use"
                    | "pipe"
                    | "rpipe"
                    | "sync"
                    | "task"
                    | "yield"
                    | "freeze"
                    | "weak"
                    | "ref"
                    | "deref"
                    | "unref"
                    | "seq"
                    | "new"
                    | "macro"
                    | "const"
                    | "match"
                    | "Mutex"
                    | "Record"
                    | "Map"
                    | "Entry"
            )
        {
            return Err("E_PIPE_NAME".into());
        }
        let name = word.to_owned();
        self.at += 1;
        Ok(name)
    }
    /// `set x <- e` is the canonical spelling; `set x = e` is the older one.
    fn set_arrow(&mut self) -> Result<(), String> {
        if self.eat("<-") {
            return Ok(());
        }
        self.need("=")
    }
    fn binding_name(&mut self) -> Result<String, String> {
        let name = self.name()?;
        if let LinkScope::Entry {
            aliases, direct, ..
        }
        | LinkScope::Module {
            aliases, direct, ..
        } = &self.link_scope
            && (aliases.contains(&name) || direct.contains_key(&name))
        {
            return Err("E_LINK_MODULE_ALIAS_SHADOW".into());
        }
        Ok(name)
    }
    fn linked_text(&self) -> bool {
        !matches!(self.link_scope, LinkScope::Standalone)
    }
    fn unqualified_call(&self, name: String) -> String {
        match self.link_scope {
            LinkScope::Module { prefix, direct, .. } => direct
                .get(&name)
                .cloned()
                .unwrap_or_else(|| format!("{prefix}.{name}")),
            LinkScope::Entry { direct, .. } => direct.get(&name).cloned().unwrap_or(name),
            _ => name,
        }
    }
    fn call_target(&mut self, name: String) -> Result<String, String> {
        if !self.eat(".") {
            return Ok(self.unqualified_call(name));
        }
        let member = self.name()?;
        let (LinkScope::Entry { exports, .. } | LinkScope::Module { exports, .. }) =
            &self.link_scope
        else {
            return Err("E_LINK_MODULE_QUALIFICATION".into());
        };
        exports
            .get(&format!("{name}.{member}"))
            .cloned()
            .ok_or_else(|| "E_LINK_MODULE_MEMBER_NOT_PUBLIC_OR_MISSING".into())
    }
    fn args(&mut self, depth: usize) -> Result<Vec<Raw>, String> {
        self.need("(")?;
        let mut args = Vec::new();
        if self.peek() != ")" {
            loop {
                let label = if self
                    .tokens
                    .get(self.at + 1)
                    .is_some_and(|s| s == ":" || s == "=")
                {
                    let name = self.name()?;
                    let colon = self.eat(":");
                    if !colon {
                        self.need("=")?;
                    }
                    if colon && self.peek() == "=" {
                        return Err("E_LINK_PAIR_UNSUPPORTED".into());
                    }
                    Some(name)
                } else {
                    None
                };
                let value = self.expr(0, depth + 1, None)?;
                args.push(match label {
                    Some(name) => {
                        self.source_tuple_or_named = true;
                        Raw::NamedActual(name, Box::new(value))
                    }
                    None => value,
                });
                if args.len() > self.max_arity {
                    return Err("E_PIPE_ARITY_LIMIT".into());
                }
                if !self.eat(",") {
                    break;
                }
            }
        }
        self.need(")")?;
        Ok(args)
    }
    // Restricted bool partition. Existing linked-native typed If and
    // TuplePattern nodes supply lazy branching and integer-only, once-only
    // bindings. No cleanup, mutation, guard, wildcard or arbitrary statement.
    fn closed_bool_match(&mut self, depth: usize) -> Result<Raw, String> {
        if depth > MAX_DEPTH {
            return Err("E_PIPE_DEPTH".into());
        }
        self.cover_refuses("match")?;
        let subject = self.expr(0, depth + 1, None)?;
        self.need("over")?;
        let mut arms: [Option<Raw>; 2] = [None, None];
        for _ in 0..2 {
            self.need("on")?;
            let index = if self.eat("true") {
                1
            } else if self.eat("false") {
                0
            } else {
                return Err("E_LINK_MATCH_BOOL_PATTERN".into());
            };
            if arms[index].is_some() {
                return Err("E_LINK_MATCH_DUPLICATE".into());
            }
            self.need("->")?;
            let braced = self.eat("{");
            let mut locals = Vec::new();
            if braced {
                while matches!(self.peek(), "val" | "const" | "int") {
                    if locals.len() >= 4 {
                        return Err("E_PIPE_LOCAL_LIMIT".into());
                    }
                    let _ = self.eat("val") || self.eat("const");
                    self.need("int")?;
                    let name = self.binding_name()?;
                    if matches!(name.as_str(), "_" | "self" | "arguments")
                        || locals.iter().any(|(n, _)| n == &name)
                    {
                        return Err("E_LINK_MATCH_DUP_LOCAL".into());
                    }
                    self.need("=")?;
                    let init = self.expr(0, depth + 1, None)?;
                    self.need(";")?;
                    locals.push((name, init));
                }
                self.need("return")?;
            }
            let value = self.expr(0, depth + 1, None)?;
            if braced {
                self.need(";")?;
                self.need("}")?;
            }
            // Check each result as int, even in the unselected arm. The
            // compiler-private name cannot be spelled by the source lexer.
            let result_name = format!("$match_result_{}", self.at);
            let mut body = Raw::TuplePattern(
                vec![value],
                vec![Some(result_name.clone())],
                Box::new(Raw::Name(result_name)),
            );
            for (name, init) in locals.into_iter().rev() {
                body = Raw::TuplePattern(vec![init], vec![Some(name)], Box::new(body));
            }
            arms[index] = Some(body);
            self.eat(",");
        }
        self.need("end")?;
        let [no, yes] = arms;
        Ok(Raw::If(
            Box::new(subject),
            Box::new(yes.ok_or("E_LINK_MATCH_COVERAGE")?),
            Box::new(no.ok_or("E_LINK_MATCH_COVERAGE")?),
        ))
    }

    fn expr(&mut self, min: u8, depth: usize, direction: Option<&str>) -> Result<Raw, String> {
        if depth > MAX_DEPTH {
            return Err("E_PIPE_DEPTH".into());
        }
        // Prefix conditionals use the existing checked lazy Raw::If.
        // Each child is bounded by the same expression recursion limit.
        let mut lhs = if self.eat("if") {
            let condition = self.expr(0, depth + 1, None)?;
            self.need("then")?;
            let yes = self.expr(0, depth + 1, None)?;
            self.need("else")?;
            let no = self.expr(0, depth + 1, None)?;
            self.need("fi")?;
            Raw::If(Box::new(condition), Box::new(yes), Box::new(no))
        } else if self.eat("match") {
            self.closed_bool_match(depth + 1)?
        } else if self.eat("(") {
            if self.eat(")") {
                self.source_tuple_or_named = true;
                Raw::Tuple(Vec::new())
            } else {
                let inner = self.expr(0, depth + 1, None)?;
                if self.eat(",") {
                    self.source_tuple_or_named = true;
                    let mut items = vec![inner];
                    while self.peek() != ")" {
                        if items.len() >= 8 {
                            return Err("E_PIPE_TUPLE_LIMIT".into());
                        }
                        items.push(self.expr(0, depth + 1, None)?);
                        if !self.eat(",") {
                            break;
                        }
                    }
                    self.need(")")?;
                    Raw::Tuple(items)
                } else {
                    self.need(")")?;
                    inner
                }
            }
        } else if self.eat("!") || self.eat("not") {
            Raw::Not(Box::new(self.expr(30, depth + 1, direction)?))
        } else if self.eat("-") {
            // The signed i64 minimum is admitted as a negative literal.
            // Positive 2^63 must still fail, so it cannot be parsed first
            // as an i64 and then negated.
            if self.peek() == "9223372036854775808" {
                self.at += 1;
                Raw::Literal(i64::MIN)
            } else {
                Raw::Sub(
                    Box::new(Raw::Literal(0)),
                    Box::new(self.expr(30, depth + 1, direction)?),
                )
            }
        } else if self
            .peek()
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_digit)
        {
            let n = self.peek().parse::<i64>().map_err(|_| "E_PIPE_LITERAL")?;
            self.at += 1;
            Raw::Literal(n)
        } else if self.eat("true") {
            Raw::Bool(true)
        } else if self.eat("false") {
            Raw::Bool(false)
        } else if self.linked_text() && self.peek().starts_with(['"', '\'']) {
            let value = crate::frontend::quoted_source::decode_ordinary(self.peek())?;
            self.at += 1;
            Raw::Text(value)
        } else {
            let name = self.name()?;
            let qualified = matches!(&self.link_scope,
                LinkScope::Entry { aliases, .. } | LinkScope::Module { aliases, .. } if aliases.contains(&name));
            if self.peek() == "(" || (self.peek() == "." && qualified) {
                Raw::Call(self.call_target(name)?, self.args(depth)?)
            } else if (name == "Integer" || !self.linked_text()) && self.eat(".") {
                let operation = self.name()?;
                if name != "Integer" || !matches!(operation.as_str(), "rem" | "mod" | "div_trunc") {
                    return Err("E_LINK_INTRINSIC_UNSUPPORTED".into());
                }
                self.need("(")?;
                let lhs = self.expr(0, depth + 1, None)?;
                self.need(",")?;
                let rhs = self.expr(0, depth + 1, None)?;
                self.need(")")?;
                if operation == "div_trunc" {
                    Raw::Div(Box::new(lhs), Box::new(rhs))
                } else {
                    Raw::Call(format!("Integer.{operation}"), vec![lhs, rhs])
                }
            } else {
                Raw::Name(name)
            }
        };
        let mut postfix_depth = depth;
        while self.linked_text() && self.eat(".") {
            postfix_depth += 1;
            if postfix_depth > MAX_DEPTH {
                return Err("E_PIPE_DEPTH".into());
            }
            self.need("replace_literal")?;
            self.need("(")?;
            let needle = self.expr(0, depth + 1, None)?;
            self.need(",")?;
            let replacement = self.expr(0, depth + 1, None)?;
            self.need(")")?;
            lhs = Raw::ReplaceLiteral(Box::new(lhs), Box::new(needle), Box::new(replacement));
        }
        let mut pipe = direction.map(str::to_owned);
        loop {
            let op = self.peek().to_owned();
            let bp = match op.as_str() {
                "*" | "/" => 20,
                "+" | "-" => 16,
                "<<<" | ">>>" | "ashr" => 14,
                "<" | "<=" | ">" | ">=" => 13,
                "eq" | "neq" | "==" | "!=" => 12,
                "&" => 11,
                "^^" => 10,
                "and" | "&&" => 8,
                "xor" => 7,
                "or" | "||" => 6,
                "|>" | "<|" => 5,
                "?" => 4,
                _ => 0,
            };
            if bp == 0 || bp < min {
                break;
            }
            self.at += 1;
            lhs = match op.as_str() {
                // Complete ternary only: missing ':' rejects, never
                // reinterpret postfix propagation. The false arm recurses
                // at the same binding power for right-associative nesting.
                // Reuse checked, lazy Raw::If instead of evaluating branches.
                "?" => {
                    let yes = self.expr(0, depth + 1, None)?;
                    self.need(":")?;
                    let no = self.expr(bp, depth + 1, None)?;
                    Raw::If(Box::new(lhs), Box::new(yes), Box::new(no))
                }
                "+" => Raw::Add(
                    Box::new(lhs),
                    Box::new(self.expr(bp + 1, depth + 1, pipe.as_deref())?),
                ),
                "-" => Raw::Sub(
                    Box::new(lhs),
                    Box::new(self.expr(bp + 1, depth + 1, pipe.as_deref())?),
                ),
                "*" => Raw::Mul(
                    Box::new(lhs),
                    Box::new(self.expr(bp + 1, depth + 1, pipe.as_deref())?),
                ),
                "/" => return Err(crate::frontend::INT_DIVISION.into()),
                "<<<" | ">>>" | "ashr" => Raw::Shift(
                    match op.as_str() {
                        "<<<" => ShiftOp::Left,
                        ">>>" => ShiftOp::LogicalRight,
                        _ => ShiftOp::ArithmeticRight,
                    },
                    Box::new(lhs),
                    Box::new(self.expr(bp + 1, depth + 1, pipe.as_deref())?),
                ),
                "&" => Raw::BitAnd(
                    Box::new(lhs),
                    Box::new(self.expr(bp + 1, depth + 1, pipe.as_deref())?),
                ),
                // Integer XOR is the reserved Integer.bit_xor intrinsic; the
                // linked checker rejects non-int operands (no boolean ^^).
                "^^" => Raw::Call(
                    "Integer.bit_xor".into(),
                    vec![lhs, self.expr(bp + 1, depth + 1, pipe.as_deref())?],
                ),
                "<" => Raw::Lt(
                    Box::new(lhs),
                    Box::new(self.expr(bp + 1, depth + 1, pipe.as_deref())?),
                ),
                "<=" => Raw::Le(
                    Box::new(lhs),
                    Box::new(self.expr(bp + 1, depth + 1, pipe.as_deref())?),
                ),
                ">" => Raw::Gt(
                    Box::new(lhs),
                    Box::new(self.expr(bp + 1, depth + 1, pipe.as_deref())?),
                ),
                ">=" => Raw::Ge(
                    Box::new(lhs),
                    Box::new(self.expr(bp + 1, depth + 1, pipe.as_deref())?),
                ),
                "eq" | "==" => Raw::Eq(
                    Box::new(lhs),
                    Box::new(self.expr(bp + 1, depth + 1, pipe.as_deref())?),
                ),
                "neq" | "!=" => Raw::Ne(
                    Box::new(lhs),
                    Box::new(self.expr(bp + 1, depth + 1, pipe.as_deref())?),
                ),
                "and" | "&&" => Raw::And(
                    Box::new(lhs),
                    Box::new(self.expr(bp + 1, depth + 1, pipe.as_deref())?),
                ),
                "or" | "||" => Raw::Or(
                    Box::new(lhs),
                    Box::new(self.expr(bp + 1, depth + 1, pipe.as_deref())?),
                ),
                "xor" => Raw::Xor(
                    Box::new(lhs),
                    Box::new(self.expr(bp + 1, depth + 1, pipe.as_deref())?),
                ),
                "|>" | "<|" => {
                    if pipe.as_deref().is_some_and(|existing| existing != op) {
                        return Err("E_PIPE_MIXED_DIRECTION".into());
                    }
                    pipe = Some(op.clone());
                    if op == "|>" {
                        if self.eat("|") {
                            let values = match lhs {
                                Raw::Tuple(values) => values,
                                _ => return Err("E_PIPE_PATTERN_SHAPE".into()),
                            };
                            self.need("(")?;
                            let mut bindings = Vec::new();
                            let mut names = std::collections::HashSet::new();
                            if !self.eat(")") {
                                loop {
                                    let n = self.binding_name()?;
                                    if bindings.len() >= 8 {
                                        return Err("E_PIPE_TUPLE_LIMIT".into());
                                    }
                                    if n == "self"
                                        || n == "arguments"
                                        || (n != "_" && !names.insert(n.clone()))
                                    {
                                        return Err("E_PIPE_DUP_PARAM".into());
                                    }
                                    if self.eat(":") {
                                        if n == "_" {
                                            return Err("E_PIPE_PATTERN".into());
                                        }
                                        self.need("int")?;
                                    }
                                    bindings.push(if n == "_" { None } else { Some(n) });
                                    if !self.eat(",") {
                                        if bindings.len() == 1 {
                                            return Err("E_PIPE_PATTERN".into());
                                        }
                                        self.need(")")?;
                                        break;
                                    }
                                    if self.eat(")") {
                                        break;
                                    }
                                }
                            }
                            if values.len() != bindings.len() {
                                return Err("E_PIPE_ARITY".into());
                            }
                            self.need("|")?;
                            self.need("->")?;
                            let body = self.expr(bp + 1, depth + 1, None)?;
                            lhs = Raw::TuplePattern(values, bindings, Box::new(body));
                            continue;
                        }
                        let target = self.name()?;
                        let target = self.call_target(target)?;
                        let mut args = if self.peek() == "(" {
                            self.args(depth + 1)?
                        } else {
                            Vec::new()
                        };
                        if args.len() >= 4 {
                            return Err("E_PIPE_ARITY_LIMIT".into());
                        }
                        args.insert(0, lhs);
                        Raw::Call(target, args)
                    } else {
                        let (target, mut args) = match lhs {
                            Raw::Name(name) => (self.unqualified_call(name), Vec::new()),
                            Raw::Call(name, args) => (name, args),
                            _ => return Err("E_PIPE_CALLEE".into()),
                        };
                        if args.len() >= 4 {
                            return Err("E_PIPE_ARITY_LIMIT".into());
                        }
                        let value = self.expr(bp, depth + 1, pipe.as_deref())?;
                        args.insert(0, value);
                        Raw::Call(target, args)
                    }
                }
                _ => unreachable!(),
            };
        }
        Ok(lhs)
    }
    fn body(
        &mut self,
        locals: &mut Vec<(String, Raw)>,
        params: &[String],
        index_bindings: &mut Option<Vec<(String, IndexBindingKind)>>,
    ) -> Result<Raw, String> {
        // Typed val belongs to the checked binding path below. Untyped
        // legacy val retains its existing local representation.
        while self.peek() == "val"
            && self.tokens.get(self.at + 1).is_some_and(|t| t != "int")
            && self.tokens.get(self.at + 2).is_some_and(|t| t != ":")
        {
            let site = self.cover_statement();
            self.need("val")?;
            let typed_text = self.linked_text() && self.eat("String");
            let n = self.binding_name()?;
            self.need("=")?;
            let mut value = self.expr(0, 0, None)?;
            if typed_text {
                value = Raw::Typed(ScalarType::Text, Box::new(value));
            }
            self.need(";")?;
            if locals.len() >= FUNCTION_LOCAL_LIMIT {
                return Err("E_PIPE_LOCAL_LIMIT".into());
            }
            locals.push((n, covered(site, value)));
        }
        // V1 only: a terminal typed overflow handler with an empty finally.
        // The private marker is not a user-callable identifier.
        if self.eat("try") {
            self.cover_refuses("try")?;
            self.need("{")?;
            self.need("return")?;
            let protected = self.expr(0, 0, None)?;
            self.need(";")?;
            self.need("}")?;
            self.need("catch")?;
            self.need("(")?;
            let binding = self.name()?;
            if params.contains(&binding) || locals.iter().any(|(name, _)| name == &binding) {
                return Err("E_LINK_OVERFLOW_CATCH_SHADOW".into());
            }
            self.need(")")?;
            self.need("{")?;
            self.need("if")?;
            self.need(&binding)?;
            self.need("is")?;
            self.need("type")?;
            self.need("ArithmeticOverflowError")?;
            self.need("{")?;
            self.need("return")?;
            let fallback = self.overflow_literal()?;
            self.need(";")?;
            self.need("}")?;
            self.need("else")?;
            self.need("{")?;
            // Nonmatching failures propagate only on an explicit rethrow.
            self.need("throw")?;
            self.need(&binding)?;
            self.need(";")?;
            self.need("}")?;
            self.eat("fi");
            self.need("}")?;
            self.need("finally")?;
            self.need("{")?;
            self.need("}")?;
            self.need("}")?;
            return Ok(Raw::Call(
                OVERFLOW_REGION.into(),
                vec![protected, Raw::Literal(fallback)],
            ));
        }
        let mut guards = (0, 0);
        let visible: Vec<(String, bool)> = params
            .iter()
            .cloned()
            .chain(locals.iter().map(|(name, _)| name.clone()))
            .map(|name| (name, false))
            .collect();
        let flow = self.return_flow(
            &mut guards,
            0,
            Some((&visible, FUNCTION_LOCAL_LIMIT - locals.len())),
        )?;
        if flow.falls() {
            return Err("E_PIPE_PARSE expected return".into());
        }
        self.need("}")?;
        // Keep only source-proven straight-line declaration and set identities. The
        // lowered TuplePattern also represents sets and synthetic bindings.
        // Do not infer source provenance from its shape alone.
        if locals.is_empty() {
            let mut names = Vec::new();
            let mut current = &flow;
            loop {
                match current {
                    ReturnFlow::Bind {
                        name,
                        index_kind: Some(kind),
                        tail,
                        ..
                    } => {
                        names.push((name.clone(), *kind));
                        current = tail;
                    }
                    ReturnFlow::Return(_) => {
                        *index_bindings = Some(names);
                        break;
                    }
                    _ => break,
                }
            }
        }
        let mut budget = MAX_EXPANSION;
        lower_return_flow(Some(&flow), Vec::new(), &mut budget, 0)
    }
    fn overflow_literal(&mut self) -> Result<i64, String> {
        let negative = self.eat("-");
        let digits = self.peek();
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err("E_LINK_OVERFLOW_LITERAL".into());
        }
        let spelling = if negative {
            format!("-{digits}")
        } else {
            digits.to_owned()
        };
        let value = spelling
            .parse::<i64>()
            .map_err(|_| "E_LINK_OVERFLOW_LITERAL")?;
        self.at += 1;
        Ok(value)
    }
    fn return_flow(
        &mut self,
        guards: &mut (usize, usize),
        depth: usize,
        scope: Option<(&[(String, bool)], usize)>,
    ) -> Result<ReturnFlow, String> {
        if depth > MAX_DEPTH {
            return Err("E_PIPE_DEPTH".into());
        }
        // Only the function-level suffix admits typed integer declarations
        // and explicit set. Conditional single-target joins are handled below.
        if let Some((visible, remaining)) = scope {
            if matches!(self.peek(), "val" | "let" | "const" | "int") {
                if remaining == 0 {
                    return Err("E_PIPE_LOCAL_LIMIT".into());
                }
                let site = self.cover_statement();
                let mutable = self.eat("let");
                let typed_prefix = if mutable {
                    // An int has no referent, so `mut` adds nothing to `let`.
                    self.eat("mut");
                    self.eat("int")
                } else if self.eat("const") {
                    // This restricted binding IR infers only int; its typed
                    // checker rejects any non-int initializer.
                    self.eat("int")
                } else if self.eat("val") {
                    self.eat("int")
                } else {
                    self.need("int")?;
                    true
                };
                let name = self.binding_name()?;
                if !typed_prefix && (mutable || self.peek() == ":") {
                    self.need(":")?;
                    self.need("int")?;
                }
                // A let introduces a new lexical binding, while an immutable
                // declaration cannot duplicate an existing binding in this scope.
                if !mutable && visible.iter().any(|(n, _)| n == &name) {
                    return Err("E_LINK_DUP_LOCAL".into());
                }
                self.need("=")?;
                let init = self.expr(0, 0, None)?;
                // Direct product values are not scalar bindings. Leave their
                // admission to the existing aggregate frontend; never turn a
                // tuple initializer into a synthetic integer SSA binding.
                if matches!(&init, Raw::Tuple(_)) {
                    return Err("E_LINK_UNSUPPORTED_TUPLE_VALUE".into());
                }
                self.need(";")?;
                let mut nested = visible.to_vec();
                nested.push((name.clone(), mutable));
                let tail = self.return_flow(guards, depth + 1, Some((&nested, remaining - 1)))?;
                return Ok(covered_flow(site, ReturnFlow::Bind {
                    name,
                    init,
                    index_kind: Some(if mutable {
                        IndexBindingKind::Mutable
                    } else {
                        IndexBindingKind::Immutable
                    }),
                    tail: Box::new(tail),
                }));
            }
            if self.eat("set") {
                let site = self.cover_statement();
                let name = self.name()?;
                match visible.iter().rev().find(|(n, _)| n == &name) {
                    Some((_, true)) => {}
                    Some(_) => return Err("E_IMMUTABLE".into()),
                    None => return Err("E_UNBOUND".into()),
                }
                self.set_arrow()?;
                let init = self.expr(0, 0, None)?;
                self.need(";")?;
                // The checked integer binding evaluates the initializer in
                // the old scope, then exposes the new SSA value to the suffix.
                // Depth and expansion bounds also limit the number of sets.
                let tail = self.return_flow(guards, depth + 1, scope)?;
                return Ok(covered_flow(site, ReturnFlow::Bind {
                    name,
                    init,
                    index_kind: Some(IndexBindingKind::Set),
                    tail: Box::new(tail),
                }));
            }
        }
        if matches!(self.peek(), "^?" | "return?" | "^?=" | "return?=") {
            // This first linked profile is deliberately int-only and admits
            // conditional returns at the lexical function tail, not inside
            // branch bodies. TuplePattern's checked integer slot admission
            // rejects bool/tagged operands; it never coerces them.
            if scope.is_none() {
                return Err("E_LINK_CONDITIONAL_SCOPE".into());
            }
            self.cover_refuses("a conditional return")?;
            guards.0 += 1;
            if guards.0 > MAX_RETURN_GUARDS {
                return Err("E_LINK_GUARD_LIMIT".into());
            }
            let explicit = self.peek().ends_with('=');
            self.at += 1;
            let mut selectors = Vec::new();
            if explicit {
                let list = self.eat("[");
                loop {
                    if selectors.len() >= 64 {
                        return Err("E_LINK_CONDITIONAL_SELECTOR_LIMIT".into());
                    }
                    let negative = self.eat("-");
                    let digits = self.peek();
                    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                        return Err("E_LINK_CONDITIONAL_SELECTOR_TYPE".into());
                    }
                    let signed = if negative {
                        format!("-{digits}")
                    } else {
                        digits.to_owned()
                    };
                    let key = signed
                        .parse::<i64>()
                        .map_err(|_| "E_LINK_CONDITIONAL_SELECTOR_RANGE")?;
                    self.at += 1;
                    if selectors.contains(&key) {
                        return Err("E_LINK_CONDITIONAL_DUPLICATE".into());
                    }
                    selectors.push(key);
                    if !list || self.eat("]") {
                        break;
                    }
                    self.need(",")?;
                }
            }
            let init = self.expr(0, 0, None)?;
            self.need(";")?;
            // The lexer cannot spell the dollar prefix. Each binding owns a unique saved
            // operand within this lexical function; no source-name collision.
            let name = format!("$conditional_operand_{}", guards.0);
            let read = Raw::Name(name.clone());
            fn membership(name: &str, keys: &[i64]) -> Raw {
                if keys.is_empty() {
                    return Raw::Ne(Box::new(Raw::Name(name.into())), Box::new(Raw::Literal(0)));
                }
                if keys.len() == 1 {
                    return Raw::Eq(
                        Box::new(Raw::Name(name.into())),
                        Box::new(Raw::Literal(keys[0])),
                    );
                }
                let mid = keys.len() / 2;
                Raw::Or(
                    Box::new(membership(name, &keys[..mid])),
                    Box::new(membership(name, &keys[mid..])),
                )
            }
            let condition = membership(&name, &selectors);
            let tail = self.return_flow(guards, depth + 1, scope)?;
            return Ok(ReturnFlow::Bind {
                name,
                init,
                index_kind: None,
                tail: Box::new(ReturnFlow::If {
                    condition,
                    yes: Box::new(ReturnFlow::Return(read)),
                    no: Some(Box::new(tail)),
                    after: None,
                }),
            });
        }
        let site = self.cover_statement();
        if !self.eat("if") {
            if !self.eat("return") {
                self.need("^")?;
            }
            let value = self.expr(0, 0, None)?;
            self.need(";")?;
            return Ok(covered_flow(site, ReturnFlow::Return(value)));
        }
        let condition = self.expr(0, 0, None)?;
        let braced = self.eat("{");
        if !braced {
            let semicolon = self.eat(";");
            if !self.eat("do") {
                self.need(if semicolon { "do" } else { "then" })?;
            }
        }
        // One assignment to a pre-existing mutable integer per arm.
        // The existing typed, lazy Raw::If produces the joined value.
        // No arm-local declarations, multi-target or mixed return/set flow.
        if !braced
            && self.peek() == "set"
            && let Some((visible, _)) = scope
        {
            guards.1 += 1;
            if guards.1 > MAX_SET_JOINS {
                return Err("E_LINK_SET_JOIN_LIMIT".into());
            }
            let guard = self.cover_guard();
            let assign = self.cover_statement();
            self.need("set")?;
            let name = self.name()?;
            match visible.iter().rev().find(|(n, _)| n == &name) {
                Some((_, true)) => {}
                Some(_) => return Err("E_IMMUTABLE".into()),
                None => return Err("E_UNBOUND".into()),
            }
            self.set_arrow()?;
            let yes = covered(assign, self.expr(0, 0, None)?);
            self.need(";")?;
            let yes = covered(self.cover_arm(guard), yes);
            let no = if self.eat("else") {
                let guard = self.cover_guard();
                let assign = self.cover_statement();
                self.need("set")?;
                let other = self.name()?;
                if other != name {
                    return Err("E_LINK_SET_JOIN_TARGET".into());
                }
                self.set_arrow()?;
                let rhs = covered(assign, self.expr(0, 0, None)?);
                self.need(";")?;
                covered(self.cover_arm(guard), rhs)
            } else {
                covered(self.cover_missing_else(), Raw::Name(name.clone()))
            };
            self.need("fi")?;
            let tail = self.return_flow(guards, depth + 1, scope)?;
            let init = Raw::If(Box::new(condition), Box::new(yes), Box::new(no));
            return Ok(covered_flow(site, ReturnFlow::Bind {
                name,
                init,
                index_kind: None,
                tail: Box::new(tail),
            }));
        }
        guards.0 += 1;
        if guards.0 > MAX_RETURN_GUARDS {
            return Err("E_LINK_GUARD_LIMIT".into());
        }
        let guard = self.cover_guard();
        let yes = self.return_flow(guards, depth + 1, None)?;
        let yes = Box::new(covered_flow(self.cover_arm(guard), yes));
        if braced {
            self.need("}")?;
        }
        // A non-braced else belongs to the enclosing keyword conditional.
        let has_else = self.peek() == "else"
            && (!braced || self.tokens.get(self.at + 1).is_some_and(|t| t == "{"));
        let no = if has_else {
            self.need("else")?;
            if braced {
                self.need("{")?;
            }
            let guard = self.cover_guard();
            let branch = self.return_flow(guards, depth + 1, None)?;
            let branch = Box::new(covered_flow(self.cover_arm(guard), branch));
            if braced {
                self.need("}")?;
            }
            Some(branch)
        } else {
            self.cover_missing_else()
                .map(|site| Box::new(ReturnFlow::Cover(site, None)))
        };
        if !braced {
            self.need("fi")?;
        }
        let falls = yes.falls() || no.as_ref().is_none_or(|branch| branch.falls());
        let after = if falls && !matches!(self.peek(), "}" | "fi" | "else" | "<eof>") {
            Some(Box::new(self.return_flow(guards, depth + 1, scope)?))
        } else {
            None
        };
        Ok(covered_flow(site, ReturnFlow::If {
            condition,
            yes,
            no,
            after,
        }))
    }
    fn scalar_type(&mut self) -> Result<ScalarType, String> {
        if self.eat("int") {
            Ok(ScalarType::Int)
        } else if self.eat("bool") {
            Ok(ScalarType::Bool)
        } else if self.linked_text() && self.eat("String") {
            Ok(ScalarType::Text)
        } else {
            Err("E_LINK_SCALAR_TYPE".into())
        }
    }
    fn parse(self) -> Result<Vec<Fn>, String> {
        self.parse_with_source_route()
            .map(|(functions, _)| functions)
    }
    fn parse_with_source_route(self) -> Result<(Vec<Fn>, bool), String> {
        self.parse_with_index_metadata()
            .map(|(functions, route, _)| (functions, route))
    }
    /// The same parse with a probe at every hook. Imports are not accepted.
    #[allow(dead_code)] // used by the CLI, not the library build
    fn parse_with_coverage(mut self) -> Result<(Vec<Fn>, Vec<CoverSite>), String> {
        self.cover = Some(CoverPlan::default());
        let functions = self.functions("<eof>")?.0;
        Ok((functions, self.cover.take().map_or_else(Vec::new, |plan| plan.sites)))
    }
    fn parse_with_index_metadata(self) -> Result<(Vec<Fn>, bool, IndexMetadata), String> {
        self.parse_functions("<eof>")
    }
    fn parse_functions(
        mut self,
        terminator: &str,
    ) -> Result<(Vec<Fn>, bool, IndexMetadata), String> {
        self.functions(terminator)
    }
    fn functions(&mut self, terminator: &str) -> Result<(Vec<Fn>, bool, IndexMetadata), String> {
        let mut fns = Vec::new();
        let mut index_metadata = Vec::new();
        while self.peek() != terminator {
            let public = self.eat("pub");
            self.need("fnc")?;
            let name = self.binding_name()?;
            self.need("(")?;
            let mut params = Vec::new();
            let mut param_types = Vec::new();
            if self.peek() != ")" {
                loop {
                    // The normative scalar declaration allows both
                    // type-first `int x` and name-first `x: int` formals.
                    // Never infer an omitted type in this native i64 ABI.
                    let (n, ty) = if matches!(self.peek(), "int" | "bool")
                        || (self.linked_text() && self.peek() == "String")
                    {
                        let ty = self.scalar_type()?;
                        (self.binding_name()?, ty)
                    } else {
                        let n = self.binding_name()?;
                        self.need(":")?;
                        (n, self.scalar_type()?)
                    };
                    if params.contains(&n) {
                        return Err("E_PIPE_DUP_PARAM".into());
                    }
                    params.push(n);
                    param_types.push(ty);
                    if params.len() > self.max_arity {
                        return Err("E_PIPE_ARITY_LIMIT".into());
                    }
                    if !self.eat(",") {
                        break;
                    }
                }
            }
            self.need(")")?;
            let colon = self.eat(":");
            if !colon {
                self.need("->")?;
            }
            let return_type = self.scalar_type()?;
            let mut locals = Vec::new();
            let mut index_bindings = None;
            let entry = self.cover_function(&name, params.len());
            let result = if self.eat("{") {
                self.body(&mut locals, &params, &mut index_bindings)?
            } else if colon && self.eat("->") {
                if self.eat("{") {
                    self.body(&mut locals, &params, &mut index_bindings)?
                } else {
                    let site = self.cover_statement();
                    let x = self.expr(0, 0, None)?;
                    self.need(";")?;
                    covered(site, x)
                }
            } else {
                return Err("E_PIPE_BODY".into());
            };
            // Locals run before the result, so entry is counted at the first.
            let result = match locals.first_mut() {
                Some((_, first)) if entry.is_some() => {
                    let init = std::mem::replace(first, Raw::Bool(false));
                    *first = covered(entry, init);
                    result
                }
                _ => covered(entry, result),
            };
            index_metadata.push(index_bindings);
            fns.push(Fn {
                public,
                name,
                params,
                param_types,
                return_type,
                locals,
                result,
            });
            if fns.len() > LINKED_MAX_FUNCTIONS {
                return Err("E_PIPE_FUNCTION_LIMIT".into());
            }
        }
        if terminator != "<eof>" {
            self.need(terminator)?;
            if self.peek() != "<eof>" {
                return Err("E_LINK_MODULE_TRAILING_SOURCE".into());
            }
        }
        Ok((fns, self.source_tuple_or_named, index_metadata))
    }
}

/// Compiler-only symbol: the source lexer cannot spell '$'.
pub(crate) const NAMED_STAGE: &str = "$closed_named_stage";
/// Internal terminal overflow region, never a source-callable name.
pub(crate) const OVERFLOW_REGION: &str = "$closed_overflow_region";

// Shared by both the executable frontend and host library parser.
pub(crate) fn requires_overflow_recovery(functions: &[Fn]) -> bool {
    functions
        .iter()
        .any(|f| matches!(&f.result, Raw::Call(name, _) if name == OVERFLOW_REGION))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkedImportKind {
    // Shared by the CLI and Linux host object linker. The host session
    // currently constructs only module imports; direct function imports
    // remain part of the CLI's verified linked-source contract.
    #[allow(dead_code)]
    Function,
    Module,
    /// The public declarations of a file that declares no module.
    Namespace,
    /// One type of a file, with the keyword that declares it.
    #[allow(dead_code)] // Constructed by the CLI, like `Function`.
    Type(&'static str),
}

pub(crate) struct LinkedUnit {
    pub(crate) kind: LinkedImportKind,
    pub(crate) exported_name: String,
    pub(crate) local_name: String,
    pub(crate) expected_namespace: Option<String>,
    pub(crate) compiler_owned: bool,
    pub(crate) source: String,
    pub(crate) imports: Vec<LinkedUnit>,
    // Absolute no-follow-admitted path; host-created synthetic units have no source identity.
    #[allow(dead_code)] // Used by the CLI nominal graph; synthetic host units have no identity.
    pub(crate) source_identity: Option<std::path::PathBuf>,
    /// The namespaces of this file and of the file that imports it, each with
    /// its package. `None` is a file that shares its names with no other.
    #[allow(dead_code)] // Used by the CLI nominal graph, like the path.
    pub(crate) scope: Option<String>,
    #[allow(dead_code)]
    pub(crate) importer_scope: Option<String>,
    /// The packages of this file and of the file that imports it.
    #[allow(dead_code)]
    pub(crate) package: Option<String>,
    #[allow(dead_code)]
    pub(crate) importer_package: Option<String>,
}

/// Preserve the separately parsed function graph and symbolic calls for
/// real native function lowering. This path never substitutes argument trees.
pub(crate) fn parse_linked_native(entry: &str, units: &[LinkedUnit]) -> Result<Vec<Fn>, String> {
    if units.len() > 8 {
        return Err("E_LINK_IMPORT_LIMIT".into());
    }
    validate_source_envelope(entry)?;
    if units.is_empty() {
        let selected = Parser::new(entry, LINKED_MAX_ARITY)?.parse()?;
        if requires_overflow_recovery(&selected) {
            return Err("E_LINK_OVERFLOW_IMPORT_UNSUPPORTED".into());
        }
        return Ok(selected);
    }
    let mut graph = ScalarGraph::default();
    let scope = graph.link_imports(units, None)?;
    let mut parser = Parser::with_scope(
        entry,
        LINKED_MAX_ARITY,
        LinkScope::Entry {
            aliases: &scope.aliases,
            exports: &scope.exports,
            direct: &scope.direct,
        },
    )?;
    read_namespace(&mut parser, None)?;
    let mut selected = parser.parse()?;
    if requires_overflow_recovery(&selected) {
        return Err("E_LINK_OVERFLOW_IMPORT_UNSUPPORTED".into());
    }
    selected.extend(graph.imported);
    Ok(selected)
}

#[derive(Default)]
struct ImportScope {
    aliases: HashSet<String>,
    exports: HashMap<String, String>,
    direct: HashMap<String, String>,
}

#[derive(Default)]
struct ScalarGraph {
    next_id: usize,
    imported: Vec<Fn>,
}

fn read_namespace(parser: &mut Parser<'_>, expected: Option<&str>) -> Result<(), String> {
    let default = expected == Some(crate::frontend::DEFAULT_NAMESPACE);
    let expected = expected.filter(|_| !default);
    let explicit_use = parser.eat("use");
    if explicit_use && (parser.eat("default") || parser.eat("folder") || parser.eat("file")) {
        parser.need("namespace")?;
        parser.need(";")?;
        return match expected {
            Some(_) => Err("E_PACKAGE_NAMESPACE: exported file must declare its namespace".into()),
            None => Ok(()),
        };
    }
    if !parser.eat("namespace") {
        if explicit_use || expected.is_some() {
            return Err("E_PACKAGE_NAMESPACE: exported file must declare its namespace".into());
        }
        return Ok(());
    }
    let mut actual = parser.name()?;
    while parser.eat(".") {
        actual.push('.');
        actual.push_str(&parser.name()?);
    }
    parser.need(";")?;
    if default || expected.is_some_and(|namespace| actual != namespace) {
        return Err("E_PACKAGE_NAMESPACE: exported file declares a different namespace".into());
    }
    Ok(())
}

impl ScalarGraph {
    fn link_imports(
        &mut self,
        units: &[LinkedUnit],
        parent: Option<&str>,
    ) -> Result<ImportScope, String> {
        let mut scope = ImportScope::default();
        for unit in units {
            let LinkedUnit {
                kind,
                exported_name: requested,
                local_name: local,
                expected_namespace,
                compiler_owned,
                source: text,
                imports,
                source_identity: _,
                scope: _,
                importer_scope: _,
                package: _,
                importer_package: _,
            } = unit;
            if reserved_sum_name(requested) || reserved_sum_name(local) {
                return Err("E_PIPE_TAGGED_SUM_UNSUPPORTED: typed Option/Result/trap is unsupported by the Cranelift scalar backend".into());
            }
            if local == "main" {
                return Err("E_LINK_IMPORTED_ENTRY".into());
            }
            if *kind == LinkedImportKind::Namespace {
                return Err("E_LINK_UNSUPPORTED_IMPORT_KIND: importing a file as a namespace needs the nominal front end".into());
            }
            if let LinkedImportKind::Type(keyword) = kind {
                return Err(format!("E_LINK_UNSUPPORTED_IMPORT_KIND: importing one {keyword} needs the nominal front end"));
            }
            validate_source_envelope(text)?;
            let prefix = format!("$module_{}", self.next_id);
            self.next_id += 1;
            let nested = self.link_imports(imports, Some(&prefix))?;
            if *kind == LinkedImportKind::Module {
                scope.aliases.insert(local.clone());
                let mut parser = Parser::with_scope(
                    text,
                    LINKED_MAX_ARITY,
                    LinkScope::Module {
                        prefix: &prefix,
                        aliases: &nested.aliases,
                        exports: &nested.exports,
                        direct: &nested.direct,
                    },
                )?;
                read_namespace(&mut parser, expected_namespace.as_deref())?;
                parser.need("define")?;
                // Only another package needs the module to be `pub`.
                if !parser.eat("pub") && !compiler_owned && expected_namespace.is_some() {
                    return Err("E_LINK_EXPORT_NOT_PUBLIC_OR_MISSING".into());
                }
                parser.need("module")?;
                if parser.name()? != *requested {
                    return Err("E_LINK_EXPORT_NOT_PUBLIC_OR_MISSING".into());
                }
                parser.need("as")?;
                let (functions, _, _) = parser.parse_functions("end")?;
                if requires_overflow_recovery(&functions) {
                    return Err("E_LINK_OVERFLOW_IMPORT_UNSUPPORTED".into());
                }
                for mut function in functions {
                    let symbol = format!("{prefix}.{}", function.name);
                    if function.public
                        && scope
                            .exports
                            .insert(format!("{local}.{}", function.name), symbol.clone())
                            .is_some()
                    {
                        return Err("E_LINK_AMBIGUOUS_EXPORT".into());
                    }
                    function.name = symbol;
                    function.public = false;
                    self.imported.push(function);
                }
                continue;
            }
            // Preserve the scalar direct-function selection contract. The
            // selected function may call its explicitly imported dependencies.
            let mut parser = Parser::with_scope(
                text,
                LINKED_MAX_ARITY,
                LinkScope::Entry {
                    aliases: &nested.aliases,
                    exports: &nested.exports,
                    direct: &nested.direct,
                },
            )?;
            read_namespace(&mut parser, expected_namespace.as_deref())?;
            let candidates = parser.parse()?;
            if requires_overflow_recovery(&candidates) {
                return Err("E_LINK_OVERFLOW_IMPORT_UNSUPPORTED".into());
            }
            let mut candidates = candidates
                .into_iter()
                .filter(|f| f.name == *requested && f.public);
            let mut func = candidates
                .next()
                .ok_or("E_LINK_EXPORT_NOT_PUBLIC_OR_MISSING")?;
            if candidates.next().is_some() {
                return Err("E_LINK_AMBIGUOUS_EXPORT".into());
            }
            if func.name == "main" {
                return Err("E_LINK_IMPORTED_ENTRY".into());
            }
            let symbol = parent.map_or_else(|| local.clone(), |parent| format!("{parent}.{local}"));
            scope.direct.insert(local.clone(), symbol.clone());
            func.name = symbol;
            self.imported.push(func);
        }
        Ok(scope)
    }
}

#[cfg(test)]
mod selector_membership_refinement_tests {
    use super::*;

    // Inspect the actual parser's checked-binding IR, not a second compiler.
    // A leaf must compare the saved operand with the exact signed key.
    fn inspect(raw: &Raw, saved: &str, keys: &[i64]) -> usize {
        if keys.len() == 1 {
            let Raw::Eq(left, right) = raw else {
                panic!("selector leaf is not equality");
            };
            assert!(matches!(left.as_ref(), Raw::Name(name) if name == saved));
            assert!(matches!(right.as_ref(), Raw::Literal(n) if *n == keys[0]));
            return 0;
        }
        let Raw::Or(left, right) = raw else {
            panic!("selector tree is not a balanced disjunction");
        };
        let mid = keys.len() / 2;
        1 + inspect(left, saved, &keys[..mid]).max(inspect(right, saved, &keys[mid..]))
    }

    #[test]
    fn actual_selector_ir_refines_membership_model() {
        let keys: Vec<i64> = (0..64)
            .map(|i| match i % 4 {
                0 => i64::MIN + i,
                1 => i64::MAX - i,
                2 => i,
                _ => -i,
            })
            .collect();
        for length in 1..=64 {
            let expected = &keys[..length];
            let list = expected
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            for marker in ["^?=", "return?="] {
                let source =
                    format!("fnc choose(int x): int {{ {marker}[{list}] attempt(x); ^ 17; }}");
                let funcs = Parser::new(&source, LINKED_MAX_ARITY)
                    .unwrap()
                    .parse()
                    .unwrap();
                assert_eq!(funcs.len(), 1);
                let Raw::TuplePattern(values, names, body) = &funcs[0].result else {
                    panic!("missing single saved operand binding");
                };
                assert_eq!(values.len(), 1);
                assert_eq!(names.len(), 1);
                let saved = names[0].as_deref().unwrap();
                assert_eq!(saved, "$conditional_operand_1");
                assert!(matches!(&values[0], Raw::Call(name, args)
                    if name == "attempt" && matches!(args.as_slice(), [Raw::Name(x)] if x == "x")));
                let Raw::If(condition, yes, no) = body.as_ref() else {
                    panic!("missing conditional branch");
                };
                let depth = inspect(condition, saved, expected);
                assert_eq!(
                    depth,
                    usize::BITS as usize - (length - 1).leading_zeros() as usize
                );
                assert!(matches!(yes.as_ref(), Raw::Name(name) if name == saved));
                assert!(matches!(no.as_ref(), Raw::Literal(17)));
            }
        }
        println!("SELECTOR_IR_REFINEMENT_PASS shapes=128 widths=64");
    }

    #[test]
    fn actual_selector_ir_uses_distinct_saved_operands() {
        let source = "fnc choose(int x): int { ^? attempt(x); return?=[0] attempt(x); ^ 17; }";
        let funcs = Parser::new(source, LINKED_MAX_ARITY)
            .unwrap()
            .parse()
            .unwrap();
        let Raw::TuplePattern(first, names, body) = &funcs[0].result else {
            panic!("missing first binding");
        };
        assert_eq!(first.len(), 1);
        let saved = names[0].as_deref().unwrap();
        assert_eq!(saved, "$conditional_operand_1");
        let Raw::If(condition, yes, no) = body.as_ref() else {
            panic!("missing first branch");
        };
        assert!(matches!(condition.as_ref(), Raw::Ne(a, b)
            if matches!(a.as_ref(), Raw::Name(name) if name == saved)
                && matches!(b.as_ref(), Raw::Literal(0))));
        assert!(matches!(yes.as_ref(), Raw::Name(name) if name == saved));
        let Raw::TuplePattern(second, names, body) = no.as_ref() else {
            panic!("missing lazy second binding");
        };
        assert_eq!(second.len(), 1);
        assert!(first[0] == second[0]);
        let saved = names[0].as_deref().unwrap();
        assert_eq!(saved, "$conditional_operand_2");
        let Raw::If(condition, yes, no) = body.as_ref() else {
            panic!("missing second branch");
        };
        assert_eq!(inspect(condition, saved, &[0]), 0);
        assert!(matches!(yes.as_ref(), Raw::Name(name) if name == saved));
        assert!(matches!(no.as_ref(), Raw::Literal(17)));
    }
}
