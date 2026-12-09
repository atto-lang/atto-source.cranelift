// Shared bounded scalar syntax and direct-function graph parser.
use crate::frontend::{skip_block_comment, validate_source_envelope};

const MAX_SOURCE: usize = 16 * 1024;
const MAX_FUNCTION_TOKENS: usize = 512;
const MAX_UNIT_TOKENS: usize = 4096;
const MAX_RETURN_GUARDS: usize = 16;
const MAX_SET_JOINS: usize = 16;
const MAX_DEPTH: usize = 32;
const MAX_EXPANSION: usize = 2048;

type IndexMetadata = Vec<Option<Vec<(String, IndexBindingKind)>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScalarType {
    Int,
    Bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShiftOp { Left, LogicalRight, ArithmeticRight }

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Raw {
    Literal(i64),
    Bool(bool),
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
fn lex(text: &str) -> Result<Vec<String>, String> {
    lex_profile(text, false)
}
fn lex_profile(text: &str, qualified: bool) -> Result<Vec<String>, String> {
    if text.len() > MAX_SOURCE {
        return Err("E_PIPE_SOURCE_LIMIT".into());
    }
    if !text.is_ascii() {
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
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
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
        } else if bytes[i..].starts_with(b"|>")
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
        } else if b"(){}[]:,;+-*/=!|^&<>?".contains(&bytes[i]) || (qualified && bytes[i] == b'.') {
            i += 1;
        } else {
            return Err("E_PIPE_LEX_UNSUPPORTED".into());
        }
        let token = &text[start..i];
        if reserved_sum_name(token) {
            return Err("E_PIPE_TAGGED_SUM_UNSUPPORTED: typed Option/Result/trap is unsupported by the Cranelift scalar backend".into());
        }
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
pub(crate) const LINKED_MAX_ARITY: usize = 8;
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
}
impl ReturnFlow {
    fn falls(&self) -> bool {
        match self {
            Self::Return(_) => false,
            Self::Bind { tail, .. } => tail.falls(),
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
        Raw::Literal(_) | Raw::Bool(_) | Raw::Name(_) => 1,
        Raw::Not(v) | Raw::NamedActual(_, v) => 1 + raw_nodes(v),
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
        Raw::If(c, y, n) => 1 + raw_nodes(c) + raw_nodes(y) + raw_nodes(n),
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
struct Parser {
    tokens: Vec<String>,
    at: usize,
    max_arity: usize,
    source_tuple_or_named: bool,
}
impl Parser {
    fn new(src: &str, max_arity: usize) -> Result<Self, String> {
        Ok(Self {
            tokens: lex(src)?,
            at: 0,
            max_arity,
            source_tuple_or_named: false,
        })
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
            || !word.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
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
                    let name = self.name()?;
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
        } else {
            let name = self.name()?;
            if self.peek() == "(" {
                Raw::Call(name, self.args(depth)?)
            } else {
                Raw::Name(name)
            }
        };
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
                "/" => Raw::Div(
                    Box::new(lhs),
                    Box::new(self.expr(bp + 1, depth + 1, pipe.as_deref())?),
                ),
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
                                    let n = self.name()?;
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
                            Raw::Name(name) => (name, Vec::new()),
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
        while self.peek() == "val" && self.tokens.get(self.at + 1).is_some_and(|t| t != "int") {
            self.need("val")?;
            let n = self.name()?;
            self.need("=")?;
            let value = self.expr(0, 0, None)?;
            self.need(";")?;
            if locals.len() >= 4 {
                return Err("E_PIPE_LOCAL_LIMIT".into());
            }
            locals.push((n, value));
        }
        let mut guards = (0, 0);
        let visible: Vec<(String, bool)> = params
            .iter()
            .cloned()
            .chain(locals.iter().map(|(name, _)| name.clone()))
            .map(|name| (name, false))
            .collect();
        let flow = self.return_flow(&mut guards, 0, Some((&visible, 4 - locals.len())))?;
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
                let mutable = self.eat("let");
                if mutable {
                    self.need("int")?;
                } else if self.eat("const") {
                    // This restricted binding IR infers only int; its typed
                    // checker rejects any non-int initializer.
                    self.eat("int");
                } else if self.eat("val") {
                    self.eat("int");
                } else {
                    self.need("int")?;
                }
                let name = self.name()?;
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
                return Ok(ReturnFlow::Bind {
                    name,
                    init,
                    index_kind: Some(if mutable {
                        IndexBindingKind::Mutable
                    } else {
                        IndexBindingKind::Immutable
                    }),
                    tail: Box::new(tail),
                });
            }
            if self.eat("set") {
                let name = self.name()?;
                match visible.iter().rev().find(|(n, _)| n == &name) {
                    Some((_, true)) => {}
                    Some(_) => return Err("E_IMMUTABLE".into()),
                    None => return Err("E_UNBOUND".into()),
                }
                self.need("=")?;
                let init = self.expr(0, 0, None)?;
                self.need(";")?;
                // The checked integer binding evaluates the initializer in
                // the old scope, then exposes the new SSA value to the suffix.
                // Depth and expansion bounds also limit the number of sets.
                let tail = self.return_flow(guards, depth + 1, scope)?;
                return Ok(ReturnFlow::Bind {
                    name,
                    init,
                    index_kind: Some(IndexBindingKind::Set),
                    tail: Box::new(tail),
                });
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
        if !self.eat("if") {
            if !self.eat("return") {
                self.need("^")?;
            }
            let value = self.expr(0, 0, None)?;
            self.need(";")?;
            return Ok(ReturnFlow::Return(value));
        }
        let condition = self.expr(0, 0, None)?;
        let braced = self.eat("{");
        if !braced {
            if self.eat(";") {
                self.need("do")?;
            } else {
                self.need("then")?;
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
            self.need("set")?;
            let name = self.name()?;
            match visible.iter().rev().find(|(n, _)| n == &name) {
                Some((_, true)) => {}
                Some(_) => return Err("E_IMMUTABLE".into()),
                None => return Err("E_UNBOUND".into()),
            }
            self.need("=")?;
            let yes = self.expr(0, 0, None)?;
            self.need(";")?;
            let no = if self.eat("else") {
                self.need("set")?;
                let other = self.name()?;
                if other != name {
                    return Err("E_LINK_SET_JOIN_TARGET".into());
                }
                self.need("=")?;
                let rhs = self.expr(0, 0, None)?;
                self.need(";")?;
                rhs
            } else {
                Raw::Name(name.clone())
            };
            self.need("fi")?;
            let tail = self.return_flow(guards, depth + 1, scope)?;
            let init = Raw::If(Box::new(condition), Box::new(yes), Box::new(no));
            return Ok(ReturnFlow::Bind {
                name,
                init,
                index_kind: None,
                tail: Box::new(tail),
            });
        }
        guards.0 += 1;
        if guards.0 > MAX_RETURN_GUARDS {
            return Err("E_LINK_GUARD_LIMIT".into());
        }
        let yes = Box::new(self.return_flow(guards, depth + 1, None)?);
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
            let branch = Box::new(self.return_flow(guards, depth + 1, None)?);
            if braced {
                self.need("}")?;
            }
            Some(branch)
        } else {
            None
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
        Ok(ReturnFlow::If {
            condition,
            yes,
            no,
            after,
        })
    }
    fn scalar_type(&mut self) -> Result<ScalarType, String> {
        if self.eat("int") {
            Ok(ScalarType::Int)
        } else if self.eat("bool") {
            Ok(ScalarType::Bool)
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
    fn parse_with_index_metadata(mut self) -> Result<(Vec<Fn>, bool, IndexMetadata), String> {
        let mut fns = Vec::new();
        let mut index_metadata = Vec::new();
        while self.peek() != "<eof>" {
            let public = self.eat("pub");
            self.need("fnc")?;
            let name = self.name()?;
            self.need("(")?;
            let mut params = Vec::new();
            let mut param_types = Vec::new();
            if self.peek() != ")" {
                loop {
                    // The normative scalar declaration allows both
                    // type-first `int x` and name-first `x: int` formals.
                    // Never infer an omitted type in this native i64 ABI.
                    let (n, ty) = if matches!(self.peek(), "int" | "bool") {
                        let ty = self.scalar_type()?;
                        (self.name()?, ty)
                    } else {
                        let n = self.name()?;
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
            let result = if self.eat("{") {
                self.body(&mut locals, &params, &mut index_bindings)?
            } else if colon && self.eat("->") {
                if self.eat("{") {
                    self.body(&mut locals, &params, &mut index_bindings)?
                } else {
                    let x = self.expr(0, 0, None)?;
                    self.need(";")?;
                    x
                }
            } else {
                return Err("E_PIPE_BODY".into());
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
            if fns.len() > 16 {
                return Err("E_PIPE_FUNCTION_LIMIT".into());
            }
        }
        Ok((fns, self.source_tuple_or_named, index_metadata))
    }
}


const SPIN_PREFIX: &str = "atto_spin_policy_v1_";

/// Closed candidate library path. All calls use the existing typed native graph.
pub(crate) fn parse_registered_spin(
    entry: &str,
    units: &[(String, &'static str, &'static [&'static str])],
) -> Result<Vec<Fn>, String> {
    use std::collections::{BTreeMap, BTreeSet};
    if units.is_empty() || units.len() > 3 {
        return Err("E_SPIN_LIBRARY_COUNT".into());
    }
    validate_source_envelope(entry)?;
    let mut registry = BTreeMap::new();
    let mut libraries = Vec::new();
    fn parse_tokens(tokens: Vec<String>) -> Result<Vec<Fn>, String> {
        // Normalize explicitly typed name-first let to existing type-first
        // spelling, only in this profile; preserve binding semantics.
        let mut normalized = Vec::with_capacity(tokens.len());
        let mut i = 0;
        while i < tokens.len() {
            if tokens[i] == "let"
                && tokens.get(i+2).is_some_and(|s| s == ":")
                && tokens.get(i+3).is_some_and(|s| s == "int")
                && tokens.get(i+4).is_some_and(|s| s == "=") {
                normalized.push("let".into());
                normalized.push("int".into());
                normalized.push(tokens[i+1].clone());
                i += 4;
            } else {
                normalized.push(tokens[i].clone());
                i += 1;
            }
        }
        Parser { tokens: normalized, at: 0, max_arity: LINKED_MAX_ARITY,
            source_tuple_or_named: false }.parse()
    }
    for (name, source, exports) in units {
        validate_source_envelope(source)?;
        let tokens = lex(source)?;
        if tokens.len() < 7 || tokens[0] != "define" || tokens[1] != "module"
            || tokens[2] != *name || tokens[3] != "as"
            || tokens[tokens.len()-2] != "end" {
            return Err("E_SPIN_LIBRARY_SHAPE".into());
        }
        let expected: BTreeSet<String> = exports.iter().map(|s| s.to_string()).collect();
        let mut body = tokens[4..tokens.len()-2].to_vec();
        body.push("<eof>".into());
        let original = parse_tokens(body.clone())?;
        let actual: BTreeSet<String> = original.iter().map(|f| f.name.clone()).collect();
        if actual != expected || original.len() != expected.len()
            || original.iter().any(|f| !f.public) {
            return Err("E_SPIN_LIBRARY_EXPORT".into());
        }
        for i in 0..body.len() {
            if expected.contains(&body[i]) {
                if !body.get(i+1).is_some_and(|s| s == "(") {
                    return Err("E_SPIN_LIBRARY_NONCALL".into());
                }
                body[i] = format!("{SPIN_PREFIX}{name}_{}", body[i]);
            }
        }
        libraries.extend(parse_tokens(body)?);
        if registry.insert(name.clone(), expected).is_some() {
            return Err("E_SPIN_LIBRARY_DUPLICATE".into());
        }
    }
    let tokens = lex_profile(entry, true)?;
    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        let name = &tokens[i];
        if name.starts_with(SPIN_PREFIX) || name == "import" {
            return Err("E_SPIN_LIBRARY_RESERVED".into());
        }
        if let Some(exports) = registry.get(name) {
            if !tokens.get(i+1).is_some_and(|s| s == ".")
                || !tokens.get(i+2).is_some_and(|s| exports.contains(s))
                || !tokens.get(i+3).is_some_and(|s| s == "(") {
                return Err("E_SPIN_LIBRARY_MEMBER".into());
            }
            out.push(format!("{SPIN_PREFIX}{name}_{}", tokens[i+2]));
            i += 3;
        } else {
            out.push(name.clone());
            i += 1;
        }
    }
    let mut functions = parse_tokens(out)?;
    functions.extend(libraries);
    Ok(functions)
}

/// Compiler-only symbol: the source lexer cannot spell '
pub(crate) const NAMED_STAGE: &str = "$closed_named_stage";

/// Preserve the separately parsed function graph and symbolic calls for
/// real native function lowering. This path never substitutes argument trees.
pub(crate) fn parse_linked_native(
    entry: &str,
    units: &[(String, String, String)],
) -> Result<Vec<Fn>, String> {
    if units.len() > 8 {
        return Err("E_LINK_IMPORT_LIMIT".into());
    }
    validate_source_envelope(entry)?;
    let mut selected = Parser::new(entry, LINKED_MAX_ARITY)?.parse()?;
    for (requested, local, text) in units {
        if reserved_sum_name(requested) || reserved_sum_name(local) {
            return Err("E_PIPE_TAGGED_SUM_UNSUPPORTED: typed Option/Result/trap is unsupported by the Cranelift scalar backend".into());
        }
        validate_source_envelope(text)?;
        let candidates = Parser::new(text, LINKED_MAX_ARITY)?.parse()?;
        let mut exported = candidates
            .into_iter()
            .filter(|f| f.name == *requested && f.public);
        let mut func = exported
            .next()
            .ok_or("E_LINK_EXPORT_NOT_PUBLIC_OR_MISSING")?;
        if exported.next().is_some() {
            return Err("E_LINK_AMBIGUOUS_EXPORT".into());
        }
        if func.name == "main" || local == "main" {
            return Err("E_LINK_IMPORTED_ENTRY".into());
        }
        // Rename the selected symbol in this closed-world linked scope only.
        // Private and unimported declarations stay unreachable.
        func.name = local.clone();
        selected.push(func);
    }
    Ok(selected)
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
.
pub(crate) const NAMED_STAGE: &str = "$closed_named_stage";

/// Preserve the separately parsed function graph and symbolic calls for
/// real native function lowering. This path never substitutes argument trees.
pub(crate) fn parse_linked_native(
    entry: &str,
    units: &[(String, String, String)],
) -> Result<Vec<Fn>, String> {
    if units.len() > 8 {
        return Err("E_LINK_IMPORT_LIMIT".into());
    }
    validate_source_envelope(entry)?;
    let mut selected = Parser::new(entry, LINKED_MAX_ARITY)?.parse()?;
    for (requested, local, text) in units {
        if reserved_sum_name(requested) || reserved_sum_name(local) {
            return Err("E_PIPE_TAGGED_SUM_UNSUPPORTED: typed Option/Result/trap is unsupported by the Cranelift scalar backend".into());
        }
        validate_source_envelope(text)?;
        let candidates = Parser::new(text, LINKED_MAX_ARITY)?.parse()?;
        let mut exported = candidates
            .into_iter()
            .filter(|f| f.name == *requested && f.public);
        let mut func = exported
            .next()
            .ok_or("E_LINK_EXPORT_NOT_PUBLIC_OR_MISSING")?;
        if exported.next().is_some() {
            return Err("E_LINK_AMBIGUOUS_EXPORT".into());
        }
        if func.name == "main" || local == "main" {
            return Err("E_LINK_IMPORTED_ENTRY".into());
        }
        // Rename the selected symbol in this closed-world linked scope only.
        // Private and unimported declarations stay unreachable.
        func.name = local.clone();
        selected.push(func);
    }
    Ok(selected)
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
