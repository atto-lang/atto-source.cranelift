// Fail-closed, bounded subset of Oreslang. Not a general Oreslang parser.
#[path = "frontend/attached_scalar_values.rs"]
pub(crate) mod attached_scalar_values;
#[path = "closed_option.rs"]
mod closed_option;
#[path = "frontend/http_actor.rs"]
#[allow(dead_code)] // Used by the CLI hosted object compiler, not the scalar host library.
pub(crate) mod http_actor;
#[path = "ordered_scalar_helpers.rs"]
mod ordered_scalar_helpers;
#[path = "primitive_spelling.rs"]
pub(crate) mod primitive_spelling;
#[path = "quantity_scalar.rs"]
mod quantity_scalar;
#[path = "quoted_source.rs"]
pub(crate) mod quoted_source;
#[path = "frontend/unary_session.rs"]
mod unary_session;
/// The manifest key of a package's default namespace. As an expected namespace
/// it means that the file has no name in its header; the linker checked it.
pub(crate) const DEFAULT_NAMESPACE: &str = "default";
// Generated subset of atto-common-source diagnostics.rs
const E_BANG_KEYWORD_WHITESPACE: &str = "E_BANG_KEYWORD_WHITESPACE";
const E_REMOVED_RT_FAIL: &str = "E_REMOVED_RT_FAIL";
/// atto-spec decisions/2026-12-31-int-division.md: a backend gives a `double` or
/// refuses. It must not truncate.
pub(crate) const INT_DIVISION: &str = "E_INT_DIVISION: '/' on two integers gives a double, which this compiler does not support yet; use Integer.div_trunc(a, b) for whole-number division";

// Use the same line boundaries as the Java/Rust source lexer and the
// quoted-template scanner. Keep byte offsets stable for all diagnostics.
/// A variable is written only as `set name <- value`, in every front end.
pub(crate) fn old_write(name: &str) -> String {
    format!("E_ASSIGN_NEEDS_ARROW: write `set {name} <- value` to give a variable a new value")
}
pub(crate) fn line_break_width(bytes: &[u8], at: usize) -> usize {
    match bytes.get(at).copied() {
        Some(b'\r' | b'\n') => 1,
        Some(0xc2) if bytes.get(at + 1) == Some(&0x85) => 2,
        Some(0xe2)
            if bytes.get(at + 1) == Some(&0x80)
                && matches!(bytes.get(at + 2).copied(), Some(0xa8 | 0xa9)) =>
        {
            3
        }
        _ => 0,
    }
}

fn whitespace_width(bytes: &[u8], at: usize) -> usize {
    match bytes.get(at).copied() {
        Some(b' ' | b'\t' | b'\x0b' | b'\x0c') => 1,
        _ => line_break_width(bytes, at),
    }
}

const MAX_NODES: usize = 4096;
const MAX_DEPTH: usize = 128;
const MAX_SOURCE: usize = 1024 * 1024;
const MAX_PARAMS: usize = 4;
const MAX_LOCALS: usize = 64;

// Historical Java v1 Lexer.java keyword inventory (93 spellings), pinned to
// Git blob bba9e091c0ad1c9b75e0c61e9dd173fcc18a236a.
// This only rejects reserved names in the narrow scalar parameter grammar.
// It does not claim parity of native lexer tokens, parser, or guest runtime.
const JAVA_V1_RESERVED_PARAMETER_NAMES: [&str; 92] = [
    "abstract",
    "actor",
    "arr",
    "as",
    "async",
    "await",
    "block",
    "break",
    "catch",
    "cb",
    "class",
    "conforms",
    "const",
    "continue",
    "contract",
    "cpu",
    "def",
    "default",
    "defer",
    "define",
    "do",
    "done",
    "elif",
    "else",
    "elseif",
    "end",
    "eq",
    "extends",
    "false",
    "fi",
    "finally",
    "fnc",
    "for",
    "from",
    "generator",
    "gpu",
    "if",
    "impl",
    "implements",
    "import",
    "interface",
    "is",
    "isoactor",
    "let",
    "loop",
    "match",
    "matches",
    "module",
    "mut",
    "namespace",
    "nb",
    "neq",
    "new",
    "nlex",
    "null",
    "obj",
    "of",
    "over",
    "panic",
    "private",
    "pub",
    "quantum",
    "raise",
    "readch",
    "recover",
    "return",
    "routine",
    "rt",
    "select",
    "self",
    "shared",
    "spawn",
    "static",
    "struct",
    "super",
    "suspends",
    "switch",
    "then",
    "throw",
    "trait",
    "trap",
    "true",
    "try",
    "type",
    "typeof",
    "types",
    "untrusted",
    "val",
    "void",
    "while",
    "writech",
    "yield",
];

fn is_java_v1_reserved_parameter_name(name: &str) -> bool {
    JAVA_V1_RESERVED_PARAMETER_NAMES
        .binary_search(&name)
        .is_ok()
        || primitive_spelling::is_type_name(name)
}

pub(crate) fn integer_digits(token: &str) -> Result<String, String> {
    let bytes = token.as_bytes();
    for (i, byte) in bytes.iter().enumerate() {
        if *byte == b'_'
            && (i == 0
                || i + 1 == bytes.len()
                || !bytes[i - 1].is_ascii_digit()
                || !bytes[i + 1].is_ascii_digit())
        {
            return Err("invalid i64 digit separator".into());
        }
    }
    Ok(token.replace('_', ""))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Literal(i64),
    Param(usize),
    Local(usize),
    Neg(Box<Expr>),
    Add(Box<Expr>, Box<Expr>),
    Sub(Box<Expr>, Box<Expr>),
    Mul(Box<Expr>, Box<Expr>),
    Div(Box<Expr>, Box<Expr>),
    Compare(u8, Box<Expr>, Box<Expr>),
    Choose(Box<Expr>, Box<Expr>, Box<Expr>),
    RefinementCast(Box<Expr>, i64, i64),
    I32Checked(Box<Expr>),
    BitXor(Box<Expr>, Box<Expr>),
    BitAnd(Box<Expr>, Box<Expr>),
    BitOr(Box<Expr>, Box<Expr>),
    NamedRem(Box<Expr>, Box<Expr>),
    NamedMod(Box<Expr>, Box<Expr>),
    NamedPow(Box<Expr>, Box<Expr>),
    ShiftRight8(Box<Expr>),
    /// Evaluate checked scalar expressions in order and keep the final value.
    Seq(Vec<Expr>),
    InlineTask(Box<Expr>),
    Sequence(Vec<Expr>, Box<Expr>),
    /// Eager arguments in the caller; callee locals and result in an isolated lexical slot frame.
    ScopedCall(Vec<Expr>, Vec<Expr>, Box<Expr>),
    ScalarLoop(
        Vec<Expr>,
        Vec<usize>,
        Box<Expr>,
        Vec<LoopStep>,
        Vec<Expr>,
        Box<Expr>,
    ),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoopStep {
    Bind(Expr, bool),
    Set(usize, Expr),
    Loop(Expr, Vec<LoopStep>),
    Exit(Expr, bool),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Program {
    pub parameters: Vec<String>,
    pub locals: Vec<Expr>,
    pub result: Expr,
    pub trace_steps: Vec<TraceStep>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum TraceStep {
    Begin(String),
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Token<'a> {
    Word(&'a str),
    Number(&'a str),
    Quoted(&'a str),
    Punct(u8),
    UnicodeNot,
    IntegerXor,
    ConditionalReturn(bool), // true means contiguous ?=
    End,
}

// Bounded scale arithmetic: 256-bit normalized components, 512-bit
// intermediates. No new dependency and no host integer overflow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ScaleUInt([u32; 16]);
impl ScaleUInt {
    const ZERO: Self = Self([0; 16]);
    const ONE: Self = Self([1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    fn from_u64(n: u64) -> Self {
        let mut x = Self::ZERO;
        x.0[0] = n as u32;
        x.0[1] = (n >> 32) as u32;
        x
    }
    fn low64(self) -> u64 {
        u64::from(self.0[0]) | (u64::from(self.0[1]) << 32)
    }
    fn fits256(self) -> bool {
        self.0[8..].iter().all(|v| *v == 0)
    }
    fn cmp(self, b: Self) -> std::cmp::Ordering {
        self.0.iter().rev().cmp(b.0.iter().rev())
    }
    fn sub(&mut self, b: Self) {
        let mut borrow = 0u64;
        for i in 0..16 {
            let a = u64::from(self.0[i]);
            let v = u64::from(b.0[i]) + borrow;
            self.0[i] = a.wrapping_sub(v) as u32;
            borrow = u64::from(a < v);
        }
    }
    fn shift(&mut self) {
        let mut carry = 0;
        for word in &mut self.0 {
            let next = *word >> 31;
            *word = (*word << 1) | carry;
            carry = next;
        }
    }
    fn mul256(self, b: Self) -> Self {
        let mut out = Self::ZERO;
        for i in 0..8 {
            let mut carry = 0u64;
            for j in 0..8 {
                let v = u64::from(self.0[i]) * u64::from(b.0[j]) + u64::from(out.0[i + j]) + carry;
                out.0[i + j] = v as u32;
                carry = v >> 32;
            }
            out.0[i + 8] = carry as u32;
        }
        out
    }
    fn divmod(self, b: Self) -> (Self, Self) {
        debug_assert!(b != Self::ZERO);
        let mut q = Self::ZERO;
        let mut r = Self::ZERO;
        for i in (0..512).rev() {
            let carry = r.0[15] >> 31 != 0;
            r.shift();
            r.0[0] |= (self.0[i / 32] >> (i % 32)) & 1;
            if carry || !r.cmp(b).is_lt() {
                r.sub(b);
                q.0[i / 32] |= 1u32 << (i % 32);
            }
        }
        (q, r)
    }
    fn gcd(mut a: Self, mut b: Self) -> Self {
        while b != Self::ZERO {
            let r = a.divmod(b).1;
            a = b;
            b = r;
        }
        a
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct QuantityScale(ScaleUInt, ScaleUInt);
impl QuantityScale {
    const ONE: Self = Self(ScaleUInt::ONE, ScaleUInt::ONE);
    fn inv(self) -> Self {
        Self(self.1, self.0)
    }
    fn mul(self, rhs: Self) -> Result<Self, String> {
        let n = self.0.mul256(rhs.0);
        let d = self.1.mul256(rhs.1);
        let g = ScaleUInt::gcd(n, d);
        let n = n.divmod(g).0;
        let d = d.divmod(g).0;
        if !n.fits256() || !d.fits256() {
            return Err("E_UNIT_LIMIT: scale components exceed 256 bits".into());
        }
        Ok(Self(n, d))
    }
    fn convert(self, v: i64, target: Self) -> Result<i64, String> {
        if v == 0 {
            return Ok(0);
        }
        let n = self.0.mul256(target.1);
        let d = self.1.mul256(target.0);
        let g = ScaleUInt::gcd(n, d);
        let n = n.divmod(g).0;
        let d = d.divmod(g).0;
        let (q, r) = ScaleUInt::from_u64(v.unsigned_abs()).divmod(d);
        if r != ScaleUInt::ZERO {
            return Err("E_UNIT_INEXACT: integer conversion".into());
        }
        let limit = if v < 0 { 1u64 << 63 } else { i64::MAX as u64 };
        if n.cmp(ScaleUInt::from_u64(limit)).is_gt()
            || q.cmp(ScaleUInt::from_u64(limit / n.low64())).is_gt()
        {
            return Err("E_UNIT_RANGE: integer conversion".into());
        }
        let m = q.low64() * n.low64();
        if v < 0 && m == 1u64 << 63 {
            return Ok(i64::MIN);
        }
        Ok(if v < 0 { -(m as i64) } else { m as i64 })
    }
}
#[derive(Clone)]
struct NamedAggregate {
    kind: &'static str,
    // Typed constants only; the scalar backend owns no aggregate runtime ABI.
    fields: std::collections::BTreeMap<String, (bool, i64)>,
}

type ScalarBindings = Vec<(String, Option<i64>, usize)>;

pub(crate) struct Parser<'a> {
    input: &'a str,
    pos: usize,
    newline_before_current: bool,
    pub(crate) current: Token<'a>,
    nodes: usize,
    parameters: Vec<String>,
    mutex_scan: bool,
    pub(crate) strict_fixed_arrays: bool,
    pub(crate) closed_growing_array_profile: bool,
    protocol_client: bool,
    hosted_http_actor: bool,
    closed_option_profile: bool,
    reusable_slot_profile: bool,
    point_placement_profile: bool,
    bindings: ScalarBindings,
    local_initializers: Vec<Expr>,
    named_aggregate_types: std::collections::BTreeMap<String, NamedAggregate>,
    named_aggregate_locals: std::collections::BTreeMap<String, NamedAggregate>,
    local_pair_keys: std::collections::BTreeMap<String, String>,
    allow_aggregate_wrapper_once: bool,
    pair_scope_checked: bool,
    entry_scope_checked: bool,
    unsigned_scalar: bool,
    attached_struct_target: bool,
    attached_scalar_values: bool,
    conditional_ternary: bool,
    value_region: bool,
    task_count: usize,
    ordinary_bool_profile: bool,
    finite_matcher_profile: bool,
    portable_unresolved: Option<(&'a str, usize)>,
}

fn identifier_start_width(text: &str, at: usize) -> usize {
    text.get(at..)
        .and_then(|tail| tail.chars().next())
        .filter(|c| c.is_alphabetic() || *c == '_' || *c == '〇')
        .map_or(0, char::len_utf8)
}

fn identifier_part_width(text: &str, at: usize) -> usize {
    text.get(at..)
        .and_then(|tail| tail.chars().next())
        .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '〇')
        .map_or(0, char::len_utf8)
}

fn is_comparison_bang(suffix: &str) -> bool {
    suffix.starts_with("!=")
        || suffix.strip_prefix("!eq").is_some_and(|tail| {
            !tail
                .chars()
                .next()
                .is_some_and(|ch| ch.is_alphanumeric() || ch == '_' || ch == '〇')
        })
}

// Shared block-comment cursor for the scalar lexer and contextual lookahead.
// The actor preflight already recognizes nested block comments; the main lexer
// must not interpret code inside them, and must fail on unterminated/nested bombs.
pub(crate) fn skip_block_comment(bytes: &[u8], start: usize) -> Result<usize, String> {
    if bytes.get(start..start.saturating_add(2)) != Some(&b"/*"[..]) {
        return Err("expected block comment".into());
    }
    let mut index = start + 2;
    let mut depth = 1usize;
    while index < bytes.len() {
        if bytes.get(index..index.saturating_add(2)) == Some(&b"/*"[..]) {
            depth += 1;
            if depth > 128 {
                return Err(format!("block comment nesting limit at byte {index}"));
            }
            index += 2;
        } else if bytes.get(index..index.saturating_add(2)) == Some(&b"*/"[..]) {
            depth -= 1;
            index += 2;
            if depth == 0 {
                return Ok(index);
            }
        } else {
            index += 1;
        }
    }
    Err(format!("unterminated block comment at byte {start}"))
}

type LexicalFailure = (&'static str, std::ops::Range<usize>);

/// Only report a token when the ordinary scalar frontend rejects with the
/// same failure. Never infer a position from prose or a later rejected token.
#[allow(dead_code)] // Shared with the diagnostics_v4 example.
pub fn diagnostic_lexical_failure(input: &str) -> Option<(&'static str, std::ops::Range<usize>)> {
    let rejected = parse(input).err()?;
    let mut parser = Parser::before_first_token(input, false).ok()?;
    loop {
        let mut failure = None;
        match parser.advance_observed(false, &mut failure) {
            Err(error) if error == rejected => return failure,
            Err(_) => return None,
            Ok(()) if parser.current == Token::End => return None,
            Ok(()) => {}
        }
    }
}

impl<'a> Parser<'a> {
    pub(crate) fn new(input: &'a str) -> Result<Self, String> {
        Self::with_mutex_scan(input, false)
    }

    fn with_mutex_scan(input: &'a str, mutex_scan: bool) -> Result<Self, String> {
        let mut p = Self::before_first_token(input, mutex_scan)?;
        p.next()?;
        Ok(p)
    }

    fn before_first_token(input: &'a str, mutex_scan: bool) -> Result<Self, String> {
        if input.len() > MAX_SOURCE {
            return Err("source exceeds 1 MiB limit".into());
        }
        if input.as_bytes().contains(&0) {
            return Err("source contains NUL byte".into());
        }
        Ok(Self {
            input,
            pos: 0,
            newline_before_current: false,
            current: Token::End,
            nodes: 0,
            parameters: Vec::new(),
            mutex_scan,
            strict_fixed_arrays: false,
            closed_growing_array_profile: false,
            protocol_client: false,
            hosted_http_actor: false,
            closed_option_profile: false,
            reusable_slot_profile: false,
            point_placement_profile: false,
            bindings: Vec::new(),
            local_initializers: Vec::new(),
            named_aggregate_types: Default::default(),
            named_aggregate_locals: Default::default(),
            local_pair_keys: Default::default(),
            allow_aggregate_wrapper_once: false,
            pair_scope_checked: false,
            entry_scope_checked: false,
            unsigned_scalar: false,
            attached_struct_target: false,
            attached_scalar_values: false,
            conditional_ternary: false,
            value_region: false,
            task_count: 0,
            ordinary_bool_profile: false,
            finite_matcher_profile: false,
            portable_unresolved: None,
        })
    }

    /// True when the next significant byte (after whitespace and line
    /// comments) opens a block. Used for contextual `task`/`nb` blocks.
    fn next_significant_offset(&self) -> Option<usize> {
        let b = self.input.as_bytes();
        let mut at = self.pos;
        loop {
            while at < b.len() {
                let width = whitespace_width(b, at);
                if width == 0 {
                    break;
                }
                at += width;
            }
            if b.get(at..at.saturating_add(2)) == Some(&b"//"[..]) {
                at += 2;
                while at < b.len() && line_break_width(b, at) == 0 {
                    at += 1;
                }
                continue;
            }
            if b.get(at..at.saturating_add(2)) == Some(&b"/*"[..]) {
                at = match skip_block_comment(b, at) {
                    Ok(end) => end,
                    Err(_) => return None,
                };
                continue;
            }
            return b.get(at).map(|_| at);
        }
    }
    fn next_significant_is(&self, expected: u8) -> bool {
        self.next_significant_offset()
            .is_some_and(|at| self.input.as_bytes()[at] == expected)
    }
    fn next_opens_block(&self) -> bool {
        self.next_significant_is(b'{')
    }

    fn next_significant_word_is(&self, expected: &str) -> bool {
        let b = self.input.as_bytes();
        let mut at = self.pos;
        loop {
            while at < b.len() {
                let width = whitespace_width(b, at);
                if width == 0 {
                    break;
                }
                at += width;
            }
            if b.get(at..at.saturating_add(2)) == Some(&b"//"[..]) {
                at += 2;
                while at < b.len() && line_break_width(b, at) == 0 {
                    at += 1;
                }
                continue;
            }
            if b.get(at..at.saturating_add(2)) == Some(&b"/*"[..]) {
                at = match skip_block_comment(b, at) {
                    Ok(end) => end,
                    Err(_) => return false,
                };
                continue;
            }
            let word = expected.as_bytes();
            if b.get(at..at.saturating_add(word.len())) == Some(word)
                && identifier_part_width(self.input, at + word.len()) == 0
            {
                return true;
            }
            let mut end = at;
            while identifier_part_width(self.input, end) != 0 {
                end += identifier_part_width(self.input, end);
            }
            return self
                .input
                .get(at..end)
                .is_some_and(|found| primitive_spelling::canonical(found) == expected);
        }
    }

    pub(crate) fn next(&mut self) -> Result<(), String> {
        self.advance_token(false)
    }

    // Only the exact initializer of a closed grouped class getter may consume
    // one "new" token. No receiver allocation is emitted or otherwise enabled.
    fn advance_token(&mut self, grouped_initializer: bool) -> Result<(), String> {
        self.advance_observed(grouped_initializer, &mut None)
    }

    fn advance_observed(
        &mut self,
        grouped_initializer: bool,
        failure: &mut Option<LexicalFailure>,
    ) -> Result<(), String> {
        let previous_end = self.pos;
        let b = self.input.as_bytes();
        let preceded_by_sync = self.current == Token::Word("sync");
        let preceded_by_as = self.current == Token::Word("as");
        let preceded_by_dot = self.current == Token::Punct(b'.');
        let allow_aggregate_wrapper = std::mem::take(&mut self.allow_aggregate_wrapper_once);
        loop {
            while self.pos < b.len() {
                let width = whitespace_width(b, self.pos);
                if width == 0 {
                    break;
                }
                self.pos += width;
            }
            if b.get(self.pos..self.pos.saturating_add(2)) == Some(&b"//"[..]) {
                self.pos += 2;
                // CR/LF/NEL/Unicode line separators all terminate // comments.
                // A comment must not swallow the following source declaration.
                while self.pos < b.len() && line_break_width(b, self.pos) == 0 {
                    self.pos += 1;
                }
                continue;
            }
            if b.get(self.pos..self.pos.saturating_add(2)) == Some(&b"/*"[..]) {
                self.pos = skip_block_comment(b, self.pos)?;
                continue;
            }
            break;
        }
        self.newline_before_current =
            (previous_end..self.pos).any(|offset| line_break_width(b, offset) != 0);
        if self.pos == b.len() {
            self.current = Token::End;
            return Ok(());
        }
        let start = self.pos;
        // Exact UTF-8 suspension aliases share the existing fail-closed effect gate.
        if self.input[start..].starts_with('⧖') || self.input[start..].starts_with('∂') {
            self.pos += 3;
            self.current = Token::Word("suspends");
            return Ok(());
        }
        // These tokens exist only in the isolated typed nominal value lane.
        // The ordinary scalar ownership denial remains unchanged.
        if self.attached_scalar_values {
            if self.input[start..].starts_with("copy!")
                && b.get(start + 5).is_some_and(|c| c.is_ascii_whitespace())
            {
                self.pos += 5;
                self.current = Token::Word("copy!");
                return Ok(());
            }
            for op in ["&&", "||", "==", "!=", "<=", ">="] {
                if self.input[start..].starts_with(op) {
                    self.pos += op.len();
                    self.current = Token::Word(op);
                    return Ok(());
                }
            }
        }
        if self.input[start..].starts_with('•') {
            self.pos += '•'.len_utf8();
            self.current = Token::Word("•");
            return Ok(());
        }
        if self.input[start..].starts_with("<-") {
            self.pos += 2;
            self.current = Token::Word("<-");
            return Ok(());
        }
        if (self.protocol_client
            || self.attached_struct_target
            || self.finite_matcher_profile
            || self.hosted_http_actor)
            && self.input[start..].starts_with("->")
        {
            self.pos += 2;
            self.current = Token::Word("->");
            return Ok(());
        }
        if self.input[start..].starts_with("^?") {
            self.pos += 2;
            let explicit = b.get(self.pos) == Some(&b'=');
            if explicit {
                self.pos += 1;
            }
            self.current = Token::ConditionalReturn(explicit);
            return Ok(());
        }
        // A double caret is one contiguous token. Never join split carets
        // across trivia, and do not reinterpret conditional-return markers.
        if self.input[start..].starts_with("^^") {
            self.pos += 2;
            self.current = Token::IntegerXor;
            return Ok(());
        }
        let first = b[self.pos];
        self.pos += 1;
        // Single caret is admitted only at explicit return positions.
        // Infix single caret remains a controlled scalar rejection.
        if first == b'^' {
            self.current = Token::Punct(b'^');
            return Ok(());
        }
        // Stage-0 cannot bind injected state lifetimes or borrow authority.
        // Surface a deliberate diagnostic before any source can be compiled.
        // Inspect only lexed source, so comment text cannot trigger admission.
        if first == b'@' {
            let mut end = self.pos;
            while end < b.len() && (b[end].is_ascii_alphanumeric() || b[end] == b'_') {
                end += 1;
            }
            let name = &self.input[self.pos..end];
            if matches!(name, "requires" | "ensures") {
                self.current = Token::Punct(b'@');
                return Ok(());
            }
            if matches!(
                name,
                "Inject" | "StateBacked" | "MutableStateContainer" | "StateContainer"
            ) {
                return Err(format!(
                    "STATE_INJECTION_UNSUPPORTED: @{name} requires owned state, typed borrow checking and lifecycle lowering"
                ));
            }
            // Only declaration boundaries may tokenize the ordinary sigil.
            // The parser must still authenticate the entire scalar binding.
            if matches!(self.current, Token::Punct(b'{' | b';') | Token::Word("int")) {
                self.current = Token::Punct(b'@');
                return Ok(());
            }
            return Err(format!(
                "ANNOTATION_UNSUPPORTED: @{name} requires typed annotation lowering"
            ));
        }
        if identifier_start_width(self.input, start) != 0 {
            self.pos = start + identifier_start_width(self.input, start);
            loop {
                let width = identifier_part_width(self.input, self.pos);
                if width == 0 {
                    break;
                }
                self.pos += width;
            }
            let spelling = &self.input[start..self.pos];
            if spelling == "return" && b.get(self.pos) == Some(&b'?') {
                self.pos += 1;
                let explicit = b.get(self.pos) == Some(&b'=');
                if explicit {
                    self.pos += 1;
                }
                self.current = Token::ConditionalReturn(explicit);
                return Ok(());
            }
            // `async` is another spelling of `susp` (atto-spec decision 2026-12-31).
            let suspends = spelling == "susp" || (spelling == "async" && !preceded_by_dot);
            self.current = Token::Word(if suspends {
                "suspends"
            } else {
                primitive_spelling::canonical_after(preceded_by_dot.then_some("."), spelling)
            });
            // Look ahead with the existing trivia-aware cursor before the parser
            // can consume or reject the reserved rt token on its own.
            if self.current == Token::Word("rt") && self.next_significant_word_is("fail") {
                *failure = Some((E_REMOVED_RT_FAIL, start..self.pos));
                return Err(format!(
                    "{E_REMOVED_RT_FAIL}: use typed throw! or raise! at byte {start}"
                ));
            }
            // Scalar stage-0 has no compiler-owned library linker.
            if self.current == Token::Word("import") {
                return Err("E_LIBRARY_PROFILE_UNSUPPORTED: atto.core/alloc/std and actor modules require verified import/profile lowering".into());
            }
            // Distinguish contextual bangs from comparisons.
            let suffix = &self.input[self.pos..];
            let comparison = is_comparison_bang(suffix);
            if matches!(self.current, Token::Word("lt" | "lifetime"))
                && suffix
                    .strip_prefix('!')
                    .is_some_and(|rest| rest.trim_ascii_start().starts_with('('))
            {
                *failure = Some(("E_LIFETIME_CONTEXT", start..self.pos + 1));
                return Err(format!(
                    "E_LIFETIME_CONTEXT: declare lt! a in the signature and use lt=a on borrowed types at byte {start}"
                ));
            }
            if self.current == Token::Word("seq") && !comparison && b.get(self.pos) == Some(&b'!') {
                self.pos += 1;
                self.current = Token::Word("seq!");
                return Ok(());
            }
            // Only the isolated slot parser may lex these exact operators.
            // Its mode cannot flow into the ordinary scalar parser.
            if self.reusable_slot_profile && !comparison && b.get(self.pos) == Some(&b'!') {
                let op = match self.current {
                    Token::Word("ref") => Some("ref!"),
                    Token::Word("deref") => Some("deref!"),
                    Token::Word("unref") => Some("unref!"),
                    Token::Word("alloc") if self.point_placement_profile => Some("alloc!"),
                    Token::Word("destroy") if self.point_placement_profile => Some("destroy!"),
                    Token::Word("free") if self.point_placement_profile => Some("free!"),
                    _ => None,
                };
                if let Some(op) = op {
                    if !b
                        .get(self.pos + 1)
                        .is_some_and(|c| b" \t\r\n\x0b\x0c".contains(c))
                    {
                        return Err(format!(
                            "{E_BANG_KEYWORD_WHITESPACE}: whitespace required after bang keyword"
                        ));
                    }
                    self.pos += 1;
                    self.current = Token::Word(op);
                    return Ok(());
                }
            }
            // Enforce the complete contextual suffix before semantic denial.
            if matches!(
                self.current,
                Token::Word(
                    "trap"
                        | "throw"
                        | "raise"
                        | "panic"
                        | "copy"
                        | "take"
                        | "move"
                        | "borrow"
                        | "share"
                        | "pin"
                        | "drop"
                        | "pipe"
                        | "rpipe"
                        | "stop"
                        | "expand"
                        | "freeze"
                        | "weak"
                        | "ref"
                        | "deref"
                        | "unref"
                )
            ) && b.get(self.pos) == Some(&b'!')
                && !comparison
            {
                let after = self.pos
                    + if matches!(
                        (self.current, b.get(self.pos + 1)),
                        (Token::Word("copy"), Some(b'!')) | (Token::Word("trap"), Some(b'?'))
                    ) {
                        2
                    } else {
                        1
                    };
                if !b.get(after).is_some_and(|c| b" \t\r\n\x0b\x0c".contains(c)) {
                    *failure = Some((E_BANG_KEYWORD_WHITESPACE, start..after));
                    return Err(format!(
                        "{E_BANG_KEYWORD_WHITESPACE}: whitespace required after bang keyword"
                    ));
                }
            }
            // Only the hosted HTTP signature parser admits its exact
            // mutable exchange loan. No ownership operation is made available
            // to the scalar compiler or to unrestricted actor bodies.
            if self.hosted_http_actor
                && self.current == Token::Word("borrow")
                && b.get(self.pos) == Some(&b'!')
                && !comparison
            {
                self.pos += 1;
                self.current = Token::Word("borrow!");
                return Ok(());
            }
            if matches!(
                self.current,
                Token::Word(
                    "copy"
                        | "take"
                        | "move"
                        | "borrow"
                        | "share"
                        | "pin"
                        | "drop"
                        | "freeze"
                        | "weak"
                        | "ref"
                        | "deref"
                        | "unref"
                )
            ) && b.get(self.pos) == Some(&b'!')
                && !comparison
            {
                return Err("OWNERSHIP_BANG_BACKEND_UNSUPPORTED: typed ownership and checked-handle native JIT lowering required".into());
            }
            if self.closed_option_profile
                && self.current == Token::Word("trap")
                && b.get(self.pos) == Some(&b'!')
                && !comparison
            {
                self.pos += 1;
                self.current = Token::Word("trap!");
                return Ok(());
            }
            if matches!(
                self.current,
                Token::Word("trap" | "throw" | "raise" | "panic")
            ) && b.get(self.pos) == Some(&b'!')
                && !comparison
            {
                return Err("EXCEPTION_BANG_BACKEND_UNSUPPORTED: typed guest Error/Result, unwind and actor supervisor lowering required".into());
            }
            if self.current == Token::Word("mut") {
                let mut at = self.pos;
                while b.get(at).is_some_and(|c| b" \t\r\n\x0b\x0c".contains(c)) {
                    at += 1;
                }
                if b.get(at..at.saturating_add(7)) == Some(&b"borrow!"[..])
                    && !is_comparison_bang(&self.input[at + 6..])
                {
                    if !b
                        .get(at + 7)
                        .is_some_and(|c| b" \t\r\n\x0b\x0c".contains(c))
                    {
                        return Err(format!(
                            "{E_BANG_KEYWORD_WHITESPACE}: whitespace required after bang keyword"
                        ));
                    }
                    return Err("OWNERSHIP_BANG_BACKEND_UNSUPPORTED: typed ownership and native JIT lowering required".into());
                }
            }
            if self.current == Token::Word("new")
                && !grouped_initializer
                && !self.mutex_scan
                && !self.point_placement_profile
                && !self.closed_growing_array_profile
            {
                return Err("E_ACTOR_MEMORY_GUEST_UNSUPPORTED: class allocation requires actor-owned heap, typed Ref32 and ownership lowering".into());
            }
            if self.current == Token::Word("unsafe") {
                return Err(format!(
                    "E_UNSAFE_UNSUPPORTED: unsafe effects and native grants are unavailable at byte {start}"
                ));
            }
            // Match requires a typed CFG and exhaustive pattern lowering.
            if !self.closed_option_profile
                && !self.finite_matcher_profile
                && self.current == Token::Word("match")
            {
                return Err(format!(
                    "MATCH_DEFAULT_BACKEND_UNSUPPORTED: typed patterns, checked fallback and exhaustiveness require CFG lowering at byte {start}"
                ));
            }
            // Macro declarations require compiler-time AST expansion.
            // Stage-0 must reject before CLIF/JIT, including unused macros.
            if self.current == Token::Word("macro") {
                return Err("CRANELIFT_MACRO_EXPANDER_REQUIRED: define macro requires compiler-only typed AST expansion and AOT semantic re-admission; no runtime/JIT fallback".into());
            }
            // Stage-0 has no actor runtime, supervisory CONTROL channel, or
            // minted ActorRef capability. Reject reserved authority syntax
            // lexically, including in unconsumed trailing source, before CLIF.
            // Comments are already skipped above.
            if matches!(
                self.current,
                Token::Word("proxy")
                    | Token::Word("ActorRef")
                    | Token::Word("ActorId" | "Supervisor" | "SupervisorId" | "SupervisorRef")
            ) || (!self.protocol_client && self.current == Token::Word("spawn"))
                // Only the bang spelling is the stop operation. Bare `stop` is a name.
                || (self.current == Token::Word("stop")
                    && b.get(self.pos) == Some(&b'!')
                    && !comparison)
            {
                return Err(
                    "actor and supervisor capabilities are unsupported in Cranelift stage-0".into(),
                );
            }
            // Not a semantic type rejection or a successful sum-type compile:
            // the scalar-only Cranelift backend cannot represent tagged
            // Option/Result payloads or classify guest trap control effects.
            // Refuse these reserved constructs before AST/native codegen.
            if !self.closed_option_profile
                && matches!(
                    self.current,
                    Token::Word("Option")
                        | Token::Word("Result")
                        | Token::Word("Some")
                        | Token::Word("None")
                        | Token::Word("Ok")
                        | Token::Word("Err")
                        | Token::Word("trap")
                )
            {
                return Err("typed Option/Result/trap is unsupported by the Cranelift scalar backend; requires verified tagged sum and guest control lowering".into());
            }
            // Collection and borrow syntax are not represented by scalar
            // stage-0 MIR. Reserve these names before CLIF/JIT output; a
            // parser syntax error is not a verified semantic borrow denial.
            // This prevents a future generic extension from accidentally
            // interpreting them as plain i64 parameters or functions.
            if matches!(
                self.current,
                Token::Word(
                    "Array"
                        | "FixedArray"
                        | "Vector"
                        | "List"
                        | "FixedList"
                        | "Slice"
                        | "Tuple"
                        | "Map"
                        | "Entry"
                        | "Record"
                        | "Set"
                        | "ReadLoan"
                        | "WriteLoan"
                )
            ) && !((self.strict_fixed_arrays || self.point_placement_profile)
                && self.current == Token::Word("Array"))
                && !(self.current == Token::Word("Entry") && self.next_significant_is(b'.'))
                && !(allow_aggregate_wrapper
                    && matches!(self.current, Token::Word("Record" | "Tuple")))
            {
                return Err("E_SAFE_COLLECTION_ACCESS_UNSUPPORTED: typed collection, bounds-safe Option and static loan provenance lowering are unavailable in Cranelift stage-0".into());
            }
            // cpu/gpu/quantum are execution-domain words reserved by every
            // backend (Java and LLVM reject them as identifiers). This JIT
            // lowers no execution region or CPU/GPU Task, so refuse them
            // here rather than through an incidental syntax error.
            if let Token::Word(word @ ("cpu" | "gpu" | "quantum")) = self.current {
                return Err(format!(
                    "EXECUTION_DOMAIN_UNSUPPORTED: execution domain '{word}' is reserved and not lowered by the Cranelift backend; no implicit CPU fallback"
                ));
            }
            if (self.current == Token::Word("nb") && self.next_opens_block())
                || (self.current == Token::Word("task")
                    && (self.next_opens_block() || self.next_significant_is(b'<'))
                    && !preceded_by_sync)
            {
                return Err("EXECUTION_DOMAIN_UNSUPPORTED: E_TASK_UNSUPPORTED: execution task requires scheduler-aware Future lowering; no implicit inline execution".into());
            }
        } else if matches!(first, b'\'' | b'"' | b'`') {
            self.pos = quoted_source::scan_quoted(self.input, start)?;
            self.current = Token::Quoted(&self.input[start..self.pos]);
        } else if first.is_ascii_digit() {
            while self.pos < b.len() && (b[self.pos].is_ascii_digit() || b[self.pos] == b'_') {
                self.pos += 1;
            }
            self.current = Token::Number(&self.input[start..self.pos]);
        } else if first == b'@' {
            // A recognized injection annotation is NOT source support.
            // Explicitly fail closed before any native JIT emission rather than
            // accidentally ignoring state-region ownership semantics.
            let remainder = &b[self.pos..];
            let intrinsic = b"Inject";
            let exact = remainder.starts_with(intrinsic)
                && remainder
                    .get(intrinsic.len())
                    .is_none_or(|next| !next.is_ascii_alphanumeric() && *next != b'_');
            if exact {
                return Err("@Inject state-container lowering requires verified private regions, scoped borrows and runtime admission; unsupported in Cranelift".into());
            }
            return Err(
                "source annotations require checked compiler lowering; unsupported in Cranelift"
                    .into(),
            );
        } else if self.input[start..].starts_with('¬') {
            self.pos = start + '¬'.len_utf8();
            self.current = Token::UnicodeNot;
        } else if first == b'~' {
            return Err(format!(
                "TILDE_AGGREGATE_BACKEND_UNSUPPORTED: typed Map/Record requires validated aggregate layout and ownership at byte {start}"
            ));
        } else if first == b'=' && b.get(self.pos) == Some(&b'>') {
            return Err("E_UNSUPPORTED_MAP_ENTRY: nominal Entry => requires typed key/value, ownership and guest lowering".into());
        } else if first == b'?' && preceded_by_as {
            return Err(
                "E_REFINEMENT_CAST: optional checked casts are not admitted in this profile".into(),
            );
        } else if first == b'!'
            && ((self.strict_fixed_arrays
                && matches!(
                    self.current,
                    Token::Word("if") | Token::Punct(b'(' | b'&' | b'|') | Token::UnicodeNot
                ))
                || (self.ordinary_bool_profile
                    && matches!(
                        self.current,
                        Token::Word("if" | "return")
                            | Token::Punct(b'(' | b'&' | b'|' | b'=')
                            | Token::UnicodeNot
                    )))
            && b.get(self.pos) != Some(&b'=')
            && !self.input[self.pos..].starts_with("eq")
        {
            // Only the strict typed predicate parser consumes this token.
            // A preceding callable/ownership name never enters this branch.
            self.current = Token::UnicodeNot;
        } else if first == b'!' && b.get(self.pos) != Some(&b'=') {
            // Bang invocation is not a runtime scalar call.
            return Err("CRANELIFT_MACRO_EXPANDER_REQUIRED: bang invocation requires compile-time macro expansion before AOT/CLIF; no runtime/JIT fallback".into());
        } else if ((self.protocol_client
            || self.closed_option_profile
            || self.attached_struct_target
            || self.conditional_ternary
            || self.ordinary_bool_profile)
            && first == b'?')
            || b"()+-*/{}[];:,><=.!&|".contains(&first)
        {
            self.current = Token::Punct(first);
        } else {
            return Err(format!("invalid character at byte {start}"));
        }
        Ok(())
    }

    fn take(&mut self, t: Token<'a>) -> Result<bool, String> {
        if self.current == t {
            self.next()?;
            Ok(true)
        } else {
            Ok(false)
        }
    }
    fn expect(&mut self, t: Token<'a>) -> Result<(), String> {
        if self.take(t)? {
            Ok(())
        } else {
            Err(format!("unexpected token at byte {}", self.pos))
        }
    }
    fn name(&mut self) -> Result<String, String> {
        match self.current {
            Token::Word(s) if s != "seq!" => {
                let out = s.to_owned();
                self.next()?;
                Ok(out)
            }
            _ => Err("expected identifier".into()),
        }
    }
    fn node(&mut self, x: Expr) -> Result<Expr, String> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err("AST node budget exceeded".into());
        }
        Ok(x)
    }
    /// Sequences are scoped, never tuples or callable argument lists.
    /// Even unused earlier values must retain arithmetic trap behavior.
    fn sequence(&mut self, depth: usize, close: u8, consume_close: bool) -> Result<Expr, String> {
        if depth > MAX_DEPTH {
            return Err("expression depth budget exceeded".into());
        }
        if self.current == Token::Punct(close) {
            return Err("E_SEQ_EMPTY: sequence must have at least one expression".into());
        }
        let mut expressions = Vec::new();
        loop {
            if expressions.len() >= 16 {
                return Err("E_SEQ_LIMIT: at most 16 scalar expressions per sequence".into());
            }
            if matches!(self.current, Token::Punct(b',' | b';' | b')') | Token::End) {
                return Err("E_SEQ_COMMA: missing scalar sequence expression".into());
            }
            expressions.push(self.expr(0, depth + 1)?);
            if !self.take(Token::Punct(b','))? {
                break;
            }
        }
        if self.current != Token::Punct(close) {
            return Err("E_SEQ_DELIMITER: expected sequence closing delimiter".into());
        }
        if consume_close {
            self.next()?;
        }
        self.node(Expr::Seq(expressions))
    }
    // Deliberately bounded to the trusted, non-suspending scalar subset.
    // Every inline return exits this lexical body, not the enclosing main().
    // Unknown-effect calls, child spawns, loans, cleanup and suspension reject.
    fn inline_task(&mut self, depth: usize, discard: bool) -> Result<Expr, String> {
        if depth > MAX_DEPTH {
            return Err("expression depth budget exceeded".into());
        }
        self.expect(Token::Word("sync"))?;
        self.task_count += 1;
        if self.value_region {
            return Err("E_IF_EFFECT: task in value chain".into());
        }
        self.expect(Token::Word("task"))?;
        let payload = if self.take(Token::Punct(b'<'))? {
            let is_int = if self.take(Token::Word("int"))? {
                true
            } else if self.take(Token::Word("void"))? {
                false
            } else {
                return Err(
                    "E_TASK_RETURN_TYPE: inline scalar tasks accept int or void only".into(),
                );
            };
            self.expect(Token::Punct(b'>'))?;
            Some(is_int)
        } else {
            None
        };
        // A discarded inline task is a void-only statement: do not erase
        // nonvoid payload types, even if the task body has no return.
        if discard && payload == Some(true) {
            return Err("E_TASK_RETURN_TYPE: do sync task requires void".into());
        }
        self.expect(Token::Punct(b'{'))?;
        if matches!(self.current, Token::Word("val" | "let" | "const")) {
            return self.inline_local_frame(depth, discard, payload);
        }
        let effects = self.inline_statements(depth + 1)?;
        let value = if self.take(Token::Word("return"))? {
            if self.take(Token::Punct(b';'))? {
                None
            } else {
                let value = self.expr(0, depth + 1)?;
                self.expect(Token::Punct(b';'))?;
                Some(value)
            }
        } else {
            None
        };
        self.expect(Token::Punct(b'}'))?;
        if (payload == Some(true) && value.is_none()) || (payload == Some(false) && value.is_some())
        {
            return Err("E_TASK_RETURN_TYPE: inline task payload and return do not agree".into());
        }
        if discard && value.is_some() {
            return Err("E_TASK_RETURN_TYPE: do sync task cannot return a value".into());
        }
        if !discard && value.is_none() {
            return Err("E_TASK_RETURN_TYPE: void inline task cannot be used as int".into());
        }
        // Internal sentinel is unobservable: void tasks occur only in
        // discarded statement context, and their result never escapes.
        let value = match value {
            Some(v) => v,
            None => self.node(Expr::Literal(0))?,
        };
        let body = if effects.is_empty() {
            value
        } else {
            self.node(Expr::Sequence(effects, Box::new(value)))?
        };
        self.node(Expr::InlineTask(Box::new(body)))
    }

    fn scalar_captures(&mut self) -> Result<(Vec<Expr>, ScalarBindings), String> {
        let mut captures = Vec::new();
        let mut bindings = Vec::new();
        for (index, name) in self.parameters.clone().into_iter().enumerate() {
            // Capture the newest local parameter version below, never the
            // superseded incoming parameter alongside the same lexical name.
            if self.bindings.iter().any(|(bound, _, _)| bound == &name) {
                continue;
            }
            bindings.push((name, None, captures.len()));
            captures.push(self.node(Expr::Param(index))?);
        }
        for (name, constant, slot) in self.bindings.clone() {
            if constant.is_some() {
                bindings.push((name, constant, 0));
            } else {
                bindings.push((name, None, captures.len()));
                captures.push(self.node(Expr::Local(slot))?);
            }
        }
        if captures.len() > 8 {
            return Err("E_TASK_CAPTURE_LIMIT: inline scalar frame admits eight captures".into());
        }
        Ok((captures, bindings))
    }

    // Preserve order and faults inside a lazy branch. ScopedCall gives each
    // arm its own local slots, with already evaluated outer operands as inputs.
    fn value_arm(&mut self, depth: usize) -> Result<Expr, String> {
        if depth > MAX_DEPTH {
            return Err("E_VALUE_ARM: depth limit".into());
        }
        let (captures, bindings) = self.scalar_captures()?;
        let old_params = std::mem::take(&mut self.parameters);
        let old_bindings = std::mem::replace(&mut self.bindings, bindings);
        let parsed = (|| -> Result<Expr, String> {
            let mut prefix = Vec::new();
            loop {
                if captures.len() + prefix.len() >= MAX_LOCALS {
                    return Err("E_VALUE_ARM: local limit".into());
                }
                if self.take(Token::Word("const"))? {
                    self.expect(Token::Word("int"))?;
                    let name = self.name()?;
                    if is_java_v1_reserved_parameter_name(&name)
                        || matches!(
                            name.as_str(),
                            "true" | "false" | "int" | "bool" | "main" | "ifnot" | "unless"
                        )
                        || self.bindings.iter().any(|(key, _, _)| key == &name)
                    {
                        return Err("E_VALUE_ARM: invalid or duplicate local".into());
                    }
                    self.expect(Token::Punct(b'='))?;
                    let init = self.expr(0, depth + 1)?;
                    self.expect(Token::Punct(b';'))?;
                    self.bindings
                        .push((name, None, captures.len() + prefix.len()));
                    prefix.push(init);
                    continue;
                }
                let value = self.expr(0, depth + 1)?;
                let comma = self.take(Token::Punct(b','))?;
                let semi = !comma && self.take(Token::Punct(b';'))?;
                if !comma && matches!(self.current, Token::Word("else" | "elif" | "fi")) {
                    return self.node(Expr::ScopedCall(captures, prefix, Box::new(value)));
                }
                if !comma && !semi {
                    return Err("E_VALUE_ARM: expected separator or arm boundary".into());
                }
                prefix.push(value);
            }
        })();
        self.parameters = old_params;
        self.bindings = old_bindings;
        parsed
    }

    fn scalar_comparison(&mut self, lhs: Expr, depth: usize) -> Result<Expr, String> {
        let op = match self.current {
            Token::Word("eq") => 0,
            Token::Word("neq") => 1,
            Token::Punct(b'<') => 2,
            Token::Punct(b'>') => 4,
            _ => return Err("E_TYPE: conditional requires bool".into()),
        };
        let inclusive = op >= 2 && self.input.as_bytes().get(self.pos) == Some(&b'=');
        self.next()?;
        if inclusive {
            self.expect(Token::Punct(b'='))?;
        }
        let rhs = self.expr(0, depth + 1)?;
        self.node(Expr::Compare(
            op + u8::from(inclusive),
            Box::new(lhs),
            Box::new(rhs),
        ))
    }

    fn value_chain(&mut self, depth: usize) -> Result<Expr, String> {
        let inverted = self.current != Token::Word("if");
        self.next()?;
        let mut arms = Vec::new();
        loop {
            if arms.len() >= 127 {
                return Err("E_VALUE_ARM: too many arms".into());
            }
            let test = if matches!(self.current, Token::Word("true" | "false")) {
                let truth = self.current == Token::Word("true");
                self.next()?;
                self.node(Expr::Literal(i64::from(truth)))?
            } else {
                let lhs = self.expr(0, depth + 1)?;
                self.scalar_comparison(lhs, depth)?
            };
            self.expect(Token::Word("then"))?;
            arms.push((test, self.value_arm(depth + 1)?));
            if !self.take(Token::Word("elif"))? {
                break;
            }
        }
        self.expect(Token::Word("else"))?;
        let mut tail = self.value_arm(depth + 1)?;
        self.expect(Token::Word("fi"))?;
        for (index, (test, mut yes)) in arms.into_iter().enumerate().rev() {
            if inverted && index == 0 {
                std::mem::swap(&mut yes, &mut tail);
            }
            tail = self.node(Expr::Choose(Box::new(test), Box::new(yes), Box::new(tail)))?;
        }
        Ok(tail)
    }

    // Closed synchronous scalar frame: copied SSA captures, no escaping
    // local storage, scheduler operation or writeback into the caller.
    fn inline_local_frame(
        &mut self,
        depth: usize,
        discard: bool,
        payload: Option<bool>,
    ) -> Result<Expr, String> {
        let (captures, bindings) = self.scalar_captures()?;
        let old_params = std::mem::take(&mut self.parameters);
        let old_bindings = std::mem::replace(&mut self.bindings, bindings);
        let parsed = (|| -> Result<(Vec<Expr>, Expr), String> {
            let mut initializers = Vec::new();
            let mut mutable_locals = std::collections::BTreeSet::new();
            loop {
                let mutable = self.take(Token::Word("let"))?;
                let fixed = !mutable
                    && (self.take(Token::Word("val"))? || self.take(Token::Word("const"))?);
                let write = !mutable && !fixed && self.take(Token::Word("set"))?;
                if !mutable && !fixed && !write {
                    break;
                }
                let typed = !write && self.take(Token::Word("int"))?;
                let name = self.name()?;
                let previous = self
                    .bindings
                    .iter()
                    .position(|(known, _, _)| known == &name);
                if is_java_v1_reserved_parameter_name(&name)
                    || matches!(
                        name.as_str(),
                        "sync" | "task" | "yield" | "Integer" | "main" | "int" | "seq" | "set"
                    )
                    || self.named_aggregate_locals.contains_key(&name)
                    || self.named_aggregate_types.contains_key(&name)
                {
                    return Err("E_TASK_LOCAL: invalid scalar local".into());
                }
                if write && !mutable_locals.contains(&name) {
                    return Err("E_TASK_LOCAL: set requires a task-local let".into());
                }
                if fixed && previous.is_some() {
                    return Err("E_TASK_LOCAL: duplicate fixed local".into());
                }
                if !write && !typed && self.take(Token::Punct(b':'))? {
                    self.expect(Token::Word("int"))?;
                }
                if captures.len() + initializers.len() >= MAX_LOCALS {
                    return Err("E_TASK_LOCAL: over-budget inline local or write".into());
                }
                if write {
                    if !self.take(Token::Word("<-"))? {
                        return Err(old_write(&name));
                    }
                } else {
                    self.expect(Token::Punct(b'='))?;
                }
                let init = self.expr(0, depth + 1)?;
                self.expect(Token::Punct(b';'))?;
                let slot = captures.len() + initializers.len();
                initializers.push(init);
                if mutable {
                    mutable_locals.insert(name.clone());
                }
                if let Some(index) = previous {
                    // A shadow/rebind reads the previous version until RHS
                    // evaluation is complete; never changes caller captures.
                    self.bindings[index] = (name, None, slot);
                } else {
                    self.bindings.push((name, None, slot));
                }
            }
            let effects = self.inline_statements(depth + 1)?;
            let value = if self.take(Token::Word("return"))? {
                if self.take(Token::Punct(b';'))? {
                    None
                } else {
                    let value = self.expr(0, depth + 1)?;
                    self.expect(Token::Punct(b';'))?;
                    Some(value)
                }
            } else {
                None
            };
            self.expect(Token::Punct(b'}'))?;
            if (discard && value.is_some())
                || (!discard && value.is_none())
                || (payload == Some(true) && value.is_none())
                || (payload == Some(false) && value.is_some())
            {
                return Err(
                    "E_TASK_RETURN_TYPE: inline task payload and return do not agree".into(),
                );
            }
            let value = match value {
                Some(value) => value,
                None => self.node(Expr::Literal(0))?,
            };
            let body = if effects.is_empty() {
                value
            } else {
                self.node(Expr::Sequence(effects, Box::new(value)))?
            };
            Ok((initializers, body))
        })();
        self.parameters = old_params;
        self.bindings = old_bindings;
        let (initializers, body) = parsed?;
        let frame = self.node(Expr::ScopedCall(captures, initializers, Box::new(body)))?;
        self.node(Expr::InlineTask(Box::new(frame)))
    }

    fn inline_statements(&mut self, depth: usize) -> Result<Vec<Expr>, String> {
        let mut effects = Vec::new();
        loop {
            let do_prefix = self.take(Token::Word("do"))?;
            if self.current != Token::Word("sync") {
                if do_prefix {
                    return Err(
                        "E_TASK_UNSUPPORTED: do task requires cancellable child lowering".into(),
                    );
                }
                break;
            }
            if !do_prefix {
                return Err("E_SYNTAX: void sync task statement requires do".into());
            }
            effects.push(self.inline_task(depth + 1, true)?);
            // A semicolon after do sync task is optional in the canonical grammar.
            self.take(Token::Punct(b';'))?;
            if effects.len() > MAX_NODES {
                return Err("AST node budget exceeded".into());
            }
        }
        Ok(effects)
    }

    fn checked_i64_cast_target(&mut self) -> Result<(), String> {
        if !self.take(Token::Word("int"))? && !self.take(Token::Word("i64"))? {
            return Err("unsupported checked cast target (only int/i64 is supported)".into());
        }
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err("AST node budget exceeded".into());
        }
        Ok(())
    }

    pub(crate) fn aggregate_name(&mut self) -> Result<String, String> {
        let name = self.name()?;
        Self::validate_aggregate_name(&name)?;
        Ok(name)
    }

    fn validate_aggregate_name(name: &str) -> Result<(), String> {
        if name.len() > 128
            || is_java_v1_reserved_parameter_name(name)
            || matches!(
                name,
                "infer"
                    | "main"
                    | "Record"
                    | "Tuple"
                    | "struct"
                    | "record"
                    | "tuple"
                    | "Integer"
                    | "String"
                    | "Bool"
                    | "Any"
                    | "Unknown"
                    | "Object"
                    | "Error"
                    | "Symbol"
                    | "Array"
                    | "List"
                    | "Vector"
                    | "Slice"
                    | "FixedArray"
                    | "FixedList"
                    | "Map"
                    | "Set"
                    | "Pair"
                    | "Entry"
                    | "Option"
                    | "Result"
                    | "Future"
                    | "Channel"
                    | "ActorId"
                    | "ActorRef"
                    | "Mutex"
                    | "MutexGuard"
                    | "SharedMutex"
                    | "Generator"
                    | "Iterator"
                    | "Function"
                    | "Fnc"
                    | "string"
                    | "bool"
                    | "float"
                    | "int"
                    | "i64"
                    | "void"
                    | "self"
                    | "seq"
                    | "sync"
                    | "task"
                    | "yield"
                    | "unsafe"
                    | "pipe"
                    | "rpipe"
                    | "using"
                    | "pure"
                    | "begin"
                    | "maybe"
                    | "persistent"
                    | "durable"
                    | "guard"
                    | "boolean"
                    | "Pointer"
                    | "ActorMail"
                    | "ReadLoan"
                    | "WriteLoan"
                    | "Atomic"
                    | "AtomicRef"
                    | "AtomicBool"
                    | "AtomicInt"
                    | "AtomicLong"
                    | "AtomicI8"
                    | "AtomicI16"
                    | "AtomicI32"
                    | "AtomicI64"
                    | "AtomicU8"
                    | "AtomicU16"
                    | "AtomicU32"
                    | "AtomicU64"
                    | "Arc"
                    | "Weak"
                    | "Box"
                    | "Rc"
                    | "RwLock"
                    | "RwLockReadGuard"
                    | "RwLockWriteGuard"
                    | "UnsafeCell"
                    | "i8"
                    | "i16"
                    | "i32"
                    | "u8"
                    | "u16"
                    | "u32"
                    | "u64"
                    | "f32"
                    | "f64"
                    | "uint"
                    | "decimal"
                    | "bigint"
            )
        {
            return Err("E_TYPE_NAME: reserved or oversized aggregate identifier".into());
        }
        Ok(())
    }

    // Lookahead is observational: restore lexer cursor, newline and one-shot gate.
    fn record_literal_ahead(&mut self) -> Result<bool, String> {
        if !matches!(self.current, Token::Punct(b'(' | b'{')) {
            return Ok(false);
        }
        let saved = (
            self.pos,
            self.current,
            self.newline_before_current,
            self.allow_aggregate_wrapper_once,
        );
        let answer = (|| -> Result<bool, String> {
            self.next()?;
            if self.current == Token::Punct(b':') {
                return Ok(true);
            }
            if !matches!(self.current, Token::Word(_)) {
                return Ok(false);
            }
            self.next()?;
            Ok(match self.current {
                Token::Punct(b':') => {
                    !self.next_significant_is(b':') && !self.next_significant_is(b'=')
                }
                Token::Punct(b'=') => !self.next_significant_is(b'='),
                _ => false,
            })
        })();
        (
            self.pos,
            self.current,
            self.newline_before_current,
            self.allow_aggregate_wrapper_once,
        ) = saved;
        answer
    }

    fn record_const_field(&self, name: &str) -> Result<(bool, i64), String> {
        self.bindings
            .iter()
            .find(|(n, _, _)| n == name)
            .and_then(|(_, value, _)| *value)
            .map(|value| (false, value))
            .ok_or_else(|| "E_RECORD_CAPTURE: requires initialized constexpr int".into())
    }

    fn aggregate_literal_field(&mut self) -> Result<(bool, i64), String> {
        if self.take(Token::Word("true"))? {
            return Ok((true, 1));
        }
        if self.take(Token::Word("false"))? {
            return Ok((true, 0));
        }
        let negative = self.take(Token::Punct(b'-'))?;
        let Token::Number(raw) = self.current else {
            return Err("E_TYPE_INFER_AMBIGUOUS: bool/int literal required".into());
        };
        let digits = integer_digits(raw)?;
        if digits.len() > 64 {
            return Err("i64 literal length limit".into());
        }
        let signed = if negative {
            format!("-{digits}")
        } else {
            digits
        };
        let value = signed
            .parse::<i64>()
            .map_err(|_| "i64 literal out of range")?;
        self.next()?;
        Ok((false, value))
    }

    // Recognize the contiguous separator using the real lexer cursor.
    // Trivia may precede :=, but never split the operator.
    fn pair_separator_ahead(&self) -> bool {
        let bytes = self.input.as_bytes();
        let mut at = self.pos;
        loop {
            let width = whitespace_width(bytes, at);
            if width != 0 {
                at += width;
                continue;
            }
            if bytes.get(at..at.saturating_add(2)) == Some(&b"//"[..]) {
                at += 2;
                while at < bytes.len() && line_break_width(bytes, at) == 0 {
                    at += 1;
                }
                continue;
            }
            if bytes.get(at..at.saturating_add(2)) == Some(&b"/*"[..]) {
                at = match skip_block_comment(bytes, at) {
                    Ok(end) => end,
                    Err(_) => return false,
                };
                continue;
            }
            return bytes.get(at..at.saturating_add(2)) == Some(&b":="[..]);
        }
    }

    fn take_pair_separator(&mut self) -> Result<bool, String> {
        if self.current != Token::Punct(b':') || self.input.as_bytes().get(self.pos) != Some(&b'=')
        {
            return Ok(false);
        }
        self.next()?;
        self.expect(Token::Punct(b'='))?;
        Ok(true)
    }

    // Preserve the older immediately projected Pair.of(...).second path.
    // Only a complete factory followed by the local statement terminator
    // selects stored Pair admission; lookahead uses bounded lexer tokens.
    fn stored_pair_factory_ahead(&self) -> bool {
        if self.current != Token::Word("Pair") {
            return false;
        }
        let Ok(mut scan) = Parser::new(&self.input[self.pos..]) else {
            return false;
        };
        if scan.expect(Token::Punct(b'.')).is_err()
            || scan.expect(Token::Word("of")).is_err()
            || scan.expect(Token::Punct(b'(')).is_err()
        {
            return false;
        }
        let mut depth = 1usize;
        for _ in 0..MAX_NODES {
            match scan.current {
                Token::End => return false,
                Token::Punct(b'(') => depth += 1,
                Token::Punct(b')') => {
                    depth -= 1;
                    if depth == 0 {
                        return scan.next().is_ok() && scan.current == Token::Punct(b';');
                    }
                }
                _ => {}
            }
            if scan.next().is_err() {
                return false;
            }
        }
        false
    }

    fn local_pair_key(&mut self) -> Result<String, String> {
        if let Token::Quoted(raw) = self.current {
            let bytes = raw.as_bytes();
            if bytes.len() < 2
                || !matches!(bytes[0], b'\'' | b'"')
                || !bytes[1..bytes.len() - 1]
                    .iter()
                    .all(|c| (32..=126).contains(c) && *c != 92 && *c != 36)
            {
                return Err("E_PAIR_KEY_UNSUPPORTED: plain literal string required".into());
            }
            let key = raw[1..raw.len() - 1].to_owned();
            self.next()?;
            return Ok(key);
        }
        self.aggregate_name()
    }

    fn publish_local_pair(&mut self, name: String, key: String, value: i64) -> Result<(), String> {
        if name == "Pair"
            || self.parameters.iter().any(|n| n == "Pair")
            || self.bindings.iter().any(|(n, _, _)| n == "Pair")
        {
            return Err("E_PAIR_SCOPE_UNSUPPORTED: competing Pair name".into());
        }
        if self.parameters.contains(&name)
            || self.bindings.iter().any(|(n, _, _)| n == &name)
            || self.named_aggregate_locals.contains_key(&name)
            || self.named_aggregate_types.contains_key(&name)
        {
            return Err("E_DUPLICATE: duplicate Pair local".into());
        }
        if self.named_aggregate_locals.len() + self.bindings.len() >= MAX_LOCALS {
            return Err("local binding count exceeds 64".into());
        }
        self.named_aggregate_locals.insert(
            name.clone(),
            NamedAggregate {
                kind: "Pair",
                fields: std::collections::BTreeMap::from([("value".into(), (false, value))]),
            },
        );
        self.local_pair_keys.insert(name, key);
        Ok(())
    }

    fn local_pair_payload(
        &mut self,
        name: String,
        key: String,
        factory: bool,
    ) -> Result<(), String> {
        // The existing checked constant evaluator is authoritative. No
        // runtime effect, parameter, owned value or mutable alias is erased.
        let expr = self.expr(0, 0)?;
        validate_ast_depth(&expr)?;
        let value = eval_const_i64(&expr)?;
        if factory {
            self.expect(Token::Punct(b')'))?;
        }
        self.expect(Token::Punct(b';'))?;
        self.publish_local_pair(name, key, value)
    }

    fn typed_local_pair_alias(&mut self) -> Result<(), String> {
        self.expect(Token::Word("Pair"))?;
        self.expect(Token::Punct(b'<'))?;
        self.expect(Token::Word("int"))?;
        self.expect(Token::Punct(b'>'))?;
        let name = self.aggregate_name()?;
        self.expect(Token::Punct(b'='))?;
        let origin = self.aggregate_name()?;
        let key = self
            .local_pair_keys
            .get(&origin)
            .ok_or("E_PAIR_TYPE: expected local Pair<int>")?
            .clone();
        let row = self
            .named_aggregate_locals
            .get(&origin)
            .ok_or("E_PAIR_TYPE: missing Pair provenance")?;
        if row.kind != "Pair" {
            return Err("E_PAIR_TYPE: incompatible aggregate kind".into());
        }
        let &(is_bool, value) = row
            .fields
            .get("value")
            .ok_or("E_PAIR_TYPE: missing Pair payload")?;
        if is_bool {
            return Err("E_PAIR_TYPE: expected int payload".into());
        }
        self.expect(Token::Punct(b';'))?;
        self.publish_local_pair(name, key, value)
    }

    fn named_aggregate_binding(&mut self) -> Result<(), String> {
        let kind = match self.current {
            Token::Word("Record") => "Record",
            Token::Word("Tuple") => "Tuple",
            Token::Word("struct") => "struct",
            _ => return Err("E_NAMED_AGGREGATE_PROFILE: expected wrapper".into()),
        };
        self.next()?;
        let mut alias = None;
        let mut introduce = false;
        if self.take(Token::Punct(b'<'))? {
            introduce = self.take(Token::Word("infer"))?;
            let name = self.aggregate_name()?;
            self.expect(Token::Punct(b'>'))?;
            if introduce
                && (self.named_aggregate_types.contains_key(&name)
                    || self.named_aggregate_locals.contains_key(&name)
                    || self.parameters.contains(&name)
                    || self.bindings.iter().any(|(n, _, _)| n == &name))
            {
                return Err("E_DUPLICATE_TYPE: aggregate alias already declared".into());
            }
            if !introduce {
                let expected = self
                    .named_aggregate_types
                    .get(&name)
                    .ok_or("E_UNKNOWN_TYPE: unknown aggregate alias")?;
                if expected.kind != kind {
                    return Err("E_AGGREGATE_KIND: aggregate wrapper mismatch".into());
                }
            }
            alias = Some(name);
        }
        let name = self.aggregate_name()?;
        if self.parameters.contains(&name)
            || self.bindings.iter().any(|(n, _, _)| n == &name)
            || self.named_aggregate_locals.contains_key(&name)
            || self.named_aggregate_types.contains_key(&name)
            || alias.as_ref().is_some_and(|a| a == &name)
        {
            return Err("duplicate aggregate local".into());
        }
        if self.named_aggregate_locals.len() + self.bindings.len() >= MAX_LOCALS {
            return Err("local binding count exceeds 64".into());
        }
        self.expect(Token::Punct(b'='))?;
        self.finish_named_aggregate(kind, name, alias, introduce)
    }

    fn finish_named_aggregate(
        &mut self,
        kind: &'static str,
        name: String,
        alias: Option<String>,
        introduce: bool,
    ) -> Result<(), String> {
        let brace = kind == "struct" || (kind == "Record" && self.current == Token::Punct(b'{'));
        let close = Token::Punct(if brace { b'}' } else { b')' });
        self.expect(Token::Punct(if brace { b'{' } else { b'(' }))?;
        let mut marked = false;
        let mut leading_capture = false;
        // A leading colon followed by a comma or the matching closer is
        // an explicit Record marker in either delimiter. Otherwise it is
        // the first lexical capture item, not a distinct runtime value.
        if kind == "Record" && self.take(Token::Punct(b':'))? {
            if self.current == close {
                marked = true;
            } else if self.take(Token::Punct(b','))? {
                marked = true;
                if self.current == close {
                    return Err(if brace {
                        "E_LITERAL_KIND: empty marker uses {:}"
                    } else {
                        "E_LITERAL_KIND: empty marker uses (:)"
                    }
                    .into());
                }
            } else {
                leading_capture = true;
            }
        }
        let mut fields = std::collections::BTreeMap::new();
        if kind == "struct" && self.current == close {
            return Err("E_EMPTY_AGGREGATE: empty Struct not admitted".into());
        }
        while self.current != close {
            if fields.len() >= 64 {
                return Err("aggregate field budget exceeded".into());
            }
            let capture = kind == "Record"
                && (std::mem::take(&mut leading_capture) || self.take(Token::Punct(b':'))?);
            let key = if kind == "Tuple" {
                fields.len().to_string()
            } else {
                self.aggregate_name()?
            };
            if fields.contains_key(&key) {
                return Err("E_DUPLICATE_FIELD: duplicate field".into());
            }
            let bare = marked && (self.current == Token::Punct(b',') || self.current == close);
            if capture || bare {
                let value = self.record_const_field(&key)?;
                fields.insert(key, value);
                if !self.take(Token::Punct(b','))? {
                    break;
                }
                continue;
            }
            if kind == "Record" {
                // Only explicit Record wrappers enter this path. A contiguous
                // := is a field separator, not a standalone Pair value.
                if self.current == Token::Punct(b':') {
                    let pair = self.input.as_bytes().get(self.pos) == Some(&b'=');
                    self.next()?;
                    if pair {
                        self.expect(Token::Punct(b'='))?;
                    }
                } else {
                    self.expect(Token::Punct(b'='))?;
                }
            } else if kind == "struct" {
                self.expect(Token::Punct(b':'))?;
            }
            let value = if kind == "Record" {
                match self.current {
                    Token::Word(word) if !matches!(word, "true" | "false") => {
                        let value = self.record_const_field(word).map_err(
                            |_| "E_TYPE_INFER_AMBIGUOUS: initialized constexpr int required",
                        )?;
                        self.next()?;
                        value
                    }
                    _ => self.aggregate_literal_field()?,
                }
            } else {
                self.aggregate_literal_field()?
            };
            fields.insert(key, value);
            if !self.take(Token::Punct(b','))? {
                break;
            }
        }
        self.expect(close)?;
        self.expect(Token::Punct(b';'))?;
        let row = NamedAggregate { kind, fields };
        if let Some(alias) = alias {
            if introduce {
                self.named_aggregate_types.insert(alias, row.clone());
            } else {
                let expected = &self.named_aggregate_types[&alias];
                if expected.fields.len() != row.fields.len()
                    || row.fields.iter().any(|(key, (is_bool, _))| {
                        expected.fields.get(key).is_none_or(|(ty, _)| ty != is_bool)
                    })
                {
                    return Err("E_TYPE_MISMATCH: closed aggregate shape mismatch".into());
                }
            }
        }
        self.named_aggregate_locals.insert(name, row);
        Ok(())
    }

    fn named_aggregate_projection(&mut self, name: &str) -> Result<Expr, String> {
        let kind = self.named_aggregate_locals[name].kind;
        let key = if kind == "Tuple" {
            self.expect(Token::Punct(b'['))?;
            let Token::Number(raw) = self.current else {
                return Err("tuple projection requires a static nonnegative index".into());
            };
            let slot = integer_digits(raw)?
                .parse::<usize>()
                .map_err(|_| "invalid tuple index")?;
            self.next()?;
            self.expect(Token::Punct(b']'))?;
            slot.to_string()
        } else {
            self.expect(Token::Punct(b'.'))?;
            self.aggregate_name()?
        };
        let &(is_bool, value) = self.named_aggregate_locals[name]
            .fields
            .get(&key)
            .ok_or("E_NO_FIELD: unknown aggregate projection")?;
        if is_bool {
            return Err("bool projection cannot be used as int".into());
        }
        self.node(Expr::Literal(value))
    }

    fn atom(&mut self, depth: usize) -> Result<Expr, String> {
        if self.unsigned_scalar {
            if depth > MAX_DEPTH {
                return Err("expression depth budget exceeded".into());
            }
            if self.take(Token::Punct(b'+'))? {
                return self.atom(depth + 1);
            }
            if self.take(Token::Punct(b'('))? {
                let value = self.expr(0, depth + 1)?;
                self.expect(Token::Punct(b')'))?;
                return Ok(value);
            }
            return match self.current {
                Token::Number(n) => {
                    let value = integer_digits(n)?
                        .parse::<u64>()
                        .map_err(|_| "u64 literal out of range")?;
                    self.next()?;
                    self.node(Expr::Literal(value as i64))
                }
                Token::Word(name) => {
                    let index = self
                        .parameters
                        .iter()
                        .position(|p| p == name)
                        .ok_or("unsupported unsigned operand")?;
                    self.next()?;
                    self.node(Expr::Param(index))
                }
                _ => Err(
                    "unsigned scalar requires a literal, parameter or parenthesized expression"
                        .into(),
                ),
            };
        }
        let value = self.atom_base(depth)?;
        while self.current == Token::Punct(b':')
            && self.input.as_bytes().get(self.pos) == Some(&b':')
        {
            self.expect(Token::Punct(b':'))?;
            self.expect(Token::Punct(b':'))?;
            self.expect(Token::Punct(b'<'))?;
            self.checked_i64_cast_target()?;
            self.expect(Token::Punct(b'>'))?;
        }
        Ok(value)
    }

    // Restricted checked i64 expression projection. No owned Pair ABI is constructed.
    // Scan source tokens once per compilation, not once per projection.
    fn check_pair_scope(&mut self) -> Result<(), String> {
        if self.pair_scope_checked {
            return Ok(());
        }
        let mut scan = Parser::new(self.input)?;
        let mut previous = Token::End;
        while scan.current != Token::End {
            if scan.current == Token::Word("Pair") {
                if previous == Token::Punct(b'.')
                    || previous == Token::Punct(b':')
                    || !scan.next_significant_is(b'.')
                {
                    return Err("E_PAIR_SCOPE_UNSUPPORTED: competing Pair name".into());
                }
                scan.next()?;
                scan.expect(Token::Punct(b'.'))?;
                scan.expect(Token::Word("of"))?;
                previous = Token::Word("of");
                continue;
            }
            previous = scan.current;
            scan.next()?;
        }
        self.pair_scope_checked = true;
        Ok(())
    }

    fn check_entry_scope(&mut self) -> Result<(), String> {
        if self.entry_scope_checked {
            return Ok(());
        }
        let mut scan = Parser::new(self.input)?;
        let mut previous = Token::End;
        while scan.current != Token::End {
            if scan.current == Token::Word("Entry") {
                if previous == Token::Punct(b'.')
                    || previous == Token::Punct(b':')
                    || !scan.next_significant_is(b'.')
                {
                    return Err("E_ENTRY_SCOPE_UNSUPPORTED: competing Entry name".into());
                }
                scan.next()?;
                scan.expect(Token::Punct(b'.'))?;
                scan.expect(Token::Word("of"))?;
                previous = Token::Word("of");
                continue;
            }
            previous = scan.current;
            scan.next()?;
        }
        self.entry_scope_checked = true;
        Ok(())
    }

    // A restricted i64 projection: evaluate both operands in the caller's
    // frame, then select an already evaluated slot in an isolated frame.
    // No first-class Entry allocation or arbitrary-key ABI is admitted.
    fn entry_projection(&mut self, depth: usize) -> Result<Expr, String> {
        self.check_entry_scope()?;
        self.expect(Token::Word("Entry"))?;
        self.expect(Token::Punct(b'.'))?;
        self.expect(Token::Word("of"))?;
        if self.take(Token::Punct(b'<'))? {
            self.expect(Token::Word("int"))?;
            self.expect(Token::Punct(b','))?;
            self.expect(Token::Word("int"))?;
            self.expect(Token::Punct(b'>'))?;
        }
        self.expect(Token::Punct(b'('))?;
        let first = self.expr(0, depth + 1)?;
        self.expect(Token::Punct(b','))?;
        let second = self.expr(0, depth + 1)?;
        // Only proven i64 parameters and arithmetic are admitted. Do not
        // infer types for runtime locals, calls, booleans or arbitrary keys.
        let mut pending = vec![&first, &second];
        while let Some(expr) = pending.pop() {
            match expr {
                Expr::Literal(_) | Expr::Param(_) => {}
                Expr::Neg(inner) => pending.push(inner),
                Expr::Add(a, b) | Expr::Sub(a, b) | Expr::Mul(a, b) | Expr::Div(a, b) => {
                    pending.push(a);
                    pending.push(b);
                }
                _ => {
                    return Err("E_ENTRY_VALUE_UNSUPPORTED: checked i64 operands required".into());
                }
            }
        }
        self.expect(Token::Punct(b')'))?;
        if !self.take(Token::Punct(b'.'))? {
            return Err("E_ENTRY_ESCAPE_UNSUPPORTED: native owned Entry ABI unavailable".into());
        }
        let slot = if self.take(Token::Word("key"))? {
            0
        } else if self.take(Token::Word("value"))? {
            1
        } else {
            return Err("E_ENTRY_PROJECTION_UNSUPPORTED: expected key or value".into());
        };
        let body = self.node(Expr::Local(slot))?;
        self.node(Expr::ScopedCall(
            vec![first, second],
            vec![],
            Box::new(body),
        ))
    }

    fn pair_projection(&mut self, depth: usize) -> Result<Expr, String> {
        self.check_pair_scope()?;
        self.expect(Token::Word("Pair"))?;
        self.expect(Token::Punct(b'.'))?;
        self.expect(Token::Word("of"))?;
        if self.take(Token::Punct(b'<'))? {
            if self.take(Token::Word("string"))? {
                self.expect(Token::Punct(b','))?;
                self.expect(Token::Word("int"))?;
            } else {
                self.expect(Token::Word("int"))?;
                if self.current == Token::Punct(b',') {
                    return Err(
                        "E_PAIR_KEY_TYPE: Pair first generic argument must be string".into(),
                    );
                }
            }
            self.expect(Token::Punct(b'>'))?;
        }
        self.expect(Token::Punct(b'('))?;
        let Token::Quoted(raw) = self.current else {
            return Err("E_PAIR_KEY_TYPE: Pair requires a string key".into());
        };
        // The normal quoted-source scanner validates the token. Restrict
        // discarded keys to plain ASCII strings; no templates or escapes.
        let bytes = raw.as_bytes();
        if bytes.len() < 2 || !matches!(bytes[0], b'\'' | b'"') {
            return Err("E_PAIR_KEY_TYPE: Pair requires a string key".into());
        }
        if !bytes[1..bytes.len() - 1]
            .iter()
            .all(|c| (32..=126).contains(c) && *c != 92 && *c != 36)
        {
            return Err("E_PAIR_KEY_UNSUPPORTED: plain literal string required".into());
        }
        self.next()?;
        self.expect(Token::Punct(b','))?;
        let value = self.expr(0, depth + 1)?;
        // Stage-0 has no general type witness for locals or effects. Permit
        // only known i64 parameters, literals and checked arithmetic trees.
        // Iterative inspection is bounded by the parser's existing node cap.
        let mut pending = vec![&value];
        while let Some(expr) = pending.pop() {
            match expr {
                Expr::Literal(_) | Expr::Param(_) => {}
                Expr::Neg(inner) => pending.push(inner),
                Expr::Add(a, b) | Expr::Sub(a, b) | Expr::Mul(a, b) | Expr::Div(a, b) => {
                    pending.push(a);
                    pending.push(b);
                }
                _ => {
                    return Err("E_PAIR_VALUE_UNSUPPORTED: checked i64 expression required".into());
                }
            }
        }
        self.expect(Token::Punct(b')'))?;
        if !self.take(Token::Punct(b'.'))? {
            return Err("E_PAIR_ESCAPE_UNSUPPORTED: native owned Pair ABI unavailable".into());
        }
        if !self.take(Token::Word("second"))? {
            return Err(
                "E_PAIR_PROJECTION_UNSUPPORTED: only i64 second projection admitted".into(),
            );
        }
        Ok(value)
    }

    fn atom_base(&mut self, depth: usize) -> Result<Expr, String> {
        if depth > MAX_DEPTH {
            return Err("expression depth budget exceeded".into());
        }
        if !self.strict_fixed_arrays
            && !self.attached_scalar_values
            && matches!(self.current, Token::Word("if" | "ifnot" | "unless"))
        {
            let previous = std::mem::replace(&mut self.value_region, true);
            let result = self.value_chain(depth);
            self.value_region = previous;
            return result;
        }
        if self.take(Token::Punct(b'<'))? {
            self.checked_i64_cast_target()?;
            self.expect(Token::Punct(b'>'))?;
            return self.atom(depth + 1);
        }
        if self.take(Token::Punct(b'-'))? {
            if let Token::Number(n) = self.current {
                // Special-case the only negative literal outside positive i64.
                if integer_digits(n)? == "9223372036854775808" {
                    self.next()?;
                    return self.node(Expr::Literal(i64::MIN));
                }
            }
            let rhs = self.atom(depth + 1)?;
            return self.node(Expr::Neg(Box::new(rhs)));
        }
        if self.take(Token::Punct(b'+'))? {
            return self.atom(depth + 1);
        }
        if self.current == Token::Word("seq") && self.next_significant_is(b'(') {
            return Err("E_CALL_BACKEND_UNSUPPORTED: ordinary seq(...) call needs checked callable lowering; use seq! (...) for a sequence".into());
        }
        if self.take(Token::Word("seq!"))? {
            self.expect(Token::Punct(b'('))?;
            return self.sequence(depth + 1, b')', true);
        }
        if self.take(Token::Punct(b'('))? {
            if self.take(Token::Punct(b'>'))? {
                return self.sequence(depth + 1, b')', true);
            }
            let e = self.expr(0, depth + 1)?;
            self.expect(Token::Punct(b')'))?;
            return Ok(e);
        }
        match self.current {
            Token::Quoted(_) => Err(format!(
                "STRING_BACKEND_UNSUPPORTED: typed String IR and native template interpolation lowering required at byte {}", self.pos
            )),
            Token::Number(n) => {
                let value = integer_digits(n)?
                    .parse::<i64>()
                    .map_err(|_| "i64 literal out of range")?;
                self.next()?;
                self.node(Expr::Literal(value))
            }
            Token::Word("sync") => {
                if !self.next_significant_word_is("task") {
                    return Err("E_RESERVED: sync is reserved for inline task execution".into());
                }
                self.inline_task(depth + 1, false)
            }
            Token::Word("Pair") if self.next_significant_is(b'.') => self.pair_projection(depth),
            Token::Word("Entry") if self.next_significant_is(b'.') => self.entry_projection(depth),
            Token::Word("Integer") => {
                // Recognize only these typed signed-i64 intrinsics. Unknown Integer.* calls
                // must reject before emitting native code.
                self.next()?;
                self.expect(Token::Punct(b'.'))?;
                let operation = self.name()?;
                if !matches!(
                    operation.as_str(),
                    "bit_xor" | "bit_and" | "bit_or" | "rem" | "mod" | "div_trunc" | "pow"
                ) {
                    return Err(format!("unsupported Integer operation: {operation}"));
                }
                self.expect(Token::Punct(b'('))?;
                let lhs = self.expr(0, depth + 1)?;
                self.expect(Token::Punct(b','))?;
                let rhs = self.expr(0, depth + 1)?;
                self.expect(Token::Punct(b')'))?;
                let lhs = Box::new(lhs);
                let rhs = Box::new(rhs);
                self.node(match operation.as_str() {
                    "bit_xor" => Expr::BitXor(lhs, rhs),
                    "bit_and" => Expr::BitAnd(lhs, rhs),
                    "bit_or" => Expr::BitOr(lhs, rhs),
                    "rem" => Expr::NamedRem(lhs, rhs),
                    "mod" => Expr::NamedMod(lhs, rhs),
                    "div_trunc" => Expr::Div(lhs, rhs),
                    "pow" => Expr::NamedPow(lhs, rhs),
                    _ => unreachable!(),
                })
            }
            Token::Word("critical") | Token::Word("await") | Token::Word("suspends") => Err(
                "E_CRITICAL_UNSUPPORTED: stage-0 has no critical guard or suspension lowering"
                    .into(),
            ),
            Token::Word("rt") => {
                // Stage-0 has no SharedMutex<T>, shared allocation domain, or
                // synchronized guard lowering. Never reinterpret this as a
                // scalar alias (or claim LLVM/Java guarded-mutation parity).
                self.next()?;
                if self.take(Token::Word("mut"))? && self.current == Token::Word("share") {
                    return Err("native rt mut share requires verified SharedMutex<T> capability, guarded lowering and allocation-domain proof; refusing unsynchronized alias".into());
                }
                Err("rt ownership operation requires checked ownership lowering".into())
            }
            Token::Word("io") => {
                Err("actor-local io.* requires native actor IR/ABI, generation-fenced ActorContext and bounded async stream lowering; Cranelift stage-0 refuses to emit native code".into())
            }
            Token::Word("stdio") => {
                Err("process stdio is outside the Cranelift stage-0 scalar profile; no actor/process I/O alias is permitted".into())
            }
            Token::Word("print") => {
                Err("process print is outside the Cranelift stage-0 scalar profile; no implicit console fallback is permitted".into())
            }
            Token::Word(s) => {
                let token_end = self.pos;
                self.next()?;
                if self.current == Token::UnicodeNot {
                    return Err(format!("unexpected token at byte {}", self.pos - '¬'.len_utf8()));
                }
                if self.named_aggregate_locals.contains_key(s) {
                    return self.named_aggregate_projection(s);
                }
                let value = if let Some((_, constant, runtime_slot)) =
                    self.bindings.iter().find(|(name, _, _)| name == s)
                {
                    // Const references are already typed/folded, while val
                    // references retain a runtime SSA slot.
                    match constant {
                        Some(value) => Expr::Literal(*value),
                        None => Expr::Local(*runtime_slot),
                    }
                } else if let Some(index) = self.parameters.iter().position(|p| p == s) {
                    Expr::Param(index)
                } else {
                    // Capture only the original token of the unresolved lookup.
                    if let Some(start) = token_end.checked_sub(s.len())
                        && self.input.get(start..token_end) == Some(s)
                    {
                        self.portable_unresolved = Some((s, start));
                    }
                    // Lexically valid non-ASCII names are not unsupported ASCII keywords.
                    if !s.is_ascii() {
                        return Err(format!("E_UNBOUND_LOCAL: unbound identifier: {s}"));
                    }
                    return Err(format!("unbound or unsupported identifier: {s}"));
                };
                self.node(value)
            }
            _ => Err(format!("expected scalar expression at byte {}", self.pos)),
        }
    }
    fn expr(&mut self, min_bp: u8, depth: usize) -> Result<Expr, String> {
        if depth > MAX_DEPTH {
            return Err("expression depth budget exceeded".into());
        }
        let mut lhs = self.atom(depth + 1)?;
        loop {
            // Checked identity cast on the *proven i64* scalar subset only.
            // The stage-0 frontend has no runtime type tags: bool, string,
            // dynamic, nominal, Option/as? and owner-changing casts must
            // continue to reject before executable code is generated.
            // Bind more tightly than multiplication, without changing the
            // underlying i64 value or using an unchecked reinterpretation.
            if !self.unsigned_scalar && self.current == Token::Word("as") && min_bp <= 7 {
                self.next()?;
                self.checked_i64_cast_target()?;
                continue;
            }
            let (l_bp, r_bp, op) = match self.current {
                Token::Punct(b'+') => (4, 5, b'+'),
                Token::Punct(b'-') => (4, 5, b'-'),
                Token::Punct(b'*') => (6, 7, b'*'),
                Token::Punct(b'/') => (6, 7, b'/'),
                Token::Word("ashr") if !self.unsigned_scalar => (3, 4, b'>'),
                Token::IntegerXor
                    if !self.unsigned_scalar
                        && !self.strict_fixed_arrays
                        && !self.attached_scalar_values =>
                {
                    (1, 2, b'^')
                }
                // Ordinary signed scalar expressions only. Do not widen
                // specialized array, ownership, matcher or attached profiles.
                Token::Punct(op @ (b'&' | b'|'))
                    if !self.unsigned_scalar
                        && !self.strict_fixed_arrays
                        && !self.attached_scalar_values
                        && !self.attached_struct_target
                        && !self.closed_growing_array_profile
                        && !self.closed_option_profile
                        && !self.reusable_slot_profile
                        && !self.point_placement_profile
                        && !self.finite_matcher_profile =>
                {
                    if op == b'&' {
                        (2, 3, op)
                    } else {
                        (0, 1, op)
                    }
                }
                Token::Punct(b'^') => {
                    return Err(format!("invalid character at byte {}", self.pos - 1));
                }
                _ => break,
            };
            if l_bp < min_bp {
                break;
            }
            if op == b'/' && !self.unsigned_scalar {
                return Err(INT_DIVISION.into());
            }
            self.next()?;
            let rhs = self.expr(r_bp, depth + 1)?;
            lhs = self.node(match op {
                b'+' => Expr::Add(Box::new(lhs), Box::new(rhs)),
                b'-' => Expr::Sub(Box::new(lhs), Box::new(rhs)),
                b'*' => Expr::Mul(Box::new(lhs), Box::new(rhs)),
                b'/' => Expr::Div(Box::new(lhs), Box::new(rhs)),
                b'^' => Expr::BitXor(Box::new(lhs), Box::new(rhs)),
                b'&' => Expr::BitAnd(Box::new(lhs), Box::new(rhs)),
                b'|' => Expr::BitOr(Box::new(lhs), Box::new(rhs)),
                b'>' => {
                    if rhs != Expr::Literal(8) {
                        return Err("stage-0 only supports signed ashr 8 with literal count".into());
                    }
                    Expr::ShiftRight8(Box::new(lhs))
                }
                _ => unreachable!(),
            })?;
        }
        Ok(lhs)
    }
    // This deliberately small profile admits only closed i64 return tails.
    // A literal bool can select an i64 ternary; no bool/int coercion is
    // introduced and neither branch is parsed as an early-return statement.
    fn conditional_int_operand(&mut self, depth: usize) -> Result<Expr, String> {
        if depth > MAX_DEPTH {
            return Err("conditional ternary depth limit".into());
        }
        if matches!(self.current, Token::Word("true" | "false")) {
            let truth = self.current == Token::Word("true");
            self.next()?;
            self.expect(Token::Punct(b'?'))?;
            let yes = self.conditional_int_operand(depth + 1)?;
            self.expect(Token::Punct(b':'))?;
            let no = self.conditional_int_operand(depth + 1)?;
            let condition = self.node(Expr::Literal(i64::from(truth)))?;
            self.node(Expr::Choose(
                Box::new(condition),
                Box::new(yes),
                Box::new(no),
            ))
        } else {
            self.expr(0, depth + 1)
        }
    }

    fn conditional_selector(&mut self) -> Result<i64, String> {
        let negative = self.take(Token::Punct(b'-'))?;
        let Token::Number(raw) = self.current else {
            return Err("E_CONDITIONAL_SELECTOR: expected signed int literal".into());
        };
        let digits = integer_digits(raw)?;
        if digits.len() > 64 {
            return Err("E_CONDITIONAL_SELECTOR: literal limit".into());
        }
        let signed = if negative {
            format!("-{digits}")
        } else {
            digits
        };
        let value = signed
            .parse::<i64>()
            .map_err(|_| "E_CONDITIONAL_SELECTOR: i64 range")?;
        self.next()?;
        Ok(value)
    }

    fn approval_predicate(&mut self, selectors: &[i64]) -> Result<Expr, String> {
        self.literal_membership(selectors, 0)
    }

    fn literal_membership(&mut self, selectors: &[i64], slot: usize) -> Result<Expr, String> {
        if selectors.len() <= 1 {
            let (op, value) = if selectors.is_empty() {
                (1, 0)
            } else {
                (0, selectors[0])
            };
            let local = self.node(Expr::Local(slot))?;
            let literal = self.node(Expr::Literal(value))?;
            return self.node(Expr::Compare(op, Box::new(local), Box::new(literal)));
        }
        let mid = selectors.len() / 2;
        let lhs = self.literal_membership(&selectors[..mid], slot)?;
        let rhs = self.literal_membership(&selectors[mid..], slot)?;
        let yes = self.node(Expr::Literal(1))?;
        self.node(Expr::Choose(Box::new(lhs), Box::new(yes), Box::new(rhs)))
    }

    // Bounded root-tail scalar switch. No branch-local declarations, predicate
    // cases, writeback or fallthrough in this initial native profile.
    fn scalar_switch_tail(&mut self) -> Result<Expr, String> {
        let explicit_do = self.take(Token::Word("do"))?;
        self.expect(Token::Word("switch"))?;
        if self.local_initializers.len() >= MAX_LOCALS {
            return Err("E_SWITCH_LIMIT: subject slot budget".into());
        }
        let subject = self.expr(0, 0)?;
        validate_ast_depth(&subject)?;
        self.expect(Token::Word("over"))?;
        let braced = self.take(Token::Punct(b'{'))?;
        if !explicit_do && !braced {
            return Err("E_SWITCH_SYNTAX: use do switch or braces".into());
        }
        let end = if braced {
            Token::Punct(b'}')
        } else {
            Token::Word("end")
        };
        let slot = self.local_initializers.len();
        self.local_initializers.push(subject);
        let mut seen = std::collections::BTreeSet::new();
        let mut arms = Vec::new();
        while self.take(Token::Word("case"))? {
            if arms.len() >= 64 {
                return Err("E_SWITCH_LIMIT: arm budget".into());
            }
            let mut labels = Vec::new();
            loop {
                if labels.len() >= 64 || seen.len() >= 256 {
                    return Err("E_SWITCH_LIMIT: label budget".into());
                }
                let literal = self.conditional_selector()?;
                if !seen.insert(literal) {
                    return Err("E_SWITCH_DUPLICATE: duplicate integer label".into());
                }
                labels.push(literal);
                if !self.take(Token::Punct(b','))? {
                    break;
                }
            }
            self.expect(Token::Punct(b':'))?;
            self.expect(Token::Word("return"))?;
            let result = self.expr(0, 0)?;
            self.expect(Token::Punct(b';'))?;
            let test = self.literal_membership(&labels, slot)?;
            arms.push((test, result));
        }
        if arms.is_empty() {
            return Err("E_SWITCH_SYNTAX: at least one integer case required".into());
        }
        self.expect(Token::Word("default"))?;
        self.expect(Token::Punct(b':'))?;
        self.expect(Token::Word("return"))?;
        let mut result = self.expr(0, 0)?;
        self.expect(Token::Punct(b';'))?;
        self.expect(end)?;
        self.take(Token::Punct(b';'))?;
        for (test, value) in arms.into_iter().rev() {
            result = self.node(Expr::Choose(
                Box::new(test),
                Box::new(value),
                Box::new(result),
            ))?;
        }
        validate_ast_depth(&result)?;
        Ok(result)
    }

    fn conditional_tail(&mut self) -> Result<Expr, String> {
        // Only the existing typed scalar environment may cross the
        // isolated helper frame. Aggregate/owned/task writeback remains gated.
        if !self.named_aggregate_locals.is_empty() {
            return Err("E_CONDITIONAL_PROFILE: scalar captures required".into());
        }
        self.conditional_ternary = true;
        let parsed = self.conditional_tail_gate(0);
        self.conditional_ternary = false;
        parsed
    }

    fn conditional_tail_gate(&mut self, count: usize) -> Result<Expr, String> {
        let Token::ConditionalReturn(explicit) = self.current else {
            if !self.take(Token::Word("return"))? {
                self.expect(Token::Punct(b'^'))?;
            }
            let result = self.conditional_int_operand(0)?;
            self.expect(Token::Punct(b';'))?;
            return Ok(result);
        };
        if count >= 16 {
            return Err("E_CONDITIONAL_LIMIT: return tail limit".into());
        }
        self.next()?;
        let mut selectors = Vec::new();
        if explicit {
            let list = self.take(Token::Punct(b'['))?;
            loop {
                if selectors.len() >= 64 {
                    return Err("E_CONDITIONAL_LIMIT: selector limit".into());
                }
                let selector = self.conditional_selector()?;
                if selectors.contains(&selector) {
                    return Err("E_CONDITIONAL_SELECTOR: duplicate literal".into());
                }
                selectors.push(selector);
                if !list || self.take(Token::Punct(b']'))? {
                    break;
                }
                self.expect(Token::Punct(b','))?;
            }
        }
        let operand = self.conditional_int_operand(0)?;
        self.expect(Token::Punct(b';'))?;
        // Argument 0 is the evaluated operand. Other arguments are immutable
        // SSA reads of the newest visible lexical scalar versions. Reparse the
        // continuation in that isolated slot environment; never reuse outer
        // numeric slot indices in the inner frame. Scalar constants stay
        // compile-time bindings and do not consume capture slots.
        let mut args = vec![operand];
        let mut bindings = Vec::new();
        for (index, name) in self.parameters.clone().into_iter().enumerate() {
            if self.bindings.iter().any(|(bound, _, _)| bound == &name) {
                continue;
            }
            bindings.push((name, None, args.len()));
            args.push(self.node(Expr::Param(index))?);
        }
        for (name, constant, slot) in self.bindings.clone() {
            if constant.is_some() {
                bindings.push((name, constant, 0));
            } else {
                bindings.push((name, None, args.len()));
                args.push(self.node(Expr::Local(slot))?);
            }
        }
        if args.len() > 8 {
            return Err("E_CONDITIONAL_CAPTURE_LIMIT: seven scalar captures plus operand".into());
        }
        let old_params = std::mem::take(&mut self.parameters);
        let old_bindings = std::mem::replace(&mut self.bindings, bindings);
        let continuation = self.conditional_tail_gate(count + 1);
        self.parameters = old_params;
        self.bindings = old_bindings;
        let result = continuation?;
        let test = self.approval_predicate(&selectors)?;
        let approved = self.node(Expr::Local(0))?;
        let body = self.node(Expr::Choose(
            Box::new(test),
            Box::new(approved),
            Box::new(result),
        ))?;
        self.node(Expr::ScopedCall(args, vec![], Box::new(body)))
    }

    // Stage-0 can export only the compiled scalar main. No package linker or
    // nominal descriptors are available, and exports convey no guest authority.
    fn file_export(&mut self) -> Result<(), String> {
        self.expect(Token::Word("export"))?;
        self.expect(Token::Word("pub"))?;
        if self.take(Token::Punct(b'['))? {
            if self.current != Token::Word("pkg") {
                return Err(format!("unexpected token at byte {}", self.pos));
            }
            self.next()?;
            self.expect(Token::Punct(b']'))?;
            return Err(
                "EXPORT_PACKAGE_LINKER_UNSUPPORTED: package-private native entrypoint".into(),
            );
        }
        if self.take(Token::Word("class"))? {
            return Err("EXPORT_KIND_UNSUPPORTED: nominal class descriptors not lowered".into());
        }
        self.take(Token::Word("fnc"))?;
        if self.current != Token::Word("main") {
            return Err(format!("unexpected token at byte {}", self.pos));
        }
        self.next()?;
        self.expect(Token::Punct(b';'))?;
        Ok(())
    }
    // Separate bounded quantity profile; every admitted quantity is typed
    // before erasure into the existing checked scalar IR.
    // Diagnose a missing initializer without admitting any new value type.
    // A bounded lookahead never consumes the authoritative parser's tokens.
    fn missing_primitive_initializer(&self) -> bool {
        let qualified = matches!(self.current, Token::Word("let" | "val" | "const"));
        let primitive = |token| matches!(token, Token::Word("int" | "bool" | "string" | "String"));
        if !qualified && !primitive(self.current) {
            return false;
        }
        let Ok(mut scan) = Parser::new(&self.input[self.pos..]) else {
            return false;
        };
        if self.current == Token::Word("const")
            && scan.current == Token::Word("mut")
            && scan.next().is_err()
        {
            return false;
        }
        let first = if qualified {
            let first = scan.current;
            if scan.next().is_err() {
                return false;
            }
            first
        } else {
            self.current
        };
        if primitive(first) && matches!(scan.current, Token::Word(_)) {
            return scan.next().is_ok() && scan.current == Token::Punct(b';');
        }
        qualified
            && matches!(first, Token::Word(_))
            && (scan.current == Token::Punct(b';')
                || (matches!(scan.current, Token::Punct(b':') | Token::Word("as"))
                    && scan.next().is_ok()
                    && primitive(scan.current)
                    && scan.next().is_ok()
                    && scan.current == Token::Punct(b';')))
    }

    // Complete isolated grammar: only compile-time i64 descriptors and one
    // synchronous scalar entry with a root return match. Never relax the
    // ordinary lexer's match/ownership gate for other programs.
    fn finite_matcher_program(mut self) -> Result<Program, String> {
        self.finite_matcher_profile = true;
        let mut constants: std::collections::BTreeMap<String, Vec<Vec<i64>>> = Default::default();
        let mut arrays = std::collections::BTreeSet::new();
        while self.take(Token::Word("const"))? {
            self.expect(Token::Word("Pattern"))?;
            let array = self.take(Token::Punct(b'['))?;
            if array {
                self.expect(Token::Punct(b']'))?;
            }
            let name = self.name()?;
            if constants.len() >= 128
                || constants.contains_key(&name)
                || is_java_v1_reserved_parameter_name(&name)
                || matches!(
                    name.as_str(),
                    "_" | "Pattern" | "main" | "on" | "eq" | "when"
                )
            {
                return Err("E_PATTERN_NAME: duplicate, reserved or excessive descriptor".into());
            }
            self.expect(Token::Punct(b'='))?;
            if array {
                self.expect(Token::Punct(b'['))?;
            }
            let mut entries = Vec::new();
            loop {
                if entries.len() >= 64 {
                    return Err("E_PATTERN_LIMIT: Pattern array exceeds 64".into());
                }
                let mut values = Vec::new();
                if self.take(Token::Word("on"))? {
                    values.push(self.conditional_selector()?);
                } else {
                    self.expect(Token::Word("match"))?;
                    self.expect(Token::Punct(b'|'))?;
                    let parameter = self.name()?;
                    if parameter == name
                        || constants.contains_key(&parameter)
                        || is_java_v1_reserved_parameter_name(&parameter)
                        || matches!(parameter.as_str(), "_" | "Pattern" | "on" | "eq" | "when")
                    {
                        return Err("E_PATTERN_NAME: reserved or shadowed matcher parameter".into());
                    }
                    self.expect(Token::Punct(b'|'))?;
                    self.expect(Token::Word("->"))?;
                    loop {
                        if values.len() >= 64 {
                            return Err("E_PATTERN_LIMIT: matcher alternatives exceed 64".into());
                        }
                        if self.current != Token::Word(&parameter) {
                            return Err(
                                "E_PATTERN_NAME: matcher must compare its own subject".into()
                            );
                        }
                        self.next()?;
                        if !self.take(Token::Word("eq"))? {
                            if self.current != Token::Punct(b'=')
                                || self.input.as_bytes().get(self.pos) != Some(&b'=')
                            {
                                return Err(
                                    "E_PATTERN_TYPE: matcher requires exact integer equality"
                                        .into(),
                                );
                            }
                            self.next()?;
                            self.expect(Token::Punct(b'='))?;
                        }
                        let value = self
                            .conditional_selector()
                            .map_err(|_| "E_PATTERN_TYPE: matcher requires signed i64 literal")?;
                        if values.contains(&value) {
                            return Err("E_PATTERN_DUPLICATE: duplicate matcher alternative".into());
                        }
                        values.push(value);
                        if self.current != Token::Punct(b'|') {
                            break;
                        }
                        if self.input.as_bytes().get(self.pos) != Some(&b'|') {
                            return Err("E_PATTERN_SYNTAX: matcher requires contiguous ||".into());
                        }
                        self.next()?;
                        self.expect(Token::Punct(b'|'))?;
                    }
                }
                entries.push(values);
                if !array || !self.take(Token::Punct(b','))? {
                    break;
                }
            }
            if array {
                self.expect(Token::Punct(b']'))?;
                arrays.insert(name.clone());
            }
            self.expect(Token::Punct(b';'))?;
            constants.insert(name, entries);
        }
        self.expect(Token::Word("pub"))?;
        self.expect(Token::Word("fnc"))?;
        self.expect(Token::Word("main"))?;
        self.expect(Token::Punct(b'('))?;
        if !self.take(Token::Punct(b')'))? {
            self.expect(Token::Word("int"))?;
            let name = self.name()?;
            if constants.contains_key(&name)
                || is_java_v1_reserved_parameter_name(&name)
                || name == "_"
                || name == "Pattern"
            {
                return Err("E_PATTERN_NAME: parameter shadows descriptor or reserved name".into());
            }
            self.parameters.push(name);
            self.expect(Token::Punct(b')'))?;
        }
        self.expect(Token::Punct(b':'))?;
        self.expect(Token::Word("int"))?;
        self.expect(Token::Punct(b'{'))?;
        self.expect(Token::Word("return"))?;
        self.expect(Token::Word("match"))?;
        self.expect(Token::Punct(b'<'))?;
        self.expect(Token::Word("int"))?;
        self.expect(Token::Punct(b'>'))?;
        let subject = self.expr(0, 0)?;
        validate_ast_depth(&subject)?;
        self.expect(Token::Word("over"))?;
        self.local_initializers.push(subject);
        let mut arms = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        let result = loop {
            if self.take(Token::Word("_"))? {
                self.expect(Token::Word("->"))?;
                let result = self.expr(0, 0)?;
                self.take(Token::Punct(b';'))?;
                self.expect(Token::Word("end"))?;
                break result;
            }
            if arms.len() >= 64 {
                return Err("E_PATTERN_LIMIT: arm budget".into());
            }
            let values = if self.take(Token::Word("on"))? {
                vec![self.conditional_selector()?]
            } else {
                let name = self.name()?;
                let entries = constants
                    .get(&name)
                    .ok_or("E_PATTERN_NAME: unknown descriptor")?;
                let index = if arrays.contains(&name) {
                    self.expect(Token::Punct(b'['))?;
                    let n = self.conditional_selector()?;
                    self.expect(Token::Punct(b']'))?;
                    usize::try_from(n).map_err(|_| "E_PATTERN_INDEX: index out of range")?
                } else {
                    0
                };
                entries
                    .get(index)
                    .ok_or("E_PATTERN_INDEX: index out of range")?
                    .clone()
            };
            for &value in &values {
                if !seen.insert(value) {
                    return Err("E_PATTERN_DUPLICATE: overlapping matcher arm".into());
                }
                if seen.len() > 256 {
                    return Err("E_PATTERN_LIMIT: expanded arm budget".into());
                }
            }
            self.expect(Token::Word("->"))?;
            let value = self.expr(0, 0)?;
            let test = self.literal_membership(&values, 0)?;
            arms.push((test, value));
            if !self.take(Token::Punct(b','))? {
                self.expect(Token::Punct(b';'))?;
            }
        };
        if arms.is_empty() {
            return Err("E_PATTERN_SYNTAX: matcher requires a non-fallback arm".into());
        }
        self.expect(Token::Punct(b';'))?;
        self.expect(Token::Punct(b'}'))?;
        if self.current != Token::End {
            return Err("E_PATTERN_SYNTAX: trailing source".into());
        }
        let mut result = result;
        for (test, value) in arms.into_iter().rev() {
            result = self.node(Expr::Choose(
                Box::new(test),
                Box::new(value),
                Box::new(result),
            ))?;
        }
        validate_ast_depth(&result)?;
        Ok(Program {
            parameters: self.parameters,
            locals: self.local_initializers,
            result,
            trace_steps: Vec::new(),
        })
    }

    // The ordinary native i64 entry admits this explicitly typed Boolean
    // subgrammar without exposing its canonical bits through scalar bindings.
    // Existing strict quantity verification and integer grammar are unchanged.
    fn ordinary_bool_body_ahead(&self) -> bool {
        if self.current == Token::Word("if") {
            return true;
        }
        if matches!(self.current, Token::Word("val" | "const"))
            && self.next_significant_word_is("bool")
        {
            return true;
        }
        // Only parenthesized Boolean returns select the new ternary grammar.
        // The existing literal conditional-return profile remains authoritative.
        if self.current != Token::Word("return") || !self.next_significant_is(b'(') {
            return false;
        }
        let Ok(mut scan) = Parser::new(&self.input[self.pos..]) else {
            return false;
        };
        scan.ordinary_bool_profile = true;
        for _ in 0..MAX_DEPTH {
            if scan.current != Token::Punct(b'(') {
                return matches!(
                    scan.current,
                    Token::Word("true" | "false") | Token::UnicodeNot
                );
            }
            if scan.next().is_err() {
                return false;
            }
        }
        false
    }

    fn ordinary_bool_pair(&mut self, ch: u8) -> Result<bool, String> {
        if self.current != Token::Punct(ch) || self.input.as_bytes().get(self.pos) != Some(&ch) {
            return Ok(false);
        }
        self.next()?;
        self.expect(Token::Punct(ch))?;
        Ok(true)
    }

    fn ordinary_bool_expr(
        &mut self,
        locals: &std::collections::BTreeMap<String, usize>,
        depth: usize,
    ) -> Result<Expr, String> {
        if depth > MAX_DEPTH {
            return Err("Boolean expression depth budget exceeded".into());
        }
        let mut lhs = self.ordinary_bool_and(locals, depth + 1)?;
        while self.ordinary_bool_pair(b'|')? {
            let rhs = self.ordinary_bool_and(locals, depth + 1)?;
            let one = self.node(Expr::Literal(1))?;
            lhs = self.node(Expr::Choose(Box::new(lhs), Box::new(one), Box::new(rhs)))?;
        }
        if self.current == Token::UnicodeNot {
            return Err(format!(
                "unexpected token at byte {}",
                self.pos - '¬'.len_utf8()
            ));
        }
        Ok(lhs)
    }

    fn ordinary_bool_and(
        &mut self,
        locals: &std::collections::BTreeMap<String, usize>,
        depth: usize,
    ) -> Result<Expr, String> {
        let mut lhs = self.ordinary_bool_unary(locals, depth + 1)?;
        while self.ordinary_bool_pair(b'&')? {
            let rhs = self.ordinary_bool_unary(locals, depth + 1)?;
            let zero = self.node(Expr::Literal(0))?;
            lhs = self.node(Expr::Choose(Box::new(lhs), Box::new(rhs), Box::new(zero)))?;
        }
        Ok(lhs)
    }

    fn ordinary_bool_unary(
        &mut self,
        locals: &std::collections::BTreeMap<String, usize>,
        depth: usize,
    ) -> Result<Expr, String> {
        if depth > MAX_DEPTH {
            return Err("Boolean expression depth budget exceeded".into());
        }
        if self.take(Token::UnicodeNot)? {
            let value = self.ordinary_bool_unary(locals, depth + 1)?;
            let zero = self.node(Expr::Literal(0))?;
            let one = self.node(Expr::Literal(1))?;
            return self.node(Expr::Choose(Box::new(value), Box::new(zero), Box::new(one)));
        }
        if self.take(Token::Punct(b'('))? {
            let value = self.ordinary_bool_expr(locals, depth + 1)?;
            self.expect(Token::Punct(b')'))?;
            return Ok(value);
        }
        if matches!(self.current, Token::Word("true" | "false")) {
            let value = i64::from(self.current == Token::Word("true"));
            self.next()?;
            return self.node(Expr::Literal(value));
        }
        let slot = match self.current {
            Token::Word(name) => locals.get(name).copied(),
            _ => None,
        };
        if let Some(slot) = slot {
            self.next()?;
            return self.node(Expr::Local(slot));
        }
        Err(format!(
            "expected typed bool expression at byte {}",
            self.pos
        ))
    }

    // Distinguish the existing braced scalar guard fixture profile from
    // the ordinary Boolean then/else/fi profile without changing lexer state.
    fn braced_scalar_guard_ahead(&self) -> bool {
        if self.current != Token::Word("if") || self.unsigned_scalar {
            return false;
        }
        let Ok(mut scan) = Parser::new(&self.input[self.pos..]) else {
            return false;
        };
        for _ in 0..MAX_NODES {
            match scan.current {
                Token::Punct(b'{') => return true,
                Token::Word("then") | Token::Punct(b';' | b'}') | Token::End => return false,
                _ => {}
            }
            if scan.next().is_err() {
                return false;
            }
        }
        false
    }

    // Closed signed scalar profile: a bounded chain of ordered comparisons,
    // each guarding one returning branch, followed by a mandatory return.
    // No truthiness, Boolean coercion, mutation or fallback after rejection.
    fn braced_scalar_guard_body(&mut self) -> Result<Expr, String> {
        let mut guards = Vec::new();
        while self.take(Token::Word("if"))? {
            if guards.len() == 16 {
                return Err("E_SCALAR_GUARD_LIMIT: at most 16 guards".into());
            }
            let left = self.expr(0, 0)?;
            let op = match self.current {
                Token::Punct(b'<') => 2,
                Token::Punct(b'>') => 4,
                _ => return Err("E_SCALAR_GUARD: expected ordered int comparison".into()),
            };
            let inclusive = self.input.as_bytes().get(self.pos) == Some(&b'=');
            self.next()?;
            if inclusive {
                self.expect(Token::Punct(b'='))?;
            }
            let right = self.expr(0, 0)?;
            let condition = self.node(Expr::Compare(
                op + u8::from(inclusive),
                Box::new(left),
                Box::new(right),
            ))?;
            self.expect(Token::Punct(b'{'))?;
            self.expect(Token::Word("return"))?;
            let yes = self.expr(0, 0)?;
            self.expect(Token::Punct(b';'))?;
            self.expect(Token::Punct(b'}'))?;
            guards.push((condition, yes));
        }
        self.expect(Token::Word("return"))?;
        let mut result = self.expr(0, 0)?;
        self.expect(Token::Punct(b';'))?;
        for (condition, yes) in guards.into_iter().rev() {
            result = self.node(Expr::Choose(
                Box::new(condition),
                Box::new(yes),
                Box::new(result),
            ))?;
        }
        Ok(result)
    }

    fn ordinary_bool_body(&mut self) -> Result<Expr, String> {
        if self.braced_scalar_guard_ahead() {
            return self.braced_scalar_guard_body();
        }
        self.ordinary_bool_profile = true;
        let mut locals = std::collections::BTreeMap::new();
        while matches!(self.current, Token::Word("val" | "const")) {
            self.next()?;
            self.expect(Token::Word("bool"))?;
            let name = self.name()?;
            if is_java_v1_reserved_parameter_name(&name)
                || matches!(name.as_str(), "true" | "false" | "bool" | "int" | "main")
                || self.parameters.contains(&name)
                || locals.contains_key(&name)
                || locals.len() >= MAX_LOCALS
            {
                return Err("invalid or duplicate Boolean local".into());
            }
            self.expect(Token::Punct(b'='))?;
            let value = self.ordinary_bool_expr(&locals, 0)?;
            self.expect(Token::Punct(b';'))?;
            validate_ast_depth(&value)?;
            let slot = self.local_initializers.len();
            self.local_initializers.push(value);
            locals.insert(name, slot);
        }
        let result = if self.take(Token::Word("if"))? {
            let mut arms = Vec::new();
            let mut marker = "then";
            loop {
                if arms.len() >= 127 {
                    return Err("E_VALUE_ARM: too many branches".into());
                }
                let condition = match self.current {
                    Token::Word("true" | "false") | Token::UnicodeNot | Token::Punct(b'(') => {
                        self.ordinary_bool_expr(&locals, 0)?
                    }
                    Token::Word(key) if locals.contains_key(key) => {
                        self.ordinary_bool_expr(&locals, 0)?
                    }
                    _ => {
                        let lhs = self.expr(0, 0)?;
                        self.scalar_comparison(lhs, 0)?
                    }
                };
                if arms.is_empty() && self.current == Token::Word("do") {
                    marker = "do";
                }
                self.expect(Token::Word(marker))?;
                self.expect(Token::Word("return"))?;
                let yes = self.expr(0, 0)?;
                self.expect(Token::Punct(b';'))?;
                arms.push((condition, yes));
                if !self.take(Token::Word("elif"))? {
                    break;
                }
            }
            self.expect(Token::Word("else"))?;
            if marker == "do" && !self.newline_before_current {
                self.take(Token::Word("do"))?;
            }
            self.expect(Token::Word("return"))?;
            let mut tail = self.expr(0, 0)?;
            self.expect(Token::Punct(b';'))?;
            self.expect(Token::Word("fi"))?;
            for (test, yes) in arms.into_iter().rev() {
                tail = self.node(Expr::Choose(Box::new(test), Box::new(yes), Box::new(tail)))?;
            }
            tail
        } else {
            self.expect(Token::Word("return"))?;
            let condition = self.ordinary_bool_expr(&locals, 0)?;
            self.expect(Token::Punct(b'?'))?;
            let yes = self.expr(0, 0)?;
            self.expect(Token::Punct(b':'))?;
            let no = self.expr(0, 0)?;
            self.expect(Token::Punct(b';'))?;
            self.node(Expr::Choose(
                Box::new(condition),
                Box::new(yes),
                Box::new(no),
            ))?
        };
        self.ordinary_bool_profile = false;
        Ok(result)
    }

    // Only a fresh local with one read and no observable identity can be
    // replaced by its scalar. Never admit an arbitrary receiver body.
    fn grouped_getter(mut self, value: bool) -> Result<Program, String> {
        use Token::{End, Number, Punct, Word};
        fn member(p: &mut Parser<'_>) -> Result<String, String> {
            let id = p.name()?;
            if is_java_v1_reserved_parameter_name(&id)
                || matches!(
                    id.as_str(),
                    "impl" | "mtd" | "constructor" | "init" | "_" | "main"
                )
            {
                return Err("E_IMPL_NAME: reserved member".into());
            }
            Ok(id)
        }
        fn scalar(p: &mut Parser<'_>) -> Result<i64, String> {
            let Number(raw) = p.current else {
                return Err("expected integer".into());
            };
            let n = integer_digits(raw)?
                .parse::<i64>()
                .map_err(|_| "integer overflow")?;
            p.next()?;
            Ok(n)
        }
        self.next()?;
        self.require_impl_token(Word(if value { "struct" } else { "class" }))?;
        let owner = self.name()?;
        if !owner.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
            || matches!(
                owner.as_str(),
                "String" | "Int" | "Bool" | "ActorRef" | "Array" | "Option" | "Result"
            )
        {
            return Err("E_IMPL_OWNER: expected local nominal owner".into());
        }
        let mut field = String::new();
        if value {
            self.require_impl_token(Word("as"))?;
            self.require_impl_token(Word("pub"))?;
            field = member(&mut self)?;
            self.require_impl_token(Punct(b':'))?;
            self.require_impl_token(Word("int"))?;
            self.require_impl_token(Punct(b';'))?;
            self.require_impl_token(Word("end"))?;
        } else {
            self.require_impl_token(Punct(b';'))?;
        }
        for t in [
            Word("impl"),
            Word(&owner),
            Word("as"),
            Word("pub"),
            Word("mtd"),
        ] {
            self.require_impl_token(t)?;
        }
        let method = member(&mut self)?;
        if method == field {
            return Err("duplicate member".into());
        }
        for t in [
            Punct(b'('),
            Punct(b')'),
            Punct(b':'),
            Word("int"),
            Punct(b'{'),
            Word("return"),
        ] {
            self.require_impl_token(t)?;
        }
        let mut result = 0;
        if value {
            self.require_impl_token(Word("self"))?;
            self.require_impl_token(Punct(b'.'))?;
            self.require_impl_token(Word(&field))?;
        } else {
            result = scalar(&mut self)?;
        }
        for t in [
            Punct(b';'),
            Punct(b'}'),
            Word("end"),
            Word("pub"),
            Word("fnc"),
            Word("main"),
            Punct(b'('),
            Punct(b')'),
            Punct(b':'),
            Word("int"),
            Punct(b'{'),
            Word("val"),
        ] {
            self.require_impl_token(t)?;
        }
        let local = member(&mut self)?;
        if self.current != Punct(b'=') {
            return Err("expected grouped initializer".into());
        }
        self.advance_token(!value)?;
        if value {
            self.require_impl_token(Word(&owner))?;
            self.require_impl_token(Punct(b'{'))?;
            self.require_impl_token(Word(&field))?;
            self.require_impl_token(Punct(b':'))?;
            result = scalar(&mut self)?;
            self.require_impl_token(Punct(b'}'))?;
        } else {
            self.require_impl_token(Word("new"))?;
            self.require_impl_token(Word(&owner))?;
            self.require_impl_token(Punct(b'('))?;
            self.require_impl_token(Punct(b')'))?;
        }
        for t in [
            Punct(b';'),
            Word("return"),
            Word(&local),
            Punct(b'.'),
            Word(&method),
            Punct(b'('),
            Punct(b')'),
            Punct(b';'),
            Punct(b'}'),
        ] {
            self.require_impl_token(t)?;
        }
        if self.current != End {
            return Err("trailing impl declarations".into());
        }
        Parser::new(&format!("pub fnc main(): int {{ return {result}; }}"))?.program()
    }

    fn require_impl_token(&mut self, token: Token<'_>) -> Result<(), String> {
        if self.current != token {
            return Err(format!("unexpected impl token at byte {}", self.pos));
        }
        self.next()
    }

    fn program(mut self) -> Result<Program, String> {
        if self.current == Token::Word("type")
            || (self.current == Token::Word("define")
                && (self.next_significant_word_is("dimension")
                    || self.next_significant_word_is("unit")))
        {
            return quantity_scalar::parse_mode(self, false);
        }
        // File-scoped namespace is metadata only. Stage-0 still requires one
        // scalar main, and no implicit cross-file or nominal type resolution.
        let has_namespace = self.take(Token::Word("use"))?;
        if has_namespace {
            self.expect(Token::Word("namespace"))?;
            let _ = self.name()?;
            self.expect(Token::Punct(b';'))?;
        }
        // Diagnose a repeated header before the generic "expected fnc"
        // branch consumes the invalid token and loses its exact reason.
        if self.current == Token::Word("use") || self.current == Token::Word("namespace") {
            return Err((if has_namespace {
                "CRANELIFT_NAMESPACE_DUPLICATE: duplicate file-level namespace"
            } else {
                "CRANELIFT_NAMESPACE_HEADER_ORDER: namespace must be declared before functions"
            })
            .into());
        }
        let mut export_count = 0usize;
        while self.current == Token::Word("export") {
            if export_count >= 128 {
                return Err("EXPORT_SOURCE_LIMIT: too many directives".into());
            }
            self.file_export()?;
            export_count += 1;
        }
        let mut seen_define = false;
        let mut seen_pub = false;
        loop {
            if self.take(Token::Word("define"))? {
                if seen_define {
                    return Err("duplicate define modifier".into());
                }
                seen_define = true;
            } else if self.take(Token::Word("pub"))? {
                if seen_pub {
                    return Err("duplicate pub modifier".into());
                }
                seen_pub = true;
            } else {
                break;
            }
        }
        // Stage-0 has no nominal type descriptors, sealed-state loans,
        // actor identity or supervisor CONTROL lane. A declaration must never
        // be reinterpreted as a scalar main() function.
        // Complete aliases require a real type graph and checked binding
        // resolution. Never present an unsupported alias as scalar lowering.
        // Bare quantity type syntax has its own earlier authenticated path.
        if (seen_define && self.current == Token::Word("type"))
            || (matches!(self.current, Token::Word("declare" | "denote"))
                && self.next_significant_word_is("type"))
        {
            return Err("E_SCALAR_ALIAS_UNSUPPORTED: complete scalar aliases require checked type graph resolution".into());
        }
        let unsupported_kind = match self.current {
            Token::Word("state") => Some("state container"),
            Token::Word(
                kind @ ("actor" | "supervisor" | "singleton" | "grain" | "model" | "enum" | "class"
                | "struct" | "record" | "interface" | "trait" | "contract" | "protocol"
                | "service"),
            ) => Some(kind),
            _ => None,
        };
        if let Some(kind) = unsupported_kind {
            // Preserve the generic declaration-denial category for existing
            // clients, but make the unsupported protocol runtime explicit.
            if kind == "protocol" {
                return Err(unary_session::denial(&mut self));
            }
            if kind == "singleton" {
                return Err("DECL_KIND_UNSUPPORTED: ORES-SINGLETON-UNSUPPORTED: singleton requires compiler-resolved application-domain identity, once-only immutable publication and guarded unique-owner RW lowering; scalar Cranelift cannot provide it".into());
            }
            return Err(format!(
                "DECL_KIND_UNSUPPORTED: {kind} requires nominal/ownership lowering; Cranelift stage-0 supports only scalar fnc main"
            ));
        }
        if matches!(self.current, Token::Word("pattern") | Token::Word("match")) {
            return Err("native type-only ADT pattern lowering unsupported".into());
        }
        if self.current == Token::Word("virtual") {
            return Err("state containers and actor declarations require typed ownership, actor memory and lifecycle lowering; unsupported in scalar Cranelift".into());
        }
        // Stage-0 only compiles synchronous scalar main. These precise
        // modifier checks reject unsupported concurrency before native JIT
        // emission; an arbitrary parser error must not prove effect parity.
        if self.take(Token::Word("critical"))? {
            if self.current == Token::Word("suspends") {
                return Err("E_CALLABLE_MODIFIERS: critical suspends fnc is forbidden".into());
            }
            return Err(
                "E_CRITICAL_UNSUPPORTED: stage-0 lacks owned critical guard lowering".into(),
            );
        }
        if self.take(Token::Word("suspends"))? {
            if self.current == Token::Word("critical") {
                return Err("E_CALLABLE_MODIFIERS: suspends critical fnc is forbidden".into());
            }
            if self.current == Token::Word("suspends") {
                return Err("E_CALLABLE_MODIFIERS: async, susp and suspends are one modifier; write it once".into());
            }
            return Err(
                "E_SUSPENDS_UNSUPPORTED: stage-0 lacks continuation and effect lowering".into(),
            );
        }
        if self.current == Token::Word("suspend") {
            return Err("E_SUSPENDS_UNSUPPORTED: suspends requires continuation lowering".into());
        }
        // The Cranelift stage-0 JIT has no actor heap, mailbox,
        // supervisor/control lane, nominal superclass layout or trait
        // witness dispatch. Recognize actor prefixes explicitly rather
        // than accidentally accepting them as scalar declarations or
        // returning an unrelated "expected fnc" syntax diagnostic.
        if matches!(
            self.current,
            Token::Word("actor")
                | Token::Word("isoactor")
                | Token::Word("shared")
                | Token::Word("untrusted")
                | Token::Word("serial")
                | Token::Word("http")
                | Token::Word("tcp")
                | Token::Word("websocket")
                | Token::Word("unary")
                | Token::Word("stream")
                | Token::Word("abstract")
                | Token::Word("transform")
                | Token::Word("pipe")
        ) {
            return Err(
                "Cranelift source actor hierarchy, traits and mailbox runtime unsupported".into(),
            );
        }
        // Stage-0 is a scalar JIT, not a WebSocket/LiveView runtime.
        // Never silently reinterpret a typed transport actor declaration
        // as a scalar entrypoint or claim machine-code networking parity.
        if matches!(self.current, Token::Word("liveview" | "ws")) {
            return Err(concat!(
                "WebSocket/HTTP/LiveView actors require verified transport, ",
                "capability, ownership and async lowering; scalar Cranelift ",
                "backend does not support network actor execution"
            )
            .into());
        }
        if self.current == Token::Word("isolated") {
            return Err("actor runtime is unsupported by the Cranelift scalar profile".into());
        }
        if self.current == Token::Word("await") {
            return Err("E_SUSPENDS_UNSUPPORTED: await requires continuation lowering".into());
        }
        let marked = self.take(Token::Word("fnc"))? || self.take(Token::Word("routine"))?;
        let wrapped = self.take(Token::Punct(b'<'))?;
        let prefix = wrapped || self.current == Token::Word("int");
        if prefix {
            self.expect(Token::Word("int"))?;
            if wrapped {
                self.expect(Token::Punct(b'>'))?;
            }
            let separator = self.take(Token::Word("<-"))? || self.take(Token::Word("•"))?;
            if !wrapped && !separator {
                return Err("E_RETURN_ANNOTATION: bare scalar prefix requires <- or •".into());
            }
        } else if !marked {
            // Preserve the existing authoritative collection/profile denial dispatch.
            return Err(format!("unexpected token at byte {}", self.pos));
        }
        if matches!(self.current, Token::Word("actor") | Token::Word("isoactor")) {
            return Err(
                "Cranelift source actor hierarchy, traits and mailbox runtime unsupported".into(),
            );
        }

        self.expect(Token::Word("main"))?;
        self.expect(Token::Punct(b'('))?;
        let mut rebindable = std::collections::BTreeSet::new();
        if !self.take(Token::Punct(b')'))? {
            loop {
                let rebind = matches!(self.current, Token::Word("set" | "rebind"))
                    && !self.next_significant_is(b':');
                if rebind {
                    self.next()?;
                    if matches!(self.current, Token::Word("set" | "rebind"))
                        && !self.next_significant_is(b':')
                    {
                        return Err("E_SYNTAX: duplicate rebind marker".into());
                    }
                }
                let type_first = self.take(Token::Word("int"))?;
                let name = self.name()?;
                if name == "sync" {
                    return Err("E_RESERVED: sync is not a legal parameter".into());
                }
                if is_java_v1_reserved_parameter_name(&name)
                    || matches!(
                        name.as_str(),
                        "Integer"
                            | "int"
                            | "return"
                            | "pub"
                            | "define"
                            | "fnc"
                            | "rt"
                            | "async"
                            | "await"
                            | "actor"
                            | "supervisor"
                            | "isoactor"
                            | "panic"
                            | "raise"
                            | "throw"
                            | "recover"
                            | "defer"
                            | "spawn"
                            | "select"
                            | "match"
                            | "switch"
                            | "suspend"
                            | "let"
                            | "val"
                            | "const"
                            | "final"
                            | "share"
                            | "borrow"
                            | "take"
                            | "copy"
                            | "gpu"
                            | "cpu"
                            | "io"
                            | "stdio"
                            | "print"
                            | "seq"
                            | "sync"
                            | "yield"
                    )
                    || self.parameters.contains(&name)
                {
                    return Err("invalid or duplicate parameter".into());
                }
                if !type_first {
                    self.expect(Token::Punct(b':'))?;
                    self.expect(Token::Word("int"))?;
                }
                if self.parameters.len() == MAX_PARAMS {
                    return Err("parameter count exceeds four".into());
                }
                if rebind {
                    rebindable.insert(name.clone());
                }
                self.parameters.push(name);
                if !self.take(Token::Punct(b','))? {
                    break;
                }
            }
            self.expect(Token::Punct(b')'))?;
        }
        // Scalar entry has one proven result type: signed i64. `infer`
        // therefore infers i64 here; it does not admit nominal types or
        // general type inference. All supported return spellings are equivalent.
        if prefix {
            if matches!(self.current, Token::Punct(b':' | b'-')) {
                return Err("E_RETURN_ANNOTATION: duplicate return type".into());
            }
        } else {
            let colon_form = self.take(Token::Punct(b':'))?;
            if !colon_form {
                self.expect(Token::Punct(b'-'))?;
                self.expect(Token::Punct(b'>'))?;
            }
            if !self.take(Token::Word("infer"))? {
                self.expect(Token::Word("int"))?;
            }
            // Preserve the explicit return/body separator for colon forms.
            if colon_form && self.take(Token::Punct(b'-'))? {
                self.expect(Token::Punct(b'>'))?;
            }
        }
        self.expect(Token::Punct(b'{'))?;
        if self.current == Token::Word("critical")
            || self.current == Token::Word("try")
            || self.current == Token::Word("await")
        {
            return Err(
                "E_CRITICAL_UNSUPPORTED: no critical admission or suspension in scalar stage-0"
                    .into(),
            );
        }
        // Ordinary fixed scalar locals admit eager runtime initialization.
        // The file/module define-const environment exception is not local.
        let ordinary_bool = self.ordinary_bool_body_ahead();
        loop {
            if ordinary_bool {
                break;
            }
            if self.missing_primitive_initializer() {
                return Err("E_MISSING_INITIALIZER: explicit initializer required".into());
            }
            let typed_sigil = self.current == Token::Word("int") && self.next_significant_is(b'@');
            let sigil = typed_sigil || self.current == Token::Punct(b'@');
            let mut kind = match self.current {
                Token::Word("const") | Token::Punct(b'@') => "const",
                Token::Word("int") => "int",
                Token::Word("val") => "val",
                _ => break,
            };
            if !sigil && kind == "const" && self.next_significant_word_is("Pair") {
                self.next()?;
                self.typed_local_pair_alias()?;
                continue;
            }
            if !sigil
                && kind == "const"
                && (self.next_significant_word_is("Record")
                    || self.next_significant_word_is("Tuple")
                    || self.next_significant_word_is("struct"))
            {
                self.allow_aggregate_wrapper_once = true;
                self.next()?;
                self.named_aggregate_binding()?;
                continue;
            }
            self.next()?;
            if typed_sigil {
                self.expect(Token::Punct(b'@'))?;
            }
            if self.current == Token::Word("mut") {
                if kind == "val" {
                    eprintln!(
                        "warning[redundant_mut] byte={}: 'val' already implies mutable contents",
                        self.pos - 3
                    );
                } else if kind != "const" && !typed_sigil {
                    return Err(
                        "E_MUT_BACKEND_UNSUPPORTED: duplicate or unsupported scalar qualifier"
                            .into(),
                    );
                }
                self.next()?;
                kind = "val";
            }
            let mut typed = typed_sigil || kind == "int" || self.take(Token::Word("int"))?;
            let name = self.name()?;
            if matches!(name.as_str(), "sync" | "task" | "yield") {
                return Err("E_PIPE_NAME: reserved authority/scheduler binding".into());
            }
            if is_java_v1_reserved_parameter_name(&name)
                || matches!(name.as_str(), "Integer" | "main" | "int" | "seq")
                || self.parameters.contains(&name)
                || self.bindings.iter().any(|(known, _, _)| known == &name)
                || self.named_aggregate_locals.contains_key(&name)
                || self.named_aggregate_types.contains_key(&name)
            {
                return Err("invalid, reserved or duplicate local identifier".into());
            }
            if !sigil && kind == "const" && !typed && self.take_pair_separator()? {
                // Same lexical spelling supplies the literal key, not a lookup.
                self.local_pair_payload(name.clone(), name, false)?;
                continue;
            }
            if !typed && (self.take(Token::Punct(b':'))? || self.take(Token::Word("as"))?) {
                self.expect(Token::Word("int"))?;
                typed = true;
            }
            if self.bindings.len() + self.named_aggregate_locals.len() >= MAX_LOCALS {
                return Err("local binding count exceeds 64".into());
            }
            self.expect(Token::Punct(b'='))?;
            if !sigil
                && kind == "const"
                && !typed
                && matches!(self.current, Token::Word(_) | Token::Quoted(_))
                && self.pair_separator_ahead()
            {
                let key = self.local_pair_key()?;
                if !self.take_pair_separator()? {
                    return Err("E_PAIR_SYNTAX: expected contiguous :=".into());
                }
                self.local_pair_payload(name, key, false)?;
                continue;
            }
            if !sigil && kind == "const" && !typed && self.stored_pair_factory_ahead() {
                self.expect(Token::Word("Pair"))?;
                self.expect(Token::Punct(b'.'))?;
                self.expect(Token::Word("of"))?;
                self.expect(Token::Punct(b'('))?;
                if !matches!(self.current, Token::Quoted(_)) {
                    return Err("E_PAIR_KEY_TYPE: factory needs literal string".into());
                }
                let key = self.local_pair_key()?;
                self.expect(Token::Punct(b','))?;
                self.local_pair_payload(name, key, true)?;
                continue;
            }
            if name == "Pair" && !self.local_pair_keys.is_empty() {
                return Err("E_PAIR_SCOPE_UNSUPPORTED: competing Pair name".into());
            }
            // Only a complete empty literal in an untyped const binding
            // defaults to Tuple. Existing grouped scalar expressions, typed
            // scalar locals and other aggregate syntax keep their paths.
            if !sigil
                && kind == "const"
                && !typed
                && self.current == Token::Punct(b'(')
                && self.next_significant_word_is(")")
            {
                self.expect(Token::Punct(b'('))?;
                self.expect(Token::Punct(b')'))?;
                self.expect(Token::Punct(b';'))?;
                self.named_aggregate_locals.insert(
                    name,
                    NamedAggregate {
                        kind: "Tuple",
                        fields: Default::default(),
                    },
                );
                continue;
            }
            if !sigil && kind == "const" && !typed && self.record_literal_ahead()? {
                Self::validate_aggregate_name(&name)?;
                self.finish_named_aggregate("Record", name, None, false)?;
                continue;
            }
            let tasks_before = self.task_count;
            let was_ternary = std::mem::replace(&mut self.conditional_ternary, true);
            let mut initializer = self.expr(0, 0)?;
            if matches!(
                self.current,
                Token::Punct(b'<' | b'>') | Token::Word("eq" | "neq")
            ) {
                let condition = self.scalar_comparison(initializer, 0)?;
                self.expect(Token::Punct(b'?'))?;
                if self.task_count != tasks_before {
                    return Err("E_IF_EFFECT: task in conditional predicate".into());
                }
                let previous = std::mem::replace(&mut self.value_region, true);
                let yes = self.expr(0, 0)?;
                self.expect(Token::Punct(b':'))?;
                let no = self.expr(0, 0)?;
                self.value_region = previous;
                initializer = self.node(Expr::Choose(
                    Box::new(condition),
                    Box::new(yes),
                    Box::new(no),
                ))?;
            }
            self.conditional_ternary = was_ternary;
            self.expect(Token::Punct(b';'))?;
            validate_ast_depth(&initializer)?;
            let constant = if kind == "val" {
                None
            } else {
                match eval_const_i64(&initializer) {
                    Ok(value) => Some(value),
                    // A nonconstant value uses the same checked runtime
                    // lowering as val. Never suppress a proven arithmetic error.
                    Err(message) if message.starts_with("E_NON_CONST_INITIALIZER:") => None,
                    Err(message) => return Err(message),
                }
            };
            let runtime_slot = self.local_initializers.len();
            if constant.is_none() {
                self.local_initializers.push(initializer);
            }
            // Bind only after the initializer passes admission, preventing
            // self and forward references and any hidden shadowing.
            self.bindings.push((name, constant, runtime_slot));
        }
        // Bounded callee-local scalar rebinding, not a mutable reference cell.
        // Each initializer reads the previous SSA version before publication.
        while self.current == Token::Word("set") && !self.next_significant_is(b'=') {
            self.next()?;
            let prefix = if let Token::Punct(op @ (b'+' | b'-')) = self.current {
                if self.input.as_bytes().get(self.pos) != Some(&op) {
                    return Err("E_SYNTAX: contiguous increment/decrement required".into());
                }
                self.next()?;
                self.expect(Token::Punct(op))?;
                Some(op)
            } else {
                None
            };
            let name = self.name()?;
            if !rebindable.contains(&name) {
                return Err(
                    "E_IMMUTABLE_REBIND: set requires a rebindable scalar parameter".into(),
                );
            }
            if self.local_initializers.len() >= MAX_LOCALS {
                return Err("local binding count exceeds 64".into());
            }
            let prior = if let Some((_, _, slot)) =
                self.bindings.iter().find(|(known, _, _)| known == &name)
            {
                Expr::Local(*slot)
            } else {
                Expr::Param(
                    self.parameters
                        .iter()
                        .position(|p| p == &name)
                        .ok_or("E_IMMUTABLE_REBIND: unknown parameter")?,
                )
            };
            let initializer = if let Some(op) = prefix {
                let lhs = Box::new(self.node(prior)?);
                let rhs = Box::new(self.node(Expr::Literal(1))?);
                self.node(if op == b'+' {
                    Expr::Add(lhs, rhs)
                } else {
                    Expr::Sub(lhs, rhs)
                })?
            } else if let Token::Punct(op @ (b'+' | b'-' | b'*')) = self.current {
                let following = self.input.as_bytes().get(self.pos).copied();
                self.next()?;
                let rhs = if matches!(op, b'+' | b'-') && following == Some(op) {
                    self.expect(Token::Punct(op))?;
                    self.node(Expr::Literal(1))?
                } else if following == Some(b'=') {
                    self.expect(Token::Punct(b'='))?;
                    self.expr(0, 0)?
                } else {
                    return Err("E_SYNTAX: contiguous update operator required".into());
                };
                let lhs = Box::new(self.node(prior)?);
                let rhs = Box::new(rhs);
                self.node(match op {
                    b'+' => Expr::Add(lhs, rhs),
                    b'-' => Expr::Sub(lhs, rhs),
                    _ => Expr::Mul(lhs, rhs),
                })?
            } else {
                if !self.take(Token::Word("<-"))? {
                    return Err(old_write(&name));
                }
                self.expr(0, 0)?
            };
            self.expect(Token::Punct(b';'))?;
            validate_ast_depth(&initializer)?;
            let slot = self.local_initializers.len();
            self.local_initializers.push(initializer);
            if let Some(index) = self.bindings.iter().position(|(n, _, _)| n == &name) {
                self.bindings[index] = (name, None, slot);
            } else {
                if self.bindings.len() >= MAX_LOCALS {
                    return Err("local binding count exceeds 64".into());
                }
                self.bindings.push((name, None, slot));
            }
        }
        if let Token::Word(name) = self.current
            && rebindable.contains(name)
            && self.next_significant_is(b'=')
        {
            return Err(old_write(name));
        }
        if self.current == Token::Word("let") {
            // A denied 'let' may still conceal a reserved actor operation,
            // e.g. 'let a = spawn Worker()'. Scan only this unsupported
            // initializer so actor capability diagnostics win without
            // changing unrelated ADT/match error precedence elsewhere.
            for _ in 0..MAX_NODES {
                match self.next() {
                    Err(message)
                        if message
                            .contains("actor and supervisor capabilities are unsupported") =>
                    {
                        return Err(message);
                    }
                    Ok(()) if matches!(self.current, Token::End | Token::Punct(b';' | b'}')) => {
                        break;
                    }
                    Err(_) => break,
                    Ok(()) => {}
                }
            }
            return Err(
                "E_LET_UNSUPPORTED: rebindable locals require typed SSA write lowering".into(),
            );
        }
        if self.current == Token::Word("mut") {
            return Err("E_MUT_QUALIFIER: bare mut requires an explicit binding qualifier".into());
        }
        if matches!(
            self.current,
            Token::Word(name) if self.bindings.iter().any(|(declared, _, _)| declared == name)
        ) {
            return Err("E_IMMUTABLE_REBIND: local const/val is not rebindable".into());
        }
        let mut trace_steps = Vec::new();
        let result = if ordinary_bool {
            let value = self.ordinary_bool_body()?;
            self.expect(Token::Punct(b'}'))?;
            value
        } else if self.current == Token::Word("using") {
            if !self.local_initializers.is_empty() {
                return Err("E_TELEMETRY_SCOPE: scoped telemetry with runtime local initializers is not lowered".into());
            }
            self.scalar_body(&mut trace_steps, &mut Vec::new())?
                .ok_or("scalar main requires a return")?
        } else {
            let scalar_switch = self.current == Token::Word("switch")
                || (self.current == Token::Word("do") && self.next_significant_word_is("switch"));
            let inline_effects = if scalar_switch {
                Vec::new()
            } else {
                self.inline_statements(0)?
            };
            let value = if scalar_switch {
                self.scalar_switch_tail()?
            } else if matches!(self.current, Token::ConditionalReturn(_))
                || (matches!(self.current, Token::Word("return") | Token::Punct(b'^'))
                    && (self.next_significant_word_is("true")
                        || self.next_significant_word_is("false")))
            {
                if !inline_effects.is_empty() {
                    return Err("E_CONDITIONAL_PROFILE: closed scalar tail required".into());
                }
                self.conditional_tail()?
            } else {
                if !self.take(Token::Word("return"))? {
                    self.expect(Token::Punct(b'^'))?;
                }
                let value = if matches!(self.current, Token::Word("seq" | "seq!"))
                    && !self.next_significant_is(b'(')
                {
                    self.next()?;
                    self.sequence(0, b';', false)?
                } else {
                    self.expr(0, 0)?
                };
                self.expect(Token::Punct(b';'))?;
                value
            };
            let result = if inline_effects.is_empty() {
                value
            } else {
                self.node(Expr::Sequence(inline_effects, Box::new(value)))?
            };
            self.expect(Token::Punct(b'}'))?;
            result
        };
        while self.current == Token::Word("export") {
            if export_count >= 128 {
                return Err("EXPORT_SOURCE_LIMIT: too many directives".into());
            }
            self.file_export()?;
            export_count += 1;
        }
        if matches!(self.current, Token::Word("actor" | "supervisor")) {
            return Err(
                "actor and supervisor capabilities are unsupported in Cranelift stage-0".into(),
            );
        }
        // Scan only already-invalid trailing source, preserving compiler-only
        // macro diagnostics without accepting anything after scalar main.
        if self.current == Token::Word("use") || self.current == Token::Word("namespace") {
            return Err((if has_namespace {
                "CRANELIFT_NAMESPACE_DUPLICATE: duplicate file-level namespace"
            } else {
                "CRANELIFT_NAMESPACE_HEADER_ORDER: namespace must be declared before functions"
            })
            .into());
        }
        if self.current != Token::End {
            let at = self.pos;
            while self.current != Token::End {
                self.next()?;
            }
            return Err(format!("unexpected token at byte {at}"));
        }
        self.expect(Token::End)?;
        // Bound the constructed left-associative AST before recursive CLIF lowering.
        validate_ast_depth(&result)?;
        Ok(Program {
            parameters: self.parameters,
            locals: self.local_initializers,
            result,
            trace_steps,
        })
    }
    // The scalar profile supports one reachable return. Each preceding scope
    // either falls through before that return, or surrounds its evaluation.
    fn scalar_body(
        &mut self,
        trace_steps: &mut Vec<TraceStep>,
        aliases: &mut Vec<String>,
    ) -> Result<Option<Expr>, String> {
        let mut result = None;
        while self.take(Token::Word("using"))? {
            if result.is_some() || aliases.len() == 16 || trace_steps.len() >= 128 {
                return Err("E_TELEMETRY_SCOPE: unreachable scope or scope budget exceeded".into());
            }
            self.expect(Token::Word("telemetry"))?;
            self.expect(Token::Punct(b'.'))?;
            self.expect(Token::Word("span"))?;
            self.expect(Token::Punct(b'('))?;
            let Token::Quoted(raw) = self.current else {
                return Err("E_TELEMETRY_NAME: expected a span name literal".into());
            };
            let operation = raw
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .filter(|s| {
                    !s.is_empty()
                        && s.len() <= 256
                        && !s.contains('\\')
                        && !s.chars().any(char::is_control)
                })
                .ok_or(
                    "E_TELEMETRY_NAME: expected 1..256 UTF-8 bytes without escapes or controls",
                )?;
            self.next()?;
            self.expect(Token::Punct(b')'))?;
            self.expect(Token::Word("as"))?;
            let alias = self.name()?;
            if alias == "_"
                || aliases.contains(&alias)
                || self.parameters.contains(&alias)
                || self.bindings.iter().any(|(name, _, _)| name == &alias)
                || is_java_v1_reserved_parameter_name(&alias)
            {
                return Err(
                    "E_TELEMETRY_ALIAS: opaque span alias shadows an active binding".into(),
                );
            }
            self.expect(Token::Punct(b'{'))?;
            trace_steps.push(TraceStep::Begin(operation.to_owned()));
            aliases.push(alias);
            result = self.scalar_body(trace_steps, aliases)?;
            aliases.pop();
            if result.is_none() {
                if trace_steps.len() >= 128 {
                    return Err("E_TELEMETRY_SCOPE: scope budget exceeded".into());
                }
                trace_steps.push(TraceStep::End);
            }
        }
        if self.take(Token::Word("return"))? {
            let expression = self.expr(0, 0)?;
            validate_ast_depth(&expression)?;
            self.expect(Token::Punct(b';'))?;
            // A tail fallback after a returning using scope is unreachable.
            // Check its syntax and names without adding it to executable IR.
            if result.is_none() {
                result = Some(expression);
            }
        }
        self.expect(Token::Punct(b'}'))?;
        Ok(result)
    }
}

fn has_actor_pubsub_surface(text: &str) -> bool {
    has_unsupported_actor_surface(text, false)
}

fn has_actor_pipe_surface(text: &str) -> bool {
    has_unsupported_actor_surface(text, true)
}

fn has_unsupported_actor_surface(text: &str, detect_pipe: bool) -> bool {
    // Stage-0 stays scalar-only. Detect the pub/sub surface before ordinary
    // parsing so it cannot accidentally reach CLIF emission as the frontend
    // grows. Comments and quoted literals are inert.
    #[derive(Clone, Copy)]
    enum Tok<'a> {
        Id(&'a str),
        Sym(u8),
    }

    let bytes = text.as_bytes();
    let mut index = 0usize;
    let mut previous: Option<Tok<'_>> = None;
    let mut before_previous: Option<Tok<'_>> = None;
    let mut third_previous: Option<Tok<'_>> = None;
    let mut pending_pipe = false;
    let mut last_token_end = 0usize;

    while index < bytes.len() {
        let byte = bytes[index];

        let whitespace = whitespace_width(bytes, index);
        if whitespace != 0 {
            index += whitespace;
            continue;
        }

        if byte == b'/' && index + 1 < bytes.len() && bytes[index + 1] == b'/' {
            index += 2;
            while index < bytes.len() && line_break_width(bytes, index) == 0 {
                index += 1;
            }
            continue;
        }

        if byte == b'/' && index + 1 < bytes.len() && bytes[index + 1] == b'*' {
            index += 2;
            let mut depth = 1usize;
            while index < bytes.len() && depth != 0 {
                if index + 1 < bytes.len() && bytes[index] == b'/' && bytes[index + 1] == b'*' {
                    depth += 1;
                    index += 2;
                } else if index + 1 < bytes.len()
                    && bytes[index] == b'*'
                    && bytes[index + 1] == b'/'
                {
                    depth -= 1;
                    index += 2;
                } else {
                    index += 1;
                }
            }
            continue;
        }

        if matches!(byte, b'"' | b'\'' | b'`') {
            // Shared nested-template grammar keeps source-only actor/security
            // preflight from treating interpolation string contents as code.
            // Any malformed literal is rejected by the actual parser below.
            index = quoted_source::scan_quoted(text, index).unwrap_or(bytes.len());
            continue;
        }

        let token_start = index;
        let current = if identifier_start_width(text, index) != 0 {
            let start = index;
            index += identifier_start_width(text, index);
            loop {
                let width = identifier_part_width(text, index);
                if width == 0 {
                    break;
                }
                index += width;
            }
            Tok::Id(&text[start..index])
        } else {
            index += 1;
            Tok::Sym(byte)
        };

        let found = match (before_previous, previous, current) {
            // Fail closed on planned runtime-wide, capability and group syntax,
            // including forms not covered by the original ActorGroup fixtures.
            (_, Some(Tok::Id("runtime_pubsub")), Tok::Sym(b'.')) => true,
            (
                _,
                Some(Tok::Id("ActorGroup" | "TopicPublisher" | "TopicSubscriber" | "PubSub")),
                Tok::Sym(b'<'),
            ) => true,
            (Some(Tok::Id("actor")), Some(Tok::Sym(b'.')), Tok::Id("group")) => true,
            (_, Some(Tok::Sym(b'.')), Tok::Id("pubsub")) => true,
            // A local/imported Topic handle need not spell Topic<T> or
            // actor.group in the same file. Do not let its publication
            // fall through to scalar CLIF/JIT or produce a misleading
            // unknown-member error. A free fnc try_publish remains legal.
            (_, Some(Tok::Sym(b'.')), Tok::Id("try_publish")) => true,
            (_, Some(Tok::Id("Topic" | "Subscription")), Tok::Sym(b'<')) => true,
            (Some(Tok::Sym(b'.')), Some(Tok::Id("topic")), Tok::Sym(b'<')) => true,
            _ => false,
        };
        if !detect_pipe && found {
            return true;
        }
        if detect_pipe {
            let contiguous_pipe_bang = pending_pipe
                && matches!(previous, Some(Tok::Id("pipe" | "rpipe")))
                && matches!(current, Tok::Sym(b'!'))
                && token_start == last_token_end;
            let static_dot = matches!(
                (before_previous, previous, current),
                (
                    Some(Tok::Id("ActorUtils")),
                    Some(Tok::Sym(b'.')),
                    Tok::Id("pipe" | "rpipe")
                )
            );
            let static_colon = matches!(
                (third_previous, before_previous, previous, current),
                (
                    Some(Tok::Id("ActorUtils")),
                    Some(Tok::Sym(b':')),
                    Some(Tok::Sym(b':')),
                    Tok::Id("pipe" | "rpipe")
                )
            );
            let right_start = match current {
                Tok::Id(word) => !matches!(
                    word,
                    "then" | "fi" | "end" | "else" | "as" | "case" | "over"
                ),
                Tok::Sym(b'(' | b'[') => true,
                _ => false,
            };
            if static_dot || static_colon || (pending_pipe && right_start) {
                return true;
            }
            let left_end = match previous {
                Some(Tok::Id(word)) => !matches!(
                    word,
                    "fnc"
                        | "routine"
                        | "method"
                        | "define"
                        | "pub"
                        | "static"
                        | "val"
                        | "let"
                        | "const"
                        | "final"
                        | "return"
                        | "spawn"
                        | "pipe"
                        | "rpipe"
                        | "as"
                        | "case"
                ),
                Some(Tok::Sym(b')' | b']' | b'}')) => true,
                _ => false,
            };
            pending_pipe =
                (matches!(current, Tok::Id("pipe" | "rpipe")) && left_end) || contiguous_pipe_bang;
        }

        last_token_end = index;
        third_previous = before_previous;
        before_previous = previous;
        previous = Some(current);
    }

    false
}

// The parser recursion budget does not bound a long left-associative chain.
// This bounded, iterative traversal rejects an oversized constructed AST.
pub(crate) fn validate_ast_depth(root: &Expr) -> Result<(), String> {
    let mut pending: Vec<(&Expr, usize)> = vec![(root, 1)];
    let mut counted_nodes = 0usize;
    while let Some((expr, level)) = pending.pop() {
        counted_nodes += 1;
        if counted_nodes > MAX_NODES {
            return Err("AST node budget exceeded".into());
        }
        if level > MAX_DEPTH {
            return Err("expression depth budget exceeded".into());
        }
        match expr {
            Expr::Literal(_) | Expr::Local(_) => {}
            Expr::Param(i) if *i < MAX_PARAMS => {}
            Expr::Param(_) => return Err("invalid scalar parameter index".into()),
            Expr::Seq(items) => {
                if items.is_empty() || items.len() > 16 {
                    return Err("E_SEQ_LIMIT: invalid scalar sequence arity".into());
                }
                for item in items.iter().rev() {
                    pending.push((item, level + 1));
                }
            }
            Expr::ScalarLoop(args, writable, condition, steps, locals, body) => {
                if args.len() > 8 || args.len() + locals.len() > 64 || writable.len() > args.len() {
                    return Err("E_UNIT_LIMIT: loop frame".into());
                }
                pending.push((condition, level + 1));
                pending.push((body, level + 1));
                for x in args.iter().chain(locals) {
                    pending.push((x, level + 1));
                }
                let mut blocks = vec![(steps.as_slice(), level + 1)];
                while let Some((items, d)) = blocks.pop() {
                    if d > MAX_DEPTH || items.len() > 64 {
                        return Err("E_UNIT_LIMIT: loop statements".into());
                    }
                    for step in items {
                        counted_nodes += 1;
                        if counted_nodes > MAX_NODES {
                            return Err("AST node budget exceeded".into());
                        }
                        match step {
                            LoopStep::Bind(x, _) | LoopStep::Set(_, x) | LoopStep::Exit(x, _) => {
                                pending.push((x, d + 1))
                            }
                            LoopStep::Loop(c, ss) => {
                                pending.push((c, d + 1));
                                blocks.push((ss, d + 1));
                            }
                        }
                    }
                }
            }
            Expr::ScopedCall(args, locals, body) => {
                if args.len() > 8 || args.len() + locals.len() > 64 {
                    return Err("E_UNIT_LIMIT: scoped helper frame".into());
                }
                pending.push((body.as_ref(), level + 1));
                for part in args.iter().chain(locals.iter()) {
                    pending.push((part, level + 1));
                }
            }
            Expr::Sequence(prefix, last) => {
                if prefix.len() > MAX_NODES {
                    return Err("AST node budget exceeded".into());
                }
                pending.push((last.as_ref(), level + 1));
                for part in prefix {
                    pending.push((part, level + 1));
                }
            }
            Expr::I32Checked(inner) => pending.push((inner.as_ref(), level + 1)),
            Expr::RefinementCast(inner, lo, hi) => {
                if lo > hi {
                    return Err("E_REFINEMENT_INTERVAL: invalid bounds".into());
                }
                pending.push((inner.as_ref(), level + 1));
            }
            Expr::Neg(inner) | Expr::ShiftRight8(inner) | Expr::InlineTask(inner) => {
                pending.push((inner.as_ref(), level + 1));
            }
            Expr::Choose(c, y, n) => {
                pending.push((c, level + 1));
                pending.push((y, level + 1));
                pending.push((n, level + 1));
            }
            Expr::Compare(op, a, b) => {
                if *op > 5 {
                    return Err("invalid comparison opcode".into());
                }
                pending.push((a, level + 1));
                pending.push((b, level + 1));
            }
            Expr::Add(left, right)
            | Expr::Sub(left, right)
            | Expr::Mul(left, right)
            | Expr::Div(left, right)
            | Expr::BitXor(left, right)
            | Expr::BitAnd(left, right)
            | Expr::BitOr(left, right)
            | Expr::NamedRem(left, right)
            | Expr::NamedMod(left, right)
            | Expr::NamedPow(left, right) => {
                pending.push((left.as_ref(), level + 1));
                pending.push((right.as_ref(), level + 1));
            }
        }
    }
    Ok(())
}

// Optional deterministic scalar folding for ordinary const locals.
// This evaluator deliberately refuses to fold function calls, including Integer.*.
// Nonconstant expressions remain subject to the ordinary runtime verifier.
fn eval_const_i64(expr: &Expr) -> Result<i64, String> {
    match expr {
        Expr::Choose(_,_,_) | Expr::Compare(_,_,_) => Err("E_NON_CONST_INITIALIZER: strict guard is not constexpr".into()),
        Expr::Literal(value) => Ok(*value),
        Expr::Seq(parts) => {
            // A constexpr sequence is permitted only when EVERY member is
            // proven constant, even if only its last result is retained.
            if parts.is_empty() || parts.len() > 16 {
                return Err("E_SEQ_LIMIT: invalid constexpr sequence".into());
            }
            let mut last = 0_i64;
            for part in parts {
                last = eval_const_i64(part)?;
            }
            Ok(last)
        }
        Expr::ScalarLoop(..) | Expr::ScopedCall(_,_,_) | Expr::InlineTask(_) | Expr::Sequence(_, _) => Err("E_NON_CONST_INITIALIZER: task execution is not constexpr".into()),
        Expr::Param(_) | Expr::Local(_) => Err(
            "E_NON_CONST_INITIALIZER: local const/type-first int requires proven constexpr".into(),
        ),
        Expr::I32Checked(_) | Expr::RefinementCast(_,_,_) | Expr::NamedRem(_, _) | Expr::NamedMod(_, _) | Expr::NamedPow(_, _)
        | Expr::BitXor(_, _) | Expr::BitAnd(_, _) | Expr::BitOr(_, _) => Err(
            "E_NON_CONST_INITIALIZER: function calls are not proven constexpr in this scalar profile".into(),
        ),
        Expr::Neg(expr) => eval_const_i64(expr)?
            .checked_neg()
            .ok_or_else(|| "E_CONST_OVERFLOW: signed i64 negation".into()),
        Expr::ShiftRight8(expr) => Ok(eval_const_i64(expr)? >> 8),
        Expr::Add(left, right) | Expr::Sub(left, right) | Expr::Mul(left, right) | Expr::Div(left, right) => {
            let lhs = eval_const_i64(left)?;
            let rhs = eval_const_i64(right)?;
            let value = match expr {
                Expr::Add(_, _) => lhs.checked_add(rhs),
                Expr::Sub(_, _) => lhs.checked_sub(rhs),
                Expr::Mul(_, _) => lhs.checked_mul(rhs),
                Expr::Div(_, _) if rhs == 0 => return Err("E_CONST_DIVZERO: signed i64 division".into()),
                Expr::Div(_, _) => lhs.checked_div(rhs),
                _ => unreachable!(),
            };
            value.ok_or_else(|| "E_CONST_OVERFLOW: signed i64 arithmetic".into())
        }
    }
}

/// Admit source bytes only when visual order and line breaks cannot disagree
/// between editor display and the actual lexer. Check ignored comments too.
pub(crate) fn reject_source_unicode_controls(text: &str) -> Result<(), String> {
    for (offset, ch) in text.char_indices() {
        let cp = ch as u32;
        // Check the original UTF-8 source in byte order. Neither quotes nor
        // comments may conceal control bytes before compiler admission.
        if cp == 0 {
            return Err(format!("source_nul at byte {offset}"));
        }
        if matches!(cp, 0x001b | 0x007f) {
            return Err(format!(
                "source_terminal_control at byte {offset}; source contains terminal control"
            ));
        }
        if matches!(cp, 0x0085 | 0x061c | 0x200e | 0x200f | 0x2028 | 0x2029)
            || (0x202a..=0x202e).contains(&cp)
            || (0x2066..=0x2069).contains(&cp)
        {
            return Err(format!(
                "source contains bidirectional Unicode control; source_unicode_control at byte {offset}: U+{cp:04X}"
            ));
        }
    }
    Ok(())
}

/// Token-aware resource-class constructor admission for the currently
/// scalar-only backend. No Mutex runtime, waiter or guest lease exists here.
/// Source is scanned with the existing bounded lexer so commented-out
/// constructors never create false positives or new permissions.
fn reject_unimplemented_mutex_construction(text: &str) -> Result<(), String> {
    // This scanner only classifies constructors, never admits executable code.
    let mut scan = Parser::with_mutex_scan(text, true)?;
    let mut previous = Token::End;
    while scan.current != Token::End {
        let token = scan.current;
        scan.next()?;
        if token == Token::Word("Mutex")
            && scan.current == Token::Punct(b'<')
            && scan_mutex_type_arguments(&mut scan)?
            && scan.current == Token::Punct(b'(')
        {
            if previous == Token::Word("new") {
                return Err(
                    "E_LOCK_UNSUPPORTED: no compiled MutexLease or scheduler exists for Cranelift"
                        .into(),
                );
            }
            return Err(
                "E_NEW_REQUIRED: Mutex<T> is a nominal resource class; use new Mutex<T>(value)"
                    .into(),
            );
        }
        previous = token;
    }
    Ok(())
}

// Read balanced nominal type arguments only. Preserve the first token that
// cannot be part of the type so the outer admission scan can inspect it.
fn scan_mutex_type_arguments(scan: &mut Parser<'_>) -> Result<bool, String> {
    let mut depth = 1;
    let mut needs_type = true;
    let mut can_open_generic = false;
    scan.next()?;
    while depth > 0 {
        match scan.current {
            Token::Word(_) if needs_type => {
                needs_type = false;
                can_open_generic = true;
            }
            Token::Punct(b'<') if can_open_generic => {
                if depth == 128 {
                    return Err("Mutex<T> generic nesting limit exceeded".into());
                }
                depth += 1;
                needs_type = true;
                can_open_generic = false;
            }
            Token::Punct(b',') if !needs_type => {
                needs_type = true;
                can_open_generic = false;
            }
            Token::Punct(b'>') if !needs_type => {
                depth -= 1;
                can_open_generic = false;
            }
            _ => return Ok(false),
        }
        scan.next()?;
    }
    Ok(true)
}

// Separate bounded declaration-header probe. Never emits a Program or
// bypasses the existing executable nominal/ownership admission gate.
fn reject_attached_struct_target(text: &str) -> Result<(), String> {
    use std::collections::BTreeSet;
    let mut p = match Parser::new(text) {
        Ok(p) if matches!(p.current, Token::Word("type" | "define")) => p,
        _ => return Ok(()),
    };
    fn syntax() -> String {
        "E_STRUCT_WITH_SYNTAX: invalid attached struct header".into()
    }
    fn scalar(p: &mut Parser<'_>, void: bool) -> Result<String, String> {
        if !matches!(p.current, Token::Word("int" | "bool"))
            && !(void && p.current == Token::Word("void"))
        {
            return Err(syntax());
        }
        p.name()
    }
    fn formals(p: &mut Parser<'_>) -> Result<Vec<String>, String> {
        p.expect(Token::Punct(b'(')).map_err(|_| syntax())?;
        let mut types = Vec::new();
        let mut names = BTreeSet::new();
        if p.current != Token::Punct(b')') {
            loop {
                types.push(scalar(p, false)?);
                if !names.insert(p.name().map_err(|_| syntax())?) {
                    return Err("E_STRUCT_WITH_DUPLICATE: duplicate parameter".into());
                }
                if types.len() > 32 {
                    return Err(syntax());
                }
                if !p.take(Token::Punct(b','))? {
                    break;
                }
            }
        }
        p.expect(Token::Punct(b')')).map_err(|_| syntax())?;
        Ok(types)
    }
    fn body(p: &mut Parser<'_>) -> Result<(), String> {
        p.expect(Token::Punct(b'{')).map_err(|_| syntax())?;
        let mut depth = 1usize;
        while depth > 0 {
            match p.current {
                Token::End => return Err(syntax()),
                Token::Punct(b'{') => {
                    depth += 1;
                    if depth > MAX_DEPTH {
                        return Err(syntax());
                    }
                }
                Token::Punct(b'}') => depth -= 1,
                _ => {}
            }
            p.next()?;
        }
        Ok(())
    }
    // Probe with a private lexer mode only for a direct file-initial
    // type Name = struct { ... } header. Other source keeps original behavior.
    p.attached_struct_target = true;
    let prefix = (|| -> Result<bool, String> {
        let direct = p.current == Token::Word("define");
        p.next()?;
        if direct && !p.take(Token::Word("struct"))? {
            return Ok(false);
        }
        p.name()?;
        if !direct && (!p.take(Token::Punct(b'='))? || !p.take(Token::Word("struct"))?) {
            return Ok(false);
        }
        if !p.take(Token::Punct(b'{'))? {
            return Ok(false);
        }
        Ok(true)
    })();
    if !matches!(prefix, Ok(true)) {
        return Ok(());
    }
    let mut fields = Vec::new();
    let mut depth = 1usize;
    while depth > 0 {
        match p.current {
            Token::End => return Ok(()),
            Token::Punct(b'{') => {
                depth += 1;
                if depth > MAX_DEPTH {
                    return Ok(());
                }
            }
            Token::Punct(b'}') => depth -= 1,
            _ => {}
        }
        if depth > 0 {
            fields.push(p.current);
        }
        if p.next().is_err() {
            return Ok(());
        }
    }
    if p.current != Token::Word("with") {
        return Ok(());
    }
    if fields.len() % 3 != 0 || fields.len() > 192 {
        return Err(syntax());
    }
    let mut field_names = BTreeSet::new();
    for field in fields.as_chunks::<3>().0 {
        match field {
            [
                Token::Word("int" | "bool"),
                Token::Word(name),
                Token::Punct(b';'),
            ] => {
                if !field_names.insert(*name) {
                    return Err("E_STRUCT_WITH_DUPLICATE: duplicate field".into());
                }
            }
            _ => return Err(syntax()),
        }
    }
    fn member(
        p: &mut Parser<'_>,
        signatures: &mut BTreeSet<(String, Vec<String>)>,
    ) -> Result<(), String> {
        if matches!(p.current, Token::Word("pub" | "private")) {
            p.next()?;
        }
        let mutable = p.take(Token::Word("mut"))?;
        let key = if p.take(Token::Word("constructor"))? {
            if mutable {
                return Err(syntax());
            }
            ("$constructor".to_owned(), formals(p)?)
        } else {
            p.expect(Token::Word("mtd")).map_err(|_| syntax())?;
            let first = p.name().map_err(|_| syntax())?;
            if matches!(p.current, Token::Word("•" | "<-")) {
                if !matches!(first.as_str(), "int" | "bool" | "void") {
                    return Err(syntax());
                }
                p.next()?;
                (p.name().map_err(|_| syntax())?, formals(p)?)
            } else {
                let types = formals(p)?;
                if !p.take(Token::Punct(b':'))? && !p.take(Token::Word("->"))? {
                    return Err(syntax());
                }
                scalar(p, true)?;
                (first, types)
            }
        };
        if !signatures.insert(key) {
            return Err("E_STRUCT_WITH_DUPLICATE: duplicate member signature".into());
        }
        if signatures.len() > 64 {
            return Err(syntax());
        }
        body(p)
    }
    let mut signatures = BTreeSet::new();
    while p.take(Token::Word("with"))? {
        if p.take(Token::Punct(b'{'))? {
            if p.current == Token::Punct(b'}') {
                return Err(syntax());
            }
            while p.current != Token::Punct(b'}') {
                member(&mut p, &mut signatures)?;
            }
            p.next()?;
        } else {
            member(&mut p, &mut signatures)?;
        }
    }
    Err("E_STRUCT_WITH_NATIVE_UNSUPPORTED: attached struct headers validated; nominal value layout, ownership and native CLIF lowering required".into())
}

// The scalar profile does not own a process-output capability. Scan exact
// lexer tokens, ignoring comments, quoted text and qualified property chains.
fn has_canonical_stdout_call(text: &str) -> bool {
    if !text.contains("write") || !(text.contains("stdio") || text.contains("process")) {
        return false;
    }
    let Ok(mut scan) = Parser::new(text) else {
        return false;
    };
    let mut window = [Token::End; 7];
    while scan.current != Token::End {
        window.rotate_left(1);
        window[6] = scan.current;
        if window[0] != Token::Punct(b'.')
            && window[0] != Token::Punct(b':')
            && matches!(
                (window[1], window[3]),
                (Token::Word("stdio"), Token::Word("out"))
                    | (Token::Word("process"), Token::Word("stdout"))
            )
            && window[2] == Token::Punct(b'.')
            && window[4] == Token::Punct(b'.')
            && window[5] == Token::Word("write")
            && window[6] == Token::Punct(b'(')
        {
            return true;
        }
        if scan.next().is_err() {
            return false;
        }
    }
    false
}

pub(crate) fn validate_source_envelope(text: &str) -> Result<(), String> {
    validate_source_envelope_impl(text, true)
}

// Only the isolated complete placement grammar may bypass the generic attached-header denial.
// All other envelope gates, including canonical stdout denial, remain mandatory.
fn validate_source_envelope_impl(text: &str, check_attached_header: bool) -> Result<(), String> {
    if text.len() > MAX_SOURCE {
        return Err("source exceeds 1 MiB limit".into());
    }
    reject_source_unicode_controls(text)?;
    if has_canonical_stdout_call(text) {
        return Err(
            "E_STDOUT_PROFILE_UNSUPPORTED: scalar profile has no process stdout capability".into(),
        );
    }
    if check_attached_header {
        reject_attached_struct_target(text)?;
    }
    if has_actor_pubsub_surface(text) {
        return Err("native ActorGroup/Topic source lowering unsupported".into());
    }
    if has_actor_pipe_surface(text) {
        return Err("native actor pipe source lowering unsupported".into());
    }
    if text.contains("Mutex") {
        reject_unimplemented_mutex_construction(text)?;
    }
    Ok(())
}

#[allow(dead_code)]
pub fn parse_verified_strict_i64(text: &str) -> Result<Program, String> {
    validate_source_envelope(text)?;
    let mut p = Parser::new(text)?;
    p.strict_fixed_arrays = true;
    quantity_scalar::parse_mode(p, true)
}

// Closed uniform unsigned scalar program. Its raw i64 literal storage is a
// bit pattern only; this wrapper cannot enter the signed frontend API.
pub(crate) struct UnsignedProgram(Program);
impl UnsignedProgram {
    pub(crate) fn inner(&self) -> &Program {
        &self.0
    }
}
pub(crate) fn parse_unsigned(text: &str) -> Result<UnsignedProgram, String> {
    validate_source_envelope(text)?;
    let mut p = Parser::new(text)?;
    p.unsigned_scalar = true;
    p.expect(Token::Word("pub"))?;
    p.expect(Token::Word("fnc"))?;
    p.expect(Token::Word("main"))?;
    p.expect(Token::Punct(b'('))?;
    fn ty(p: &mut Parser<'_>) -> Result<(), String> {
        if matches!(p.current, Token::Word("u64" | "uint")) {
            p.next()
        } else {
            Err("explicit u64 or uint required".into())
        }
    }
    if !p.take(Token::Punct(b')'))? {
        loop {
            let name = if matches!(p.current, Token::Word("u64" | "uint")) {
                ty(&mut p)?;
                p.name()?
            } else {
                let name = p.name()?;
                p.expect(Token::Punct(b':'))?;
                ty(&mut p)?;
                name
            };
            if p.parameters.len() >= MAX_PARAMS
                || p.parameters.contains(&name)
                || is_java_v1_reserved_parameter_name(&name)
                || matches!(name.as_str(), "u64" | "uint" | "int" | "main" | "Integer")
            {
                return Err("invalid unsigned parameter".into());
            }
            p.parameters.push(name);
            if !p.take(Token::Punct(b','))? {
                break;
            }
        }
        p.expect(Token::Punct(b')'))?;
    }
    if !p.take(Token::Punct(b':'))? {
        p.expect(Token::Punct(b'-'))?;
        p.expect(Token::Punct(b'>'))?;
    }
    ty(&mut p)?;
    p.expect(Token::Punct(b'{'))?;
    p.expect(Token::Word("return"))?;
    let result = p.expr(0, 0)?;
    p.expect(Token::Punct(b';'))?;
    p.expect(Token::Punct(b'}'))?;
    p.expect(Token::End)?;
    validate_ast_depth(&result)?;
    Ok(UnsignedProgram(Program {
        parameters: p.parameters,
        locals: vec![],
        result,
        trace_steps: vec![],
    }))
}

// An isolated proof-and-erasure profile for reusable, non-owning scalar slots.
// Every accepted source is closed and straight-line; the normal native scalar
// backend receives only immutable i64 locals, copied reads and checked arithmetic.
fn parse_reusable_slot(text: &str) -> Result<Program, String> {
    let mut p = Parser::new(text)?;
    p.reusable_slot_profile = true;
    const ERR: &str = "E_POINTER_SLOT_PROFILE";
    const LIMIT: usize = 32;
    fn id(p: &mut Parser<'_>) -> Result<String, String> {
        let Token::Word(word) = p.current else {
            return Err(ERR.into());
        };
        if word.is_empty()
            || !word.as_bytes()[0].is_ascii_lowercase()
            || !word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || matches!(
                word,
                "pub"
                    | "fnc"
                    | "main"
                    | "let"
                    | "mut"
                    | "val"
                    | "int"
                    | "ref"
                    | "deref"
                    | "unref"
                    | "null"
                    | "true"
                    | "false"
                    | "to"
                    | "empty"
                    | "return"
                    | "await"
                    | "suspends"
                    | "rt"
                    | "if"
                    | "else"
                    | "end"
                    | "actor"
                    | "class"
                    | "struct"
                    | "define"
                    | "new"
                    | "copy"
                    | "borrow"
                    | "drop"
                    | "take"
                    | "share"
                    | "freeze"
                    | "weak"
                    | "pin"
                    | "while"
                    | "for"
                    | "task"
                    | "select"
                    | "defer"
                    | "recover"
                    | "throw"
                    | "raise"
                    | "panic"
                    | "trap"
            )
        {
            return Err(ERR.into());
        }
        p.name()
    }
    fn literal(p: &mut Parser<'_>) -> Result<Expr, String> {
        let Token::Number(n) = p.current else {
            return Err(ERR.into());
        };
        if !n.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ERR.into());
        }
        let value = n.parse::<i64>().map_err(|_| ERR.to_owned())?;
        p.next()?;
        Ok(Expr::Literal(value))
    }
    for token in [
        Token::Word("pub"),
        Token::Word("fnc"),
        Token::Word("main"),
        Token::Punct(b'('),
        Token::Punct(b')'),
        Token::Punct(b':'),
        Token::Word("int"),
        Token::Punct(b'{'),
    ] {
        p.expect(token)?;
    }
    let mut locals = Vec::new();
    let mut values = std::collections::BTreeMap::<String, usize>::new();
    let mut owners = std::collections::BTreeMap::<String, usize>::new();
    p.expect(Token::Word("let"))?;
    while p.current != Token::Word("mut") {
        if owners.len() >= 16 {
            return Err(ERR.into());
        }
        let name = id(&mut p)?;
        if values.contains_key(&name) {
            return Err(ERR.into());
        }
        p.expect(Token::Punct(b':'))?;
        p.expect(Token::Word("int"))?;
        p.expect(Token::Punct(b'='))?;
        let value = literal(&mut p)?;
        p.expect(Token::Punct(b';'))?;
        owners.insert(name.clone(), locals.len());
        values.insert(name, locals.len());
        locals.push(value);
        p.expect(Token::Word("let"))?;
    }
    for token in [
        Token::Word("mut"),
        Token::Word("RawPointer"),
        Token::Punct(b'<'),
        Token::Word("int"),
        Token::Punct(b'>'),
    ] {
        p.expect(token)?;
    }
    let slot = id(&mut p)?;
    if values.contains_key(&slot) {
        return Err(ERR.into());
    }
    for token in [
        Token::Punct(b'='),
        Token::Word("RawPointer"),
        Token::Punct(b'.'),
        Token::Word("empty"),
        Token::Punct(b'<'),
        Token::Word("int"),
        Token::Punct(b'>'),
        Token::Punct(b'('),
        Token::Punct(b')'),
        Token::Punct(b';'),
    ] {
        p.expect(token)?;
    }
    let mut bound = None;
    let mut ops = 0;
    while p.current != Token::Word("return") {
        ops += 1;
        if ops > LIMIT {
            return Err(ERR.into());
        }
        if p.take(Token::Word("ref!"))? {
            if bound.is_some() || id(&mut p)? != slot {
                return Err(ERR.into());
            }
            p.expect(Token::Word("to"))?;
            let owner = id(&mut p)?;
            bound = Some(*owners.get(&owner).ok_or(ERR)?);
        } else if p.take(Token::Word("val"))? {
            let read = id(&mut p)?;
            if read == slot || values.contains_key(&read) {
                return Err(ERR.into());
            }
            p.expect(Token::Punct(b'='))?;
            p.expect(Token::Word("deref!"))?;
            if id(&mut p)? != slot {
                return Err(ERR.into());
            }
            let owner = bound.ok_or(ERR)?;
            values.insert(read, locals.len());
            locals.push(Expr::Local(owner));
        } else if p.take(Token::Word("unref!"))? {
            if id(&mut p)? != slot || bound.take().is_none() {
                return Err(ERR.into());
            }
        } else {
            return Err(ERR.into());
        }
        p.expect(Token::Punct(b';'))?;
    }
    if bound.is_some() {
        return Err(ERR.into());
    }
    p.expect(Token::Word("return"))?;
    let scalar = |p: &mut Parser<'_>| -> Result<Expr, String> {
        if matches!(p.current, Token::Number(_)) {
            return literal(p);
        }
        let name = id(p)?;
        Ok(Expr::Local(*values.get(&name).ok_or(ERR)?))
    };
    let mut result = scalar(&mut p)?;
    let mut links = 0;
    while matches!(p.current, Token::Punct(b'+' | b'-')) {
        links += 1;
        if links >= LIMIT {
            return Err(ERR.into());
        }
        let add = p.take(Token::Punct(b'+'))?;
        if !add {
            p.expect(Token::Punct(b'-'))?;
        }
        let rhs = scalar(&mut p)?;
        result = if add {
            Expr::Add(Box::new(result), Box::new(rhs))
        } else {
            Expr::Sub(Box::new(result), Box::new(rhs))
        };
    }
    p.expect(Token::Punct(b';'))?;
    p.expect(Token::Punct(b'}'))?;
    p.expect(Token::End)?;
    validate_ast_depth(&result)?;
    Ok(Program {
        parameters: vec![],
        locals,
        result,
        trace_steps: vec![],
    })
}

// Closed straight-line i64 transfer pilot. Every update creates a fresh
// SSA local; source reads refer to the slot visible before the update.
// No owner handles, storage mutation, aliasing or control flow is admitted.
fn parse_scalar_binding_transfer(text: &str) -> Result<Program, String> {
    const ERR: &str = "E_BINDING_TRANSFER_PROFILE";
    let mut p = Parser::new(text)?;
    p.take(Token::Word("pub"))?;
    for token in [
        Token::Word("fnc"),
        Token::Word("main"),
        Token::Punct(b'('),
        Token::Punct(b')'),
        Token::Punct(b':'),
        Token::Word("int"),
        Token::Punct(b'{'),
    ] {
        p.expect(token)?;
    }
    fn name(p: &mut Parser<'_>) -> Result<String, String> {
        let Token::Word(word) = p.current else {
            return Err(ERR.into());
        };
        if !word.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            || !word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || is_java_v1_reserved_parameter_name(word)
            || matches!(
                word,
                "set"
                    | "main"
                    | "int"
                    | "bool"
                    | "boolean"
                    | "seq"
                    | "sync"
                    | "yield"
                    | "ref"
                    | "deref"
                    | "unref"
                    | "drop"
                    | "move"
                    | "pin"
                    | "freeze"
                    | "weak"
                    | "share"
                    | "borrow"
                    | "copy"
                    | "take"
            )
        {
            return Err(ERR.into());
        }
        p.name()
    }
    fn scalar(
        p: &mut Parser<'_>,
        slots: &std::collections::BTreeMap<String, usize>,
    ) -> Result<Expr, String> {
        if let Token::Number(n) = p.current {
            let value = integer_digits(n)?
                .parse::<i64>()
                .map_err(|_| ERR.to_owned())?;
            p.next()?;
            return p.node(Expr::Literal(value));
        }
        let source = name(p)?;
        p.node(Expr::Local(*slots.get(&source).ok_or(ERR)?))
    }
    fn sum(
        p: &mut Parser<'_>,
        slots: &std::collections::BTreeMap<String, usize>,
    ) -> Result<Expr, String> {
        let mut result = scalar(p, slots)?;
        for _ in 0..MAX_LOCALS {
            if !matches!(p.current, Token::Punct(b'+' | b'-')) {
                return Ok(result);
            }
            let add = p.take(Token::Punct(b'+'))?;
            if !add {
                p.expect(Token::Punct(b'-'))?;
            }
            let right = scalar(p, slots)?;
            result = p.node(if add {
                Expr::Add(Box::new(result), Box::new(right))
            } else {
                Expr::Sub(Box::new(result), Box::new(right))
            })?;
        }
        Err(ERR.into())
    }
    let mut slots = std::collections::BTreeMap::<String, usize>::new();
    let mut locals = Vec::new();
    let mut saw_arrow = false;
    while p.current != Token::Word("return") {
        if locals.len() >= MAX_LOCALS {
            return Err(ERR.into());
        }
        let declaration = p.take(Token::Word("let"))?;
        if declaration {
            p.take(Token::Word("int"))?;
        } else {
            p.expect(Token::Word("set"))?;
        }
        let target = name(&mut p)?;
        if !declaration && !slots.contains_key(&target) {
            return Err(ERR.into());
        }
        // Canonical lexer emits a contiguous <- token; trivia and bullet
        // cannot manufacture an ownership transfer.
        let arrow = p.take(Token::Word("<-"))?;
        if declaration && !arrow && slots.contains_key(&target) {
            return Err(format!(
                "E_BINDING_REDECLARATION: '{target}' already has a source binding in this straight-line SSA profile"
            ));
        }
        if arrow {
            saw_arrow = true;
        } else if !declaration {
            return Err(old_write(&target));
        } else {
            p.expect(Token::Punct(b'='))?;
        }
        let rhs = sum(&mut p, &slots)?;
        if arrow
            && !declaration
            && matches!(&rhs, Expr::Local(slot) if Some(slot) == slots.get(&target))
        {
            return Err(ERR.into());
        }
        validate_ast_depth(&rhs)?;
        p.expect(Token::Punct(b';'))?;
        slots.insert(target, locals.len());
        locals.push(rhs);
    }
    if !saw_arrow {
        return Err(ERR.into());
    }
    p.expect(Token::Word("return"))?;
    let result = sum(&mut p, &slots)?;
    p.expect(Token::Punct(b';'))?;
    p.expect(Token::Punct(b'}'))?;
    p.expect(Token::End)?;
    validate_ast_depth(&result)?;
    Ok(Program {
        parameters: vec![],
        locals,
        result,
        trace_steps: vec![],
    })
}

// Exact compiler-owned common-source #164 catalog; no runtime I/O.
const MEASURE_SOURCE: &str = include_str!("../stdlib/core/measure.atto");
fn requests_measure_prelude(text: &str) -> Result<bool, String> {
    let mut p = Parser::new(text)?;
    for word in ["pub", "fnc", "main"] {
        if p.current != Token::Word(word) {
            return Ok(false);
        }
        p.next()?;
    }
    if p.current != Token::Punct(b'(') {
        return Ok(false);
    }
    let known = |prefix: &str, name: &str| {
        MEASURE_SOURCE.lines().any(|line| {
            line.strip_prefix(prefix).is_some_and(|rest| {
                rest.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                    .next()
                    == Some(name)
            })
        })
    };
    // Bounded rolling lexer window. The parser is still authoritative.
    let mut window = Vec::new();
    let mut ends = Vec::new();
    let mut count = 0usize;
    while p.current != Token::End {
        count += 1;
        if count > 8192 {
            return Ok(false);
        }
        window.push(p.current);
        ends.push(p.pos);
        if window.len() == 4 {
            if let [
                Token::Number(_),
                Token::Punct(b'<'),
                Token::Word(name),
                Token::Punct(b'>'),
            ] = window.as_slice()
                && ends[0] + 1 == ends[1]
                && known("define unit ", name)
            {
                return Ok(true);
            }
            if let [
                Token::Word("val"),
                Token::Word(name),
                Token::Word(_),
                Token::Punct(b'='),
            ] = window.as_slice()
                && known("type ", name)
            {
                return Ok(true);
            }
            if let [
                Token::Word("val"),
                Token::Word(_),
                Token::Punct(b':'),
                Token::Word(name),
            ] = window.as_slice()
                && known("type ", name)
            {
                return Ok(true);
            }
            window.remove(0);
            ends.remove(0);
        }
        p.next()?;
    }
    Ok(false)
}

// Token-authenticated selection: only standalone main with initial const
// bindings and a leading result head. Ordinary source keeps its parser.
fn leading_lambda_ahead(text: &str) -> Result<bool, String> {
    let mut p = Parser::new(text)?;
    for token in [
        Token::Word("pub"),
        Token::Word("fnc"),
        Token::Word("main"),
        Token::Punct(b'('),
        Token::Punct(b')'),
        Token::Punct(b':'),
        Token::Word("int"),
        Token::Punct(b'{'),
    ] {
        if !p.take(token)? {
            return Ok(false);
        }
    }
    for _ in 0..=8 {
        if !p.take(Token::Word("const"))? || !matches!(p.current, Token::Word(_)) {
            return Ok(false);
        }
        p.next()?;
        if !p.take(Token::Punct(b'='))? {
            return Ok(false);
        }
        if p.current == Token::Punct(b'<') {
            return Ok(true);
        }
        if p.take(Token::Word("int"))? {
            return Ok(p.current == Token::Word("•"));
        }
        p.take(Token::Punct(b'-'))?;
        if !matches!(p.current, Token::Number(_)) {
            return Ok(false);
        }
        p.next()?;
        if !p.take(Token::Punct(b';'))? {
            return Ok(false);
        }
    }
    Ok(false)
}

fn parse_leading_scalar_lambda(text: &str) -> Result<Program, String> {
    const ERR: &str = "E_LEADING_LAMBDA_PROFILE";
    type Scope = std::collections::BTreeMap<String, usize>;
    fn binding(p: &mut Parser<'_>) -> Result<String, String> {
        let Token::Word(n) = p.current else {
            return Err(ERR.into());
        };
        if !n.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || is_java_v1_reserved_parameter_name(n)
            || matches!(
                n,
                "main"
                    | "int"
                    | "bool"
                    | "boolean"
                    | "self"
                    | "arguments"
                    | "set"
                    | "match"
                    | "end"
                    | "const"
                    | "val"
                    | "let"
                    | "return"
                    | "fnc"
                    | "pub"
                    | "true"
                    | "false"
                    | "ref"
                    | "deref"
                    | "unref"
            )
        {
            return Err(ERR.into());
        }
        p.name()
    }
    fn literal(p: &mut Parser<'_>, negative: bool) -> Result<Expr, String> {
        let Token::Number(n) = p.current else {
            return Err(ERR.into());
        };
        let digits = integer_digits(n)?;
        let value = if negative {
            format!("-{digits}").parse::<i64>()
        } else {
            digits.parse::<i64>()
        }
        .map_err(|_| ERR.to_owned())?;
        p.next()?;
        p.node(Expr::Literal(value))
    }
    fn scalar(
        p: &mut Parser<'_>,
        scope: &Scope,
        budget: &mut usize,
        min: u8,
        depth: usize,
    ) -> Result<Expr, String> {
        *budget += 1;
        if *budget > 128 || depth > 16 {
            return Err(ERR.into());
        }
        let mut left = if p.take(Token::Punct(b'('))? {
            let v = scalar(p, scope, budget, 0, depth + 1)?;
            p.expect(Token::Punct(b')'))?;
            v
        } else if p.take(Token::Punct(b'-'))? {
            if matches!(p.current,Token::Number(n) if integer_digits(n).is_ok_and(|s|s.parse::<u64>().ok()==Some(1u64<<63)))
            {
                literal(p, true)?
            } else {
                let v = scalar(p, scope, budget, 30, depth + 1)?;
                p.node(Expr::Neg(Box::new(v)))?
            }
        } else if matches!(p.current, Token::Number(_)) {
            literal(p, false)?
        } else {
            let n = binding(p)?;
            p.node(Expr::Local(*scope.get(&n).ok_or(ERR)?))?
        };
        loop {
            let (op, prec) = match p.current {
                Token::Punct(b'*') => (b'*', 20),
                Token::Punct(b'+') => (b'+', 10),
                Token::Punct(b'-') => (b'-', 10),
                _ => return Ok(left),
            };
            if prec < min {
                return Ok(left);
            }
            *budget += 1;
            if *budget > 128 {
                return Err(ERR.into());
            }
            p.next()?;
            let right = scalar(p, scope, budget, prec + 1, depth + 1)?;
            left = p.node(match op {
                b'*' => Expr::Mul(Box::new(left), Box::new(right)),
                b'+' => Expr::Add(Box::new(left), Box::new(right)),
                _ => Expr::Sub(Box::new(left), Box::new(right)),
            })?;
        }
    }
    let mut p = Parser::new(text)?;
    for token in [
        Token::Word("pub"),
        Token::Word("fnc"),
        Token::Word("main"),
        Token::Punct(b'('),
        Token::Punct(b')'),
        Token::Punct(b':'),
        Token::Word("int"),
        Token::Punct(b'{'),
    ] {
        p.expect(token)?;
    }
    let mut locals = Vec::new();
    let mut captures = Vec::<(String, usize)>::new();
    let callable = loop {
        p.expect(Token::Word("const"))?;
        let n = binding(&mut p)?;
        if captures.iter().any(|(name, _)| name == &n) {
            return Err(ERR.into());
        }
        p.expect(Token::Punct(b'='))?;
        if p.take(Token::Punct(b'<'))? {
            p.expect(Token::Word("int"))?;
            p.expect(Token::Punct(b'>'))?;
            break n;
        }
        if p.take(Token::Word("int"))? {
            p.expect(Token::Word("•"))?;
            break n;
        }
        if captures.len() >= 8 {
            return Err(ERR.into());
        }
        let negative = p.take(Token::Punct(b'-'))?;
        let value = literal(&mut p, negative)?;
        p.expect(Token::Punct(b';'))?;
        captures.push((n, locals.len()));
        locals.push(value);
    };
    let mut scope = Scope::new();
    let mut arity = 0;
    let pipe_end = p.pos;
    p.expect(Token::Punct(b'|'))?;
    if p.current == Token::Punct(b'|') && p.pos == pipe_end + 1 {
        p.next()?;
    } else {
        loop {
            let n = if p.take(Token::Word("int"))? {
                binding(&mut p)?
            } else {
                let n = binding(&mut p)?;
                p.expect(Token::Punct(b':'))?;
                p.expect(Token::Word("int"))?;
                n
            };
            if arity >= 8 || scope.insert(n, arity).is_some() {
                return Err(ERR.into());
            }
            arity += 1;
            if !p.take(Token::Punct(b','))? {
                break;
            }
        }
        p.expect(Token::Punct(b'|'))?;
    }
    // Canonical scalar lexer splits ->; require adjacent source bytes.
    let dash_end = p.pos;
    p.expect(Token::Punct(b'-'))?;
    if p.current != Token::Punct(b'>') || p.pos != dash_end + 1 {
        return Err(ERR.into());
    }
    p.next()?;
    let block = p.take(Token::Punct(b'{'))?;
    if block {
        p.expect(Token::Word("return"))?;
    }
    let mut hidden = Vec::new();
    for (n, index) in captures {
        if let std::collections::btree_map::Entry::Vacant(e) = scope.entry(n) {
            let slot = arity + hidden.len();
            if slot >= 8 {
                return Err(ERR.into());
            }
            e.insert(slot);
            hidden.push(p.node(Expr::Local(index))?);
        }
    }
    let body = scalar(&mut p, &scope, &mut 0, 0, 0)?;
    if block {
        p.expect(Token::Punct(b';'))?;
        p.expect(Token::Punct(b'}'))?;
    }
    p.expect(Token::Punct(b';'))?;
    p.expect(Token::Word("return"))?;
    // Compose direct scoped calls without substituting argument expressions:
    // the native frame emitter evaluates even unused arguments before entry.
    struct Terminal<'a> {
        callable: &'a str,
        arity: usize,
        hidden: &'a [Expr],
        body: &'a Expr,
        budget: usize,
        calls: usize,
    }
    impl Terminal<'_> {
        fn parse(&mut self, p: &mut Parser<'_>, min: u8, depth: usize) -> Result<Expr, String> {
            self.budget += 1;
            if self.budget > 128 || depth > 16 {
                return Err(ERR.into());
            }
            let mut left = if p.take(Token::Punct(b'('))? {
                let value = self.parse(p, 0, depth + 1)?;
                p.expect(Token::Punct(b')'))?;
                value
            } else {
                if binding(p)? != self.callable {
                    return Err(ERR.into());
                }
                self.calls += 1;
                if self.calls > 16 {
                    return Err(ERR.into());
                }
                p.expect(Token::Punct(b'('))?;
                let mut args = Vec::new();
                for i in 0..self.arity {
                    if i != 0 {
                        p.expect(Token::Punct(b','))?;
                    }
                    args.push(scalar(p, &Scope::new(), &mut self.budget, 0, 0)?);
                }
                p.expect(Token::Punct(b')'))?;
                args.extend_from_slice(self.hidden);
                p.node(Expr::ScopedCall(args, vec![], Box::new(self.body.clone())))?
            };
            loop {
                let (op, prec) = match p.current {
                    Token::Punct(b'*') => (b'*', 20),
                    Token::Punct(b'+') => (b'+', 10),
                    Token::Punct(b'-') => (b'-', 10),
                    _ => return Ok(left),
                };
                if prec < min {
                    return Ok(left);
                }
                self.budget += 1;
                if self.budget > 128 {
                    return Err(ERR.into());
                }
                p.next()?;
                let right = self.parse(p, prec + 1, depth + 1)?;
                left = p.node(match op {
                    b'*' => Expr::Mul(Box::new(left), Box::new(right)),
                    b'+' => Expr::Add(Box::new(left), Box::new(right)),
                    _ => Expr::Sub(Box::new(left), Box::new(right)),
                })?;
            }
        }
    }
    let result = Terminal {
        callable: &callable,
        arity,
        hidden: &hidden,
        body: &body,
        budget: 0,
        calls: 0,
    }
    .parse(&mut p, 0, 0)?;
    p.expect(Token::Punct(b';'))?;
    p.expect(Token::Punct(b'}'))?;
    p.expect(Token::End)?;
    validate_ast_depth(&result)?;
    Ok(Program {
        parameters: vec![],
        locals,
        result,
        trace_steps: vec![],
    })
}

#[cfg(test)]
mod leading_scalar_lambda_tests {
    use super::*;
    #[test]
    fn typed_scalar_frame_and_shadowing() {
        let p=parse("pub fnc main(): int { const offset = 2; const f = int • |int x| -> x + offset; return f(40); }").unwrap();
        assert_eq!(p.locals, vec![Expr::Literal(2)]);
        assert_eq!(
            p.result,
            Expr::ScopedCall(
                vec![Expr::Literal(40), Expr::Local(0)],
                vec![],
                Box::new(Expr::Add(
                    Box::new(Expr::Local(0)),
                    Box::new(Expr::Local(1))
                ))
            )
        );
        let p = parse(
            "pub fnc main(): int { const x = 99; const f = <int> |int x| -> x; return f(42); }",
        )
        .unwrap();
        assert_eq!(
            p.result,
            Expr::ScopedCall(vec![Expr::Literal(42)], vec![], Box::new(Expr::Local(0)))
        );
    }
    #[test]
    fn repeated_calls_and_unused_argument_arithmetic_keep_scoped_frames() {
        for prefix in ["<int>", "int •"] {
            let program = parse(&format!(
                "pub fnc main(): int {{ const f = {prefix} |int x| -> x; return f(3)+f(2)*f(13); }}"
            ))
            .unwrap();
            let frame =
                |n| Expr::ScopedCall(vec![Expr::Literal(n)], vec![], Box::new(Expr::Local(0)));
            assert_eq!(
                program.result,
                Expr::Add(
                    Box::new(frame(3)),
                    Box::new(Expr::Mul(Box::new(frame(2)), Box::new(frame(13))))
                )
            );
            let program=parse(&format!("pub fnc main(): int {{ const f = {prefix} |int x,int y| -> x; return f(42,9223372036854775807+1); }}")).unwrap();
            assert_eq!(
                program.result,
                Expr::ScopedCall(
                    vec![
                        Expr::Literal(42),
                        Expr::Add(
                            Box::new(Expr::Literal(i64::MAX)),
                            Box::new(Expr::Literal(1))
                        )
                    ],
                    vec![],
                    Box::new(Expr::Local(0))
                )
            );
            for terminal in ["f(1)+other(2)", "f(1)+f()", "f(f(1))", "f(1)+f(true)"] {
                assert!(parse(&format!("pub fnc main(): int {{ const f = {prefix} |int x| -> x; return {terminal}; }}")).is_err(),"{terminal}");
            }
        }
    }
    #[test]
    fn malformed_and_escaping_heads_are_denied() {
        for s in [
            "const f = <int> x -> x; return f(42);",
            "const f = int • |int x| : int -> x; return f(42);",
            "const f = <int> |int x| -> x; return f;",
            "const f = <int> |int x| -> x; return f();",
            "const f = <int> |int x| -> x+missing; return f(42);",
            "const f = <int> |int x| - > x; return f(42);",
            "const f = <int> | | -> 42; return f();",
        ] {
            assert!(
                parse(&format!("pub fnc main(): int {{ {s} }}")).is_err(),
                "{s}"
            );
        }
    }
}

// Scalar replacement of one pure factory and its direct-call-only results.
// This complete grammar is an optional isolated lane, never a general callable ABI.
fn parse_inline_factory(text: &str) -> Result<Program, String> {
    const ERR: &str = "E_INLINE_FACTORY_PROFILE";
    type Scope = std::collections::BTreeMap<String, usize>;
    fn binding(p: &mut Parser<'_>) -> Result<String, String> {
        let Token::Word(n) = p.current else {
            return Err(ERR.into());
        };
        if !n.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || is_java_v1_reserved_parameter_name(n)
            || matches!(
                n,
                "main"
                    | "int"
                    | "bool"
                    | "boolean"
                    | "self"
                    | "arguments"
                    | "set"
                    | "match"
                    | "end"
                    | "const"
                    | "val"
                    | "let"
                    | "return"
                    | "fnc"
                    | "pub"
                    | "true"
                    | "false"
                    | "ref"
                    | "deref"
                    | "unref"
            )
        {
            return Err(ERR.into());
        }
        p.name()
    }
    fn literal(p: &mut Parser<'_>, negative: bool) -> Result<Expr, String> {
        let Token::Number(n) = p.current else {
            return Err(ERR.into());
        };
        let digits = integer_digits(n)?;
        let value = if negative {
            format!("-{digits}").parse::<i64>()
        } else {
            digits.parse::<i64>()
        }
        .map_err(|_| ERR.to_owned())?;
        p.next()?;
        p.node(Expr::Literal(value))
    }
    fn scalar(
        p: &mut Parser<'_>,
        scope: &Scope,
        budget: &mut usize,
        min: u8,
        depth: usize,
    ) -> Result<Expr, String> {
        *budget += 1;
        if *budget > 128 || depth > 16 {
            return Err(ERR.into());
        }
        let mut left = if p.take(Token::Punct(b'('))? {
            let v = scalar(p, scope, budget, 0, depth + 1)?;
            p.expect(Token::Punct(b')'))?;
            v
        } else if p.take(Token::Punct(b'-'))? {
            if matches!(p.current,Token::Number(n) if integer_digits(n).is_ok_and(|s|s.parse::<u64>().ok()==Some(1u64<<63)))
            {
                literal(p, true)?
            } else {
                let v = scalar(p, scope, budget, 30, depth + 1)?;
                p.node(Expr::Neg(Box::new(v)))?
            }
        } else if matches!(p.current, Token::Number(_)) {
            literal(p, false)?
        } else {
            let n = binding(p)?;
            p.node(Expr::Local(*scope.get(&n).ok_or(ERR)?))?
        };
        loop {
            let (op, prec) = match p.current {
                Token::Punct(b'*') => (b'*', 20),
                Token::Punct(b'+') => (b'+', 10),
                Token::Punct(b'-') => (b'-', 10),
                _ => return Ok(left),
            };
            if prec < min {
                return Ok(left);
            }
            *budget += 1;
            if *budget > 128 {
                return Err(ERR.into());
            }
            p.next()?;
            let right = scalar(p, scope, budget, prec + 1, depth + 1)?;
            left = p.node(match op {
                b'*' => Expr::Mul(Box::new(left), Box::new(right)),
                b'+' => Expr::Add(Box::new(left), Box::new(right)),
                _ => Expr::Sub(Box::new(left), Box::new(right)),
            })?;
        }
    }

    fn arrow(p: &mut Parser<'_>) -> Result<(), String> {
        let at = p.pos;
        p.expect(Token::Punct(b'-'))?;
        if p.current != Token::Punct(b'>') || p.pos != at + 1 {
            return Err(ERR.into());
        }
        p.next()
    }
    let mut p = Parser::new(text)?;
    p.expect(Token::Word("fnc"))?;
    let factory = binding(&mut p)?;
    p.expect(Token::Punct(b'('))?;
    let mut names = Vec::new();
    loop {
        p.expect(Token::Word("int"))?;
        let n = binding(&mut p)?;
        if names.len() >= 7 || names.contains(&n) {
            return Err(ERR.into());
        }
        names.push(n);
        if !p.take(Token::Punct(b','))? {
            break;
        }
    }
    for t in [
        Token::Punct(b')'),
        Token::Punct(b':'),
        Token::Word("fnc"),
        Token::Punct(b'('),
        Token::Word("int"),
        Token::Punct(b')'),
    ] {
        p.expect(t)?;
    }
    arrow(&mut p)?;
    for t in [
        Token::Word("int"),
        Token::Punct(b'{'),
        Token::Word("return"),
        Token::Punct(b'|'),
    ] {
        p.expect(t)?;
    }
    // Contextual int formal, with optional explicit int spelling.
    let typed = p.take(Token::Word("int"))?;
    let arg = binding(&mut p)?;
    if !typed && p.take(Token::Punct(b':'))? {
        p.expect(Token::Word("int"))?;
    }
    p.expect(Token::Punct(b'|'))?;
    if p.take(Token::Punct(b':'))? {
        p.expect(Token::Word("int"))?;
    }
    arrow(&mut p)?;
    let mut scope = Scope::new();
    // The invocation argument is the first slot, captures are independent
    // immutable locals of the caller. Shadowing resolves to the argument.
    for (i, n) in names.iter().enumerate() {
        scope.insert(n.clone(), i + 1);
    }
    scope.insert(arg, 0);
    let body = scalar(&mut p, &scope, &mut 0, 0, 0)?;
    p.expect(Token::Punct(b';'))?;
    p.expect(Token::Punct(b'}'))?;
    for t in [
        Token::Word("pub"),
        Token::Word("fnc"),
        Token::Word("main"),
        Token::Punct(b'('),
        Token::Punct(b')'),
        Token::Punct(b':'),
        Token::Word("int"),
        Token::Punct(b'{'),
    ] {
        p.expect(t)?;
    }
    let mut slots = std::collections::BTreeMap::<String, Vec<Expr>>::new();
    let mut locals = Vec::new();
    let mut budget = 0;
    while p.take(Token::Word("val"))? {
        let n = binding(&mut p)?;
        if n == factory || slots.contains_key(&n) || slots.len() >= 8 {
            return Err(ERR.into());
        }
        p.expect(Token::Punct(b'='))?;
        if binding(&mut p)? != factory {
            return Err(ERR.into());
        }
        p.expect(Token::Punct(b'('))?;
        let mut captures = Vec::new();
        for i in 0..names.len() {
            if i != 0 {
                p.expect(Token::Punct(b','))?;
            }
            // Evaluate every argument exactly once, at the definition site,
            // even if the returned callback does not reference it.
            let value = scalar(&mut p, &Scope::new(), &mut budget, 0, 0)?;
            validate_ast_depth(&value)?;
            captures.push(p.node(Expr::Local(locals.len()))?);
            locals.push(value);
        }
        p.expect(Token::Punct(b')'))?;
        p.expect(Token::Punct(b';'))?;
        slots.insert(n, captures);
    }
    if slots.is_empty() {
        return Err(ERR.into());
    }
    p.expect(Token::Word("return"))?;
    fn terminal(
        p: &mut Parser<'_>,
        slots: &std::collections::BTreeMap<String, Vec<Expr>>,
        body: &Expr,
        budget: &mut usize,
        calls: &mut usize,
        min: u8,
        depth: usize,
    ) -> Result<Expr, String> {
        *budget += 1;
        if *budget > 128 || depth > 16 {
            return Err(ERR.into());
        }
        let mut left = if p.take(Token::Punct(b'('))? {
            let v = terminal(p, slots, body, budget, calls, 0, depth + 1)?;
            p.expect(Token::Punct(b')'))?;
            v
        } else if p.take(Token::Punct(b'-'))? {
            if matches!(p.current,Token::Number(n) if integer_digits(n).is_ok_and(|s|s.parse::<u64>().ok()==Some(1u64<<63)))
            {
                literal(p, true)?
            } else {
                let v = terminal(p, slots, body, budget, calls, 30, depth + 1)?;
                p.node(Expr::Neg(Box::new(v)))?
            }
        } else if matches!(p.current, Token::Number(_)) {
            literal(p, false)?
        } else {
            let n = binding(p)?;
            let hidden = slots.get(&n).ok_or(ERR)?;
            *calls += 1;
            if *calls > 16 {
                return Err(ERR.into());
            }
            p.expect(Token::Punct(b'('))?;
            // Nested direct invocations evaluate in the caller scope.
            // Share the terminal depth, node and call limits across the tree.
            let arg = terminal(p, slots, body, budget, calls, 0, depth + 1)?;
            p.expect(Token::Punct(b')'))?;
            let mut args = vec![arg];
            args.extend_from_slice(hidden);
            p.node(Expr::ScopedCall(args, vec![], Box::new(body.clone())))?
        };
        loop {
            let (op, prec) = match p.current {
                Token::Punct(b'*') => (b'*', 20),
                Token::Punct(b'+') => (b'+', 10),
                Token::Punct(b'-') => (b'-', 10),
                _ => return Ok(left),
            };
            if prec < min {
                return Ok(left);
            }
            *budget += 1;
            if *budget > 128 {
                return Err(ERR.into());
            }
            p.next()?;
            let right = terminal(p, slots, body, budget, calls, prec + 1, depth + 1)?;
            left = p.node(match op {
                b'*' => Expr::Mul(Box::new(left), Box::new(right)),
                b'+' => Expr::Add(Box::new(left), Box::new(right)),
                _ => Expr::Sub(Box::new(left), Box::new(right)),
            })?;
        }
    }
    let mut calls = 0;
    let result = terminal(&mut p, &slots, &body, &mut 0, &mut calls, 0, 0)?;
    if calls == 0 {
        return Err(ERR.into());
    }
    p.expect(Token::Punct(b';'))?;
    p.expect(Token::Punct(b'}'))?;
    p.expect(Token::End)?;
    validate_ast_depth(&result)?;
    Ok(Program {
        parameters: vec![],
        locals,
        result,
        trace_steps: vec![],
    })
}

#[cfg(test)]
mod inline_factory_tests {
    use super::*;
    const FACTORY: &str = "fnc make_adder(int offset):fnc(int)->int{return |n|:int -> n+offset;}";
    #[test]
    fn independent_factory_slots() {
        let p=parse(&format!("{FACTORY} pub fnc main():int{{val a=make_adder(1);val b=make_adder(10);return a(21)+b(10);}}")).unwrap();
        assert_eq!(p.locals, vec![Expr::Literal(1), Expr::Literal(10)]);
        let body = Expr::Add(Box::new(Expr::Local(0)), Box::new(Expr::Local(1)));
        assert_eq!(
            p.result,
            Expr::Add(
                Box::new(Expr::ScopedCall(
                    vec![Expr::Literal(21), Expr::Local(0)],
                    vec![],
                    Box::new(body.clone())
                )),
                Box::new(Expr::ScopedCall(
                    vec![Expr::Literal(10), Expr::Local(1)],
                    vec![],
                    Box::new(body)
                ))
            )
        );
    }
    #[test]
    fn nested_calls_use_caller_slots_and_share_admission_limits() {
        let program = parse(&format!(
            "{FACTORY} pub fnc main():int{{val a=make_adder(1);val b=make_adder(2);return a(b(39));}}"
        )).unwrap();
        let body = Expr::Add(Box::new(Expr::Local(0)), Box::new(Expr::Local(1)));
        let inner = Expr::ScopedCall(
            vec![Expr::Literal(39), Expr::Local(1)],
            vec![],
            Box::new(body.clone()),
        );
        assert_eq!(
            program.result,
            Expr::ScopedCall(vec![inner, Expr::Local(0)], vec![], Box::new(body))
        );
        let too_deep = "a(".repeat(17) + "1" + &")".repeat(17);
        assert!(
            parse(&format!(
                "{FACTORY} pub fnc main():int{{val a=make_adder(1);return {too_deep};}}"
            ))
            .is_err()
        );
        let too_many = vec!["a(1)"; 17].join("+");
        assert!(
            parse(&format!(
                "{FACTORY} pub fnc main():int{{val a=make_adder(1);return {too_many};}}"
            ))
            .is_err()
        );
    }
    #[test]
    fn no_escape_or_unproved_effect() {
        for tail in [
            "val a=make_adder(1);return a;",
            "val a=make_adder(true);return a(41);",
            "val a=make_adder(1);return a(41,1);",
            "val a=make_adder(1);val b=a;return a(41);",
            "val a=make_adder(1);return a(other(41));",
            "val a=make_adder(1);return a(a());",
            "val a=make_adder(1);return other(41);",
        ] {
            assert!(
                parse(&format!("{FACTORY} pub fnc main():int{{{tail}}}")).is_err(),
                "{tail}"
            );
        }
    }
}

#[path = "frontend/value_recur.rs"]
mod value_recur;

// Give execution-domain admission precedence over unrelated scalar-subset
// errors (for example E_LET_UNSUPPORTED or an unsupported void entry header).
// This is a lexer-only pass: comments and quoted literals remain inert, and
// no AST, IR, JIT or native object is constructed.
fn preflight_execution_domains(text: &str) -> Result<(), String> {
    if !(text.contains("cpu")
        || text.contains("gpu")
        || text.contains("quantum")
        || text.contains("task")
        || text.contains("nb"))
    {
        return Ok(());
    }
    let mut scan = Parser::new(text)?;
    while scan.current != Token::End {
        scan.next()?;
    }
    Ok(())
}

#[path = "frontend/scalar_denotation.rs"]
mod scalar_denotation;

pub fn parse(text: &str) -> Result<Program, String> {
    validate_source_envelope(text)?;
    preflight_execution_domains(text)?;
    if text.contains("impl") {
        let p = Parser::new(text)?;
        if p.current == Token::Word("declare") && p.next_significant_word_is("class") {
            return p.grouped_getter(false);
        }
        if p.current == Token::Word("define") && p.next_significant_word_is("struct") {
            // An unrelated identifier or comment containing "impl" must
            // not take over ordinary struct diagnostics.
            if let Ok(program) = p.grouped_getter(true) {
                return Ok(program);
            }
        }
    }
    if let Ok(parser) = Parser::new(text)
        && parser.current == Token::Word("denote")
        && parser.next_significant_word_is("type")
    {
        return scalar_denotation::parse(parser);
    }
    if let Some(result) = value_recur::admit(text) {
        return result;
    }
    // Dispatch only after the ordinary lexer has authenticated the prefix.
    if let Ok(parser) = Parser::new(text)
        && parser.current == Token::Word("const")
        && parser.next_significant_word_is("Pattern")
    {
        return parser.finite_matcher_program();
    }
    // Token-authenticated complete grammar only; unadmitted forms preserve
    // the existing parser and its capability denials.
    if text.contains('|')
        && text.contains("fnc")
        && let Ok(program) = parse_inline_factory(text)
    {
        return Ok(program);
    }
    if (text.contains('<') || text.contains('•')) && leading_lambda_ahead(text).unwrap_or(false) {
        return parse_leading_scalar_lambda(text);
    }
    if requests_measure_prelude(text).unwrap_or(false) {
        let expanded = format!("{MEASURE_SOURCE}\n{text}");
        validate_source_envelope(&expanded)?;
        return quantity_scalar::parse_mode(Parser::new(&expanded)?, false);
    }
    // Text is merely a dispatch hint. Only the canonical lexer and complete
    // isolated grammar may authorize erasure. Failed attempts retain the
    // ordinary parser's existing fail-closed ownership diagnostics.
    if text.contains("RawPointer")
        && let Ok(program) = parse_reusable_slot(text)
    {
        return Ok(program);
    }
    // An arrow dispatch hint is not authority; the pilot checks the entire source.
    if text.contains("<-") {
        match parse_scalar_binding_transfer(text) {
            Ok(program) => return Ok(program),
            // This is a source-identity violation in the recognized transfer
            // profile, not a reason to retry through the older scalar parser.
            Err(error) if error.starts_with("E_BINDING_REDECLARATION:") => {
                return Err(error);
            }
            Err(_) => {}
        }
    }
    if let Some(result) = ordered_scalar_helpers::admit(text) {
        return result;
    }
    let parser = Parser::new(text)?;
    // A private function before main selects the existing bounded typed
    // helper grammar, not an unchecked retry after an authoritative denial.
    if parser.current == Token::Word("fnc")
        // Angle/bare prefixes are scalar entry headers, not helper names.
        // The authoritative program parser still checks the complete header.
        && !parser.next_significant_is(b'<')
        && !parser.next_significant_word_is("int")
        && !parser.next_significant_word_is("main")
        && !parser.next_significant_word_is("actor")
        && !parser.next_significant_word_is("isoactor")
    {
        return quantity_scalar::parse_plain_helpers(parser);
    }
    let original = parser.program();
    // Only a complete, independently typed closed Option program can enter
    // the fused scalar lowering. Preserve all ordinary parser denials otherwise.
    if original.is_err()
        && ((text.contains("trap!") && text.contains("match"))
            || (text.contains("trap")
                && text.contains("Option")
                && (text.contains("is_ok") || text.contains("is_err"))))
    {
        match closed_option::parse(text) {
            Ok(program) => return Ok(program),
            // Say why, instead of blaming the Option that surrounds it.
            Err(reason) if reason == INT_DIVISION => return Err(reason),
            Err(_) => {}
        }
    }
    // Preserve authoritative declaration/effect/export diagnostics. Refine
    // only generic grammar denials (or the specific unsupported Struct case).
    if !original.as_ref().is_err_and(|err| {
        err.starts_with("unexpected token")
            || err.starts_with("unbound or unsupported identifier")
            || err.starts_with("E_UNBOUND_LOCAL:")
            || err.starts_with("expected scalar expression")
            || err.starts_with("invalid character")
            || err.starts_with("DECL_KIND_UNSUPPORTED: struct")
            || err.starts_with("E_LET_UNSUPPORTED")
    }) {
        return original;
    }
    // The narrow scalar grammar must not hide unsupported collection syntax
    // behind an earlier local declaration. Candidate text only triggers a
    // bounded token scan; quotes and comments are handled by the lexer.
    if text.contains("Map")
        || text.contains("Entry")
        || text.contains("Record")
        || text.contains("=>")
        || text.contains('[')
    {
        let mut scan = Parser::new(text)?;
        let mut previous = Token::End;
        while scan.current != Token::End {
            // A visibility qualifier pub[...] is not an indexed expression.
            if scan.current == Token::Punct(b'[') && previous != Token::Word("pub") {
                return Err("E_UNSUPPORTED_INDEX_WRITE: indexed Record/Map/Struct access requires checked target typing and guest lowering".into());
            }
            previous = scan.current;
            scan.next()?;
        }
    }
    original
}

#[cfg(test)]
mod attached_struct_target_tests {
    use super::parse;
    const GROUPED: &str = "type Point = struct { int x; int y; } with { constructor(int x, int y) { self.x = x; self.y = y; } mtd int • sum() { return self.x + self.y; } mtd int <- product() { return self.x * self.y; } mtd is_origin() : bool { return self.x == 0 && self.y == 0; } } pub fnc main():int { return 0; }";
    #[test]
    fn attached_struct_headers_are_checked_but_never_emitted() {
        let chained = GROUPED
            .replace("} with { constructor", "} with constructor")
            .replace("} mtd", "} with mtd")
            .replace("} } pub fnc", "} pub fnc");
        for source in [
            GROUPED.to_owned(),
            chained.clone(),
            GROUPED
                .replace("type Point = struct", "define struct Point")
                .replace("is_origin() : bool", "is_origin() -> bool"),
            chained
                .replace("type Point = struct", "define struct Point")
                .replace("is_origin() : bool", "is_origin() -> bool"),
            GROUPED.replace("int • sum()", "sum():int"),
            GROUPED.replace("int <- product()", "int • product()"),
            GROUPED.replace("is_origin() : bool", "bool <- is_origin()"),
            GROUPED.replace(
                "mtd int • sum()",
                "mut mtd shift(int n):void { self.x = n; } mtd int • sum()",
            ),
        ] {
            let err = parse(&source).expect_err("must fail closed");
            assert!(err.contains("E_STRUCT_WITH_NATIVE_UNSUPPORTED"), "{err}");
        }
    }
    #[test]
    fn invalid_attachments_do_not_reach_value_gate() {
        for (source, code) in [
            (
                GROUPED.replace("is_origin() : bool", "bool * is_origin()"),
                "E_STRUCT_WITH_SYNTAX",
            ),
            (
                GROUPED.replace("int <- product()", "int <- sum()"),
                "E_STRUCT_WITH_DUPLICATE",
            ),
            (
                GROUPED
                    .replace("type Point = struct", "define struct Point")
                    .replace("int <- product()", "sum() -> int"),
                "E_STRUCT_WITH_DUPLICATE",
            ),
            (
                GROUPED.replace("int y;", "int x;"),
                "E_STRUCT_WITH_DUPLICATE",
            ),
            (
                GROUPED.replace("constructor(int x, int y)", "mut constructor(int x, int y)"),
                "E_STRUCT_WITH_SYNTAX",
            ),
        ] {
            let err = parse(&source).expect_err("must reject invalid header");
            assert!(err.contains(code), "{err}");
        }
        assert!(
            parse("/* type Point = struct { int x; } with {} */ pub fnc main():int { return 42; }")
                .is_ok()
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn unicode_scalar_identifiers_are_distinct_and_resolve() {
        let source =
            "pub fnc main(int Φ, int φ, int 数量, int 𠮷): int { return Φ + φ + 数量 + 𠮷; }";
        let ascii = "pub fnc main(int a, int b, int c, int d): int { return a + b + c + d; }";
        assert!(super::parse(source).is_ok());
        assert_eq!(
            format!("{:?}", super::parse(source).unwrap().result),
            format!("{:?}", super::parse(ascii).unwrap().result)
        );
        for source in [
            "pub fnc main(): int { return 未定義; }",
            "pub fnc main(int ρ, int ρ): int { return ρ; }",
            "pub fnc main(): int { return 42; } // \u{202e}",
        ] {
            assert!(super::parse(source).is_err(), "{source}");
        }
        assert!(
            super::parse(
                "pub fnc main(): int { val int 価格 = 20; val int 價格 = 22; return 価格 + 價格; }"
            )
            .is_ok()
        );
    }

    #[test]
    fn strict_refinement_admission() {
        let pre = "type Bounded = int where self >= 1 and self <= 42;";
        for expr in [
            "40+2",
            "Integer.div_trunc(84, 2)",
            "Integer.div_trunc(84,2)",
            "42 as Bounded",
        ] {
            assert!(
                super::parse_verified_strict_i64(&format!(
                    "{pre} pub fnc main()->int {{return {expr};}}"
                ))
                .is_ok(),
                "{expr}"
            );
        }
        for expr in [
            "Integer.div_trunc(42, 0)",
            "Integer.div_trunc(-9223372036854775808, -1)",
            "Integer.div_trunc(42,0)",
            "Integer.div_trunc(-9223372036854775808,-1)",
            "9223372036854775807+1",
            "(9223372036854775807+1)*0",
            "43 as Bounded",
        ] {
            assert!(
                super::parse_verified_strict_i64(&format!(
                    "{pre} pub fnc main()->int {{return {expr};}}"
                ))
                .unwrap_err()
                .contains("E_VERIFY_UNPROVEN"),
                "{expr}"
            );
        }
    }
    use super::*;
    #[test]
    fn mutex_new_constructor_is_required_but_not_yet_runtime_supported() {
        for ty in ["int", "bool", "float", "Buffer", "Buffer<Envelope<int>>"] {
            let old = format!("pub fnc main():int {{ val counter = Mutex<{ty}>(0); return 0; }}");
            let canonical =
                format!("pub fnc main():int {{ val counter = new Mutex<{ty}>(0); return 0; }}");
            assert!(parse(&old).unwrap_err().contains("E_NEW_REQUIRED"), "{ty}");
            assert!(
                parse(&canonical)
                    .unwrap_err()
                    .contains("E_LOCK_UNSUPPORTED"),
                "{ty}"
            );
        }
        assert_eq!(
            eval(
                &parse("// Mutex<int>(0) is a comment\nfnc main():int{return 42;}")
                    .unwrap()
                    .result,
                &[]
            ),
            Ok(42)
        );
    }

    #[test]
    fn actor_heap_guest_fails_closed_before_cranelift_jit() {
        let node = r#"define class Node as
    int value
    Node? next
end
define actor HeapGraphProbe as
    receive(int message) {
        let first = new Node(42, none)
        let second = new Node(99, first)
        assert(second.next?.value == 42)
    }
end"#;
        let error = parse(node).unwrap_err();
        assert!(error.contains("DECL_KIND_UNSUPPORTED: class"), "{error}");

        for src in [
            "fnc main():int{return new Node(7);}",
            "fnc main():int{return 42;} new Node(7)",
        ] {
            let error = parse(src).unwrap_err();
            assert!(
                error.contains("E_ACTOR_MEMORY_GUEST_UNSUPPORTED"),
                "{src}: {error}"
            );
        }
        for inert in [
            "fnc main():int{return 42;} // new Node(7)",
            "fnc main():int{return 42;} /* new Node(7) */",
            "fnc main():int{return 42;} /* define actor A as end */",
        ] {
            assert!(parse(inert).is_ok(), "inert actor memory comment: {inert}");
        }
    }

    #[test]
    fn nested_block_comments_are_inert_but_bounded_and_well_terminated() {
        let guest = "/* define actor Worker */ fnc main(/* ignored */):int { /* outer /* inner */ rest */ return 42; }";
        let program = parse(guest).expect("nested and mixed-position block comments");
        assert_eq!(eval(&program.result, &[]), Ok(42));
        let mixed = "// leading\n/* one */ fnc main():int{return 40 /* two */ +2;} // trailing";
        assert_eq!(eval(&parse(mixed).unwrap().result, &[]), Ok(42));
        for malformed in [
            "fnc main():int{return 42;} /* unfinished",
            "/* forever /* nested */ fnc main():int{return 42;}",
        ] {
            assert!(
                parse(malformed)
                    .unwrap_err()
                    .contains("unterminated block comment")
            );
        }
        let excessive = format!(
            "{}fnc main():int{{return 42;}}{}",
            "/*".repeat(129),
            "*/".repeat(129)
        );
        assert!(
            parse(&excessive)
                .unwrap_err()
                .contains("block comment nesting limit")
        );
    }

    #[test]
    fn pin_and_drop_bang_are_owned_operations_not_scalar_intrinsics() {
        for operation in ["pin!", "drop!", "copy!!"] {
            for expression in [format!("{operation} value"), format!("{operation}(value)")] {
                let source = format!("fnc main(value:int):int{{return {expression};}}");
                let error =
                    parse(&source).expect_err("unsupported owner instruction entered scalar IR");
                assert!(
                    error.contains(if expression.starts_with(&format!("{operation} ")) {
                        "OWNERSHIP_BANG_BACKEND_UNSUPPORTED"
                    } else {
                        "E_BANG_KEYWORD_WHITESPACE"
                    }),
                    "wrong error for {source}: {error}"
                );
            }
        }
        // The bare words are not keywords. Only the bang operators require
        // typed ownership and a proven native lowering.
        let scalar = parse("fnc main(pin:int,drop:int):int{return pin+drop;} // pin! drop! copy!!")
            .expect("inert comment/bare identifiers must stay available");
        assert_eq!(eval(&scalar.result, &[19, 23]), Ok(42));
    }

    #[test]
    fn native_bitand_bitor_depth_is_checked_like_all_other_expr_variants() {
        for (op, expected) in [("bit_and", 2_i64), ("bit_or", 47_i64)] {
            let valid = format!("fnc main(a:int):int{{return Integer.{op}(a,42);}}");
            let parsed = parse(&valid).expect("named bitwise scalar must remain admitted");
            assert_eq!(eval(&parsed.result, &[7]), Ok(expected));
            let mut nested = String::from("0");
            for _ in 0..(MAX_DEPTH + 5) {
                nested = format!("Integer.{op}({nested},1)");
            }
            // May be caught either by the parser's own limit or the iterative
            // constructed-AST gate; it must never enter recursive native IR.
            let invalid = format!("fnc main():int{{return {nested};}}");
            assert!(
                parse(&invalid).is_err(),
                "nested {op} expression bypassed AST depth budget"
            );
        }
    }

    #[test]
    fn rejects_terminal_control_in_comments_and_literals_before_lowering() {
        for control in ['\u{001b}', '\u{007f}'] {
            for source in [
                format!("fnc main():int{{/*{control}*/return 42;}}"),
                format!("fnc main():int{{return 42;}}//{control}"),
            ] {
                assert!(parse(&source).unwrap_err().contains("terminal control"));
            }
        }
        assert!(parse("fnc main():int{\r\n\treturn 42;\r\n}").is_ok());
    }
    #[test]
    fn rejects_raw_terminal_controls_in_comments_and_literals() {
        for control in ['\u{001b}', '\u{007f}'] {
            for source in [
                format!("/* hidden{control} */ fnc main():int{{return 42;}}"),
                format!("// hidden{control}\nfnc main():int{{return 42;}}"),
                format!("\"hidden{control}\""),
                format!("/* café 😀 */{control}"),
            ] {
                let at = source.find(control).unwrap();
                let err = parse(&source).expect_err("terminal control admitted");
                assert!(
                    err.contains(&format!("source_terminal_control at byte {at}")),
                    "incorrect source location or category: {err}"
                );
            }
        }
    }

    #[test]
    fn first_offender_is_reported_even_with_unicode_prefix() {
        for (source, expected) in [
            ("\0\u{001b}", "source_nul at byte 0"),
            ("\u{007f}\0", "source_terminal_control at byte 0"),
            (
                "/* café 😀 */\u{001b}",
                "source_terminal_control at byte 16",
            ),
        ] {
            let err = parse(source).expect_err("invalid source admitted");
            assert!(err.starts_with(expected), "expected {expected}, got {err}");
        }
        assert!(parse("// café\nfnc main():int{return 42;}").is_ok());
    }

    #[test]
    fn rejects_deceptive_unicode_controls_before_comment_scanning() {
        let baseline = "fnc main():int{return 42;}";
        for cp in [
            0x0085, 0x061c, 0x200e, 0x200f, 0x2028, 0x2029, 0x202a, 0x202b, 0x202c, 0x202d, 0x202e,
            0x2066, 0x2067, 0x2068, 0x2069,
        ] {
            let control = char::from_u32(cp).unwrap();
            for source in [
                format!("/* hidden{control} */ {baseline}"),
                format!("// hidden{control}\n{baseline}"),
                format!("{baseline} // {control}"),
            ] {
                let offset = source.find(control).unwrap();
                let error = parse(&source).expect_err("forbidden source control admitted");
                assert!(
                    error.contains(&format!("source_unicode_control at byte {offset}")),
                    "wrong diagnostic for U+{cp:04X}: {error}"
                );
            }
        }
        assert!(parse("// café\nfnc main():int{return 42;}").is_ok());
    }

    #[test]
    fn quoted_strings_and_nested_templates_are_atomic_and_fail_closed() {
        let positives = [
            "'single'",
            "\"double\"",
            r#"'opposite "quotes"'"#,
            r#""opposite 'quotes'""#,
            r#"'escaped \' quote'"#,
            r#""escaped \" quote""#,
            r#"'unicode \u0041'"#,
            "'raw\nnewline'",
            r#"'\q'"#,
            r#"'\x0G'"#,
            r#"'\uD83D\uDE00'"#,
            "`raw\nmultiline`",
            r#"`escaped \${not_interpolation}`"#,
            r#"`outer ${call({a: "}", b: 1}, /* { */ `inner ${value}`)} end`"#,
            r#"`outer ${fnc({a: "}"} /* outer /* inner */ outer */)} end`"#,
        ];
        for literal in positives {
            assert_eq!(
                quoted_source::scan_quoted(literal, 0),
                Ok(literal.len()),
                "literal incorrectly scanned: {literal}"
            );
            let code = format!("fnc main():int{{return {literal};}}");
            let reason = parse(&code).expect_err("Cranelift cannot lower String yet");
            assert!(
                reason.contains("STRING_BACKEND_UNSUPPORTED"),
                "unexpected source denial for {literal}: {reason}"
            );
        }
        for (literal, reason) in [
            ("'unclosed", "unterminated string/template"),
            (r#"'\u12X4'"#, "invalid Unicode escape"),
            (r#"'\uD800'"#, "invalid Unicode escape"),
            (r#"'\uDFFF'"#, "invalid Unicode escape"),
            (r#"'\u{1f600}'"#, "invalid Unicode escape"),
            (r#"`invalid \q`"#, "invalid template escape"),
            (r#"`invalid \x41`"#, "invalid template escape"),
            (r#"`invalid \u{1f600}`"#, "invalid Unicode escape"),
            ("`invalid \\\nnewline`", "invalid template escape"),
            (
                r#"`only comments ${/* comment */}`"#,
                "empty template interpolation",
            ),
            (
                r#"`line comments ${// comment
}`"#,
                "empty template interpolation",
            ),
            (r#"`bad ${ }`"#, "empty template interpolation"),
            (
                r#"`bad ${ /* unterminated}`"#,
                "unterminated interpolation comment",
            ),
        ] {
            let error = quoted_source::scan_quoted(literal, 0).unwrap_err();
            assert!(error.contains(reason), "wrong error for {literal}: {error}");
            let code = format!("fnc main():int{{return {literal};}}");
            assert!(
                parse(&code).is_err(),
                "malformed literal accepted: {literal}"
            );
        }
        let many = |n: usize| {
            let literal = format!("`{}`", "${'x'}".repeat(n));
            literal
        };
        assert_eq!(
            quoted_source::scan_quoted(&many(1024), 0),
            Ok(many(1024).len())
        );
        assert!(
            quoted_source::scan_quoted(&many(1025), 0)
                .unwrap_err()
                .contains("template substitution limit")
        );
        let braces = |n: usize| {
            let mut literal = String::from("`${");
            literal.push_str(&"{".repeat(n));
            literal.push('x');
            literal.push_str(&"}".repeat(n));
            literal.push('}');
            literal.push('`');
            literal
        };
        assert_eq!(
            quoted_source::scan_quoted(&braces(255), 0),
            Ok(braces(255).len())
        );
        assert!(
            quoted_source::scan_quoted(&braces(256), 0)
                .unwrap_err()
                .contains("interpolation brace limit")
        );
        let nested = |n: usize| {
            let mut literal = String::from("`");
            literal.push_str(&"${`".repeat(n));
            literal.push('x');
            literal.push_str(&"`}".repeat(n));
            literal.push('`');
            literal
        };
        assert_eq!(
            quoted_source::scan_quoted(&nested(16), 0),
            Ok(nested(16).len())
        );
        assert!(
            quoted_source::scan_quoted(&nested(17), 0)
                .unwrap_err()
                .contains("nesting limit")
        );
        let nested_comments = |count: usize| {
            let mut source = String::from("`${");
            source.push_str(&"/*".repeat(count));
            source.push_str("ignored");
            source.push_str(&"*/".repeat(count));
            source.push_str("x}`");
            source
        };
        assert_eq!(
            quoted_source::scan_quoted(&nested_comments(128), 0),
            Ok(nested_comments(128).len())
        );
        assert!(
            quoted_source::scan_quoted(&nested_comments(129), 0)
                .unwrap_err()
                .contains("comment nesting limit")
        );

        // Next Line is Unicode whitespace: it cannot count as code.
        for body in [
            "\u{0085}",
            "\u{0085}/* comment */",
            "\u{0085}\n",
            "\u{0085}\u{2028}\u{2029}",
        ] {
            let template = format!("`x ${{{body}}}`");
            assert!(
                quoted_source::scan_quoted(&template, 0)
                    .unwrap_err()
                    .contains("empty template interpolation")
            );
        }
        let valid_nel = "`x ${\u{0085}x}`";
        assert_eq!(
            quoted_source::scan_quoted(valid_nel, 0),
            Ok(valid_nel.len())
        );

        // Code-like source inside comments remains non-executable.
        assert!(parse("fnc main():int{/* ` ${actor} */ return 42;}").is_ok());
        assert!(parse("fnc main():int{// 'actor' \nreturn 42;}").is_ok());
    }

    #[test]
    fn pinned_java_v1_reserved_parameter_identifiers_fail_closed() {
        assert_eq!(JAVA_V1_RESERVED_PARAMETER_NAMES.len(), 92);
        assert!(
            JAVA_V1_RESERVED_PARAMETER_NAMES
                .windows(2)
                .all(|p| p[0] < p[1])
        );
        for name in JAVA_V1_RESERVED_PARAMETER_NAMES {
            let source = format!("fnc main({name}:int):int{{return {name};}}");
            assert!(
                parse(&source).is_err(),
                "reserved Java v1 name accepted: {name}"
            );
        }
        for name in [
            "owned",
            "eqx",
            "xneq",
            "island",
            "nullish",
            "panic_mode",
            "cpu_task",
        ] {
            let source = format!("fnc main({name}:int):int{{return {name};}}");
            assert!(parse(&source).is_ok(), "ordinary name rejected: {name}");
        }
    }

    #[test]
    fn stage_zero_is_not_a_general_java_lexical_frontend() {
        for expression in [
            "#ready",
            "#'with spaces'",
            "critical-read",
            "transform-pipe",
            "nb-select",
            "gpu",
            "cpu",
            "panic",
            "1 ^ 2",
        ] {
            let source = format!("fnc main():int{{return {expression};}}");
            assert!(
                parse(&source).is_err(),
                "unsupported source admitted: {expression}"
            );
        }
        // Retired percent syntax remains rejected after mainline operator removal.
        assert!(parse("fnc main():int{return 7%3;}").is_err());
    }

    fn signed_rem(a: i64, b: i64) -> Result<i64, &'static str> {
        if b == 0 {
            return Err("divisor_zero");
        }
        if a == i64::MIN && b == -1 {
            return Ok(0);
        }
        Ok(a % b)
    }

    fn checked_pow(mut base: i64, exponent: i64) -> Result<i64, &'static str> {
        if exponent < 0 {
            return Err("negative_exponent");
        }
        let mut left = exponent as u64;
        let mut result = 1_i64;
        while left != 0 {
            if left & 1 != 0 {
                result = result.checked_mul(base).ok_or("overflow")?;
            }
            left >>= 1;
            if left != 0 {
                base = base.checked_mul(base).ok_or("overflow")?;
            }
        }
        Ok(result)
    }

    fn eval(e: &Expr, args: &[i64]) -> Result<i64, &'static str> {
        match e {
            Expr::Literal(x) => Ok(*x),
            Expr::Param(i) => Ok(args[*i]),
            Expr::Local(_) | Expr::ScalarLoop(..) | Expr::ScopedCall(_, _, _) => {
                Err("test evaluator does not execute runtime local sequences")
            }
            Expr::Choose(c, y, n) => {
                if eval(c, args)? != 0 {
                    eval(y, args)
                } else {
                    eval(n, args)
                }
            }
            Expr::Compare(op, a, b) => {
                let a = eval(a, args)?;
                let b = eval(b, args)?;
                Ok(match op {
                    0 => a == b,
                    1 => a != b,
                    2 => a < b,
                    3 => a <= b,
                    4 => a > b,
                    5 => a >= b,
                    _ => return Err("invalid comparison"),
                } as i64)
            }
            Expr::InlineTask(body) => eval(body, args),
            Expr::Sequence(prefix, last) => {
                for part in prefix {
                    eval(part, args)?;
                }
                eval(last, args)
            }

            Expr::Neg(x) => eval(x, args)?.checked_neg().ok_or("overflow"),
            Expr::Add(a, b) => eval(a, args)?.checked_add(eval(b, args)?).ok_or("overflow"),
            Expr::Sub(a, b) => eval(a, args)?.checked_sub(eval(b, args)?).ok_or("overflow"),
            Expr::Mul(a, b) => eval(a, args)?.checked_mul(eval(b, args)?).ok_or("overflow"),
            Expr::I32Checked(x) => {
                let v = eval(x, args)?;
                i32::try_from(v).map(i64::from).map_err(|_| "i32 overflow")
            }
            Expr::RefinementCast(x, lo, hi) => {
                let v = eval(x, args)?;
                if v < *lo || v > *hi {
                    Err("refinement violation")
                } else {
                    Ok(v)
                }
            }
            Expr::Div(a, b) => {
                let left = eval(a, args)?;
                let right = eval(b, args)?;
                if right == 0 {
                    return Err("divisor_zero");
                }
                left.checked_div(right).ok_or("overflow")
            }
            Expr::BitXor(a, b) => Ok(eval(a, args)? ^ eval(b, args)?),
            Expr::BitAnd(a, b) => Ok(eval(a, args)? & eval(b, args)?),
            Expr::BitOr(a, b) => Ok(eval(a, args)? | eval(b, args)?),
            Expr::NamedRem(a, b) => signed_rem(eval(a, args)?, eval(b, args)?),
            Expr::NamedMod(a, b) => {
                let left = eval(a, args)?;
                let right = eval(b, args)?;
                let r = signed_rem(left, right)?;
                if r >= 0 {
                    Ok(r)
                } else if right > 0 {
                    Ok(r + right)
                } else {
                    Ok(r - right)
                }
            }
            Expr::NamedPow(a, b) => checked_pow(eval(a, args)?, eval(b, args)?),
            Expr::ShiftRight8(x) => Ok(eval(x, args)? >> 8),
            Expr::Seq(parts) => {
                let mut result = None;
                for part in parts {
                    result = Some(eval(part, args)?);
                }
                result.ok_or("invalid_sequence")
            }
        }
    }
    #[test]
    fn model_declarations_fail_closed_without_reserving_model_identifiers() {
        for source in [
            "define model x as Identity() end",
            "define model PriceEstimate() as Identity() end",
            "define pub model x as Identity() end",
            "pub define model x as Identity() end",
            "define // comment\nmodel x as Identity() end",
            "define // comment\rmodel x as Identity() end",
            "define // comment\r\nmodel x as Identity() end",
        ] {
            let error = parse(source).unwrap_err();
            assert!(
                error.contains("DECL_KIND_UNSUPPORTED: model"),
                "wrong admission diagnostic for {source}: {error}"
            );
        }
        let ordinary = parse("fnc main(model:int):int{return model+1;}").unwrap();
        assert_eq!(eval(&ordinary.result, &[41]), Ok(42));
        let commented = parse("fnc main():int{return 42;} // define model Fake").unwrap();
        assert_eq!(eval(&commented.result, &[]), Ok(42));
    }

    #[test]
    fn classifier_acceptance_snippet_fails_closed_with_the_model_diagnostic() {
        // Acceptance snippet from the define-model rollout (contract
        // fixtures/accept_classifier.ores). Stage-0 Cranelift must reject at
        // the declaration with the same DECL_KIND_UNSUPPORTED: model
        // diagnostic as the minimal forms — the body is never reached.
        let decl = "define model Classifier as Dense(784, 512) ReLU() Dense(512, 10) end";
        let error = parse(decl).unwrap_err();
        assert!(error.contains("DECL_KIND_UNSUPPORTED: model"), "{error}");
        assert!(error.contains("nominal/ownership lowering"), "{error}");

        // The full marketing snippet (model declaration plus the
        // ml.trainer/ml.pipeline sketch) must also fail closed. The model
        // declaration precedes the sketch here because the sketch's object
        // literals fail closed on their own (E_UNSUPPORTED_INDEX_WRITE) in
        // stage-0; either way the snippet is rejected, never lowered.
        let full = "define model Classifier as Dense(784, 512) ReLU() Dense(512, 10) end
        const trainer = ml.trainer({
            pipeline: ml.pipeline({
                stages: [\"fill\", \"drain\"],
            }),
            model: Classifier,
            optimizer: AdamW({ lr: 0.001 }),
            loss: CrossEntropy(),
        });";
        let error = parse(full).unwrap_err();
        assert!(error.contains("DECL_KIND_UNSUPPORTED: model"), "{error}");
    }
    #[test]
    fn precedence_and_arguments() {
        let p = parse("define pub fnc main(x:int,y:int):int{return (x+2)*y-1;}").unwrap();
        assert_eq!(eval(&p.result, &[3, 4]), Ok(19));
        assert_eq!(
            parse("fnc main():int{return 2+3*4;}")
                .map(|p| eval(&p.result, &[]).unwrap())
                .unwrap(),
            14
        );
    }
    #[test]
    fn integer_edges() {
        let min = parse("fnc main():int{return -9223372036854775808;}").unwrap();
        assert_eq!(eval(&min.result, &[]), Ok(i64::MIN));
        assert!(parse("fnc main():int{return 9223372036854775808;}").is_err());
        let under = parse("fnc main():int{return --9223372036854775808;}").unwrap();
        assert!(eval(&under.result, &[]).is_err());
    }
    #[test]
    fn native_bitwise_and_or_parser_and_reference_edges() {
        for (operation, left, right, expected) in [
            ("bit_and", "7", "3", 3),
            ("bit_or", "4", "3", 7),
            ("bit_and", "-1", "-9223372036854775808", i64::MIN),
            ("bit_or", "-9223372036854775808", "1", i64::MIN + 1),
        ] {
            let source = format!("fnc main():int{{return Integer.{operation}({left},{right});}}");
            let program = parse(&source).unwrap();
            assert_eq!(eval(&program.result, &[]), Ok(expected), "{source}");
        }
        for invalid in [
            "Integer.bitand(1,2)",
            "Integer.bit_or(1)",
            "Integer.bit_and(1,2,3)",
            "Integer.bit_or(1 || 2,3)",
        ] {
            let source = format!("fnc main():int{{return {invalid};}}");
            assert!(parse(&source).is_err(), "{source}");
        }
    }

    #[test]
    fn canonical_signed_bitwise_precedence_and_fail_closed_tokens() {
        for (expr, expected) in [
            ("1 | 2 ^^ 3 & 4", 3_i64),
            ("7 ^^ 3 & 1", 6),
            ("1 | 2+4", 7),
            ("6 & 1+2", 2),
            ("8 ^^ 256 ashr 8", 9),
            ("Integer.bit_or(1 | 2, 4)", 7),
            ("-9223372036854775808 | 1", i64::MIN + 1),
            ("-1 & -9223372036854775808", i64::MIN),
        ] {
            let source = format!("fnc main():int{{return {expr};}}");
            let program = parse(&source).unwrap();
            assert_eq!(eval(&program.result, &[]), Ok(expected), "{source}");
        }
        for expr in [
            "1 || 2", "1 && 2", "1 ^ 2", "&1", "1 |", "1 & true", "true | 1", "1 |= 2", "1 & = 2",
        ] {
            let source = format!("fnc main():int{{return {expr};}}");
            assert!(parse(&source).is_err(), "{source}");
        }
    }

    #[test]
    fn guest_bitxor_parsing_and_eager_eval() {
        let program = parse("fnc main(x:int,y:int):int{return Integer.bit_xor(x+1,y*2);}").unwrap();
        assert_eq!(eval(&program.result, &[4, 3]), Ok(3));
        let edge = parse(
            "fnc main():int{return Integer.bit_xor(-9223372036854775808,9223372036854775807);}",
        )
        .unwrap();
        assert_eq!(eval(&edge.result, &[]), Ok(-1));
    }
    #[test]
    fn removed_remainder_operator_is_rejected_before_lowering() {
        // The language contract removed %. The tokenizer must reject all
        // forms rather than accepting a restricted subset.
        for source in [
            "fnc main():int{return -7%3;}",
            "fnc main():int{return 7%-3;}",
            "fnc main():int{return -7%-3;}",
            "fnc main():int{return 8%3*2;}",
            "fnc main():int{return 20%6%3;}",
            "fnc main():int{return -9223372036854775808%-1;}",
            "fnc main(x:int):int{return x%0;}",
            "fnc main(x:int,y:int):int{return x%y;}",
            "fnc main(x:int):int{return x%(1+1);}",
            "fnc main(x:int):int{return x%-x;}",
        ] {
            assert!(
                parse(source).is_err(),
                "removed operator unexpectedly parsed: {source}"
            );
        }
        // Comments are non-executable text and can contain a percent sign.
        assert!(parse("fnc main():int{return 42;} // 100% comment").is_ok());
    }
    #[test]
    fn lifetime_calls_have_a_distinct_diagnostic() {
        for keyword in ["lt!", "lifetime!"] {
            for gap in ["", " ", "\n"] {
                let src = format!("fnc main():int{{ {keyword}{gap}(x,result); return 42; }}");
                assert!(parse(&src).unwrap_err().contains("E_LIFETIME_CONTEXT"));
            }
        }
        assert!(parse("fnc main():int{return 42;} // lt!(x, result)").is_ok());
    }

    #[test]
    fn exceptional_bang_keywords_fail_closed_before_clif() {
        for op in ["trap!", "throw!", "raise!", "panic!"] {
            let src = format!("fnc main():int{{return {op} value;}}");
            let error = parse(&src).expect_err("unlowered bang effect must fail");
            assert!(
                error.contains("EXCEPTION_BANG_BACKEND_UNSUPPORTED"),
                "unexpected diagnostic for {op}: {error}"
            );
        }
        assert!(parse("fnc main():int{return 7;} // throw!").is_ok());
    }

    #[test]
    fn eighteen_case_exception_bang_boundaries_never_forge_native_clif_effects() {
        // 18 spec #146 lexical vectors: six backend-denied canonical forms,
        // nine collision/legacy forms, one string and two comments.
        for expr in [
            "trap! parse_id(\"42\")",
            "trap!parse_id(\"42\")",
            "throw! Error(\"bad\")",
            "raise! Error(\"bad\")",
            "panic! Error(\"bad\")",
            "throw!Error(\"bad\")",
        ] {
            let source = format!("fnc main():int{{return {expr};}}");
            let err = parse(&source).expect_err("unimplemented effect must fail closed");
            assert!(
                err.contains(if expr.contains("! ") {
                    "EXCEPTION_BANG_BACKEND_UNSUPPORTED"
                } else {
                    "E_BANG_KEYWORD_WHITESPACE"
                }),
                "wrong diagnostic for {expr:?}: {err}"
            );
        }
        for expr in [
            "trap parse_id(\"42\")",
            "throw Error(\"bad\")",
            "raise Error(\"bad\")",
            "panic Error(\"bad\")",
            "trap !ready",
            "trap!=next",
            "trap!eq next",
            "trapped! parse_id()",
            "copy! owned",
        ] {
            let source = format!("fnc main():int{{return {expr};}}");
            if let Err(err) = parse(&source) {
                assert!(
                    !err.contains("EXCEPTION_BANG_BACKEND_UNSUPPORTED"),
                    "false exceptional bang in {expr:?}: {err}"
                );
            }
        }
        for source in [
            "fnc main():int{return 7;} // trap! throw! raise! panic!",
            "fnc main():int{/* trap! throw! raise! panic! */return 7;}",
            "fnc main():int{return \"trap! throw! raise! panic!\";}",
        ] {
            if let Err(err) = parse(source) {
                assert!(
                    !err.contains("EXCEPTION_BANG_BACKEND_UNSUPPORTED"),
                    "trivia falsely reclassified as control: {err}"
                );
            }
        }
    }
    #[test]
    fn option_result_trap_fail_closed_until_native_tagged_lowering() {
        // Only the scalar contract is executable; these are unsupported
        // features, NOT passing semantic Option/Result/trap conformance cases.
        for source in [
            "fnc main():Option<int>{return Some(7);}",
            "fnc main():Option<int>{return None;}",
            "fnc main():Result<int,int>{return Ok(7);}",
            "fnc main():Result<int,int>{return Err(7);}",
            "trap fnc main():int{return 1;}",
            "fnc main():int{return Some(7);}",
            "fnc main():int{return Ok(7);}",
            "fnc main():int{return Err(7);}",
            "fnc main():int{return None;}",
            "fnc main():int{return Option(7);}",
            "fnc main():int{return Result(7);}",
        ] {
            let error = parse(source).expect_err("unsupported sum/trap must reject");
            assert!(
                error.contains("typed Option/Result/trap is unsupported"),
                "unexpected fail-open or error category for {source}: {error}"
            );
        }
        assert!(parse("fnc main():int{return 7;} // Option Result trap").is_ok());
    }
    #[test]
    fn actor_control_ownership_keywords_are_not_scalar_parameters() {
        for keyword in [
            "rt", "panic", "raise", "throw", "recover", "defer", "spawn", "select", "match",
            "switch", "suspend", "share", "borrow", "take", "copy", "gpu", "cpu", "isoactor",
            "let", "val", "const", "final",
        ] {
            let source = format!("fnc main({keyword}:int):int{{return {keyword};}}");
            assert!(
                parse(&source).is_err(),
                "{keyword} rebound into scalar parameter"
            );
        }
        // Valid snake_case identifiers containing reserved substrings remain legal.
        for name in [
            "rt_count",
            "panic_count",
            "spawn_count",
            "gpu_cycles",
            "stop",
        ] {
            let source = format!("fnc main({name}:int):int{{return {name};}}");
            let parsed = parse(&source).unwrap();
            assert_eq!(eval(&parsed.result, &[42]), Ok(42));
        }
        for source in [
            "fnc main():int{return stop! worker;}",
            "fnc main(stop:int):int{return stop;} stop! worker;",
        ] {
            let error = parse(source).unwrap_err();
            assert!(
                error.contains("actor and supervisor capabilities are unsupported"),
                "{error}"
            );
        }
        let ownership = parse("fnc main():int{return rt mut share;}").unwrap_err();
        assert!(ownership.contains("SharedMutex"), "{ownership}");
    }

    #[test]
    fn actor_io_namespace_is_explicitly_fail_closed() {
        for source in [
            "fnc main():int{return io;}",
            "fnc main():int{return io.out;}",
            "fnc main():int{return stdio;}",
            "fnc main():int{return print;}",
        ] {
            let error = parse(source).expect_err(source);
            assert!(
                error.contains("actor-local io.*")
                    || error.contains("process stdio")
                    || error.contains("process print"),
                "{source}: wrong actor-I/O diagnostic: {error}"
            );
        }
        let actor = parse(
            "define actor Worker as { receive(ActorMail<int> mail):void { return; } } fnc main():int{return 0;}"
        ).expect_err("actor source must be rejected");
        assert!(
            !actor.trim().is_empty(),
            "actor source rejection must carry a diagnostic"
        );
    }

    #[test]
    fn odb1_checked_arithmetic_right_shift_by_eight() {
        let p = parse("fnc main(x:int):int{return x ashr 8;}").unwrap();
        for (n, expected) in [
            (0_i64, 0_i64),
            (255, 0),
            (256, 1),
            (65535, 255),
            (2147483647, 8388607),
            (-1, -1),
            (-256, -1),
            (i64::MIN, -36028797018963968),
        ] {
            assert_eq!(eval(&p.result, &[n]), Ok(expected));
        }
        let add_before_shift = parse("fnc main(x:int):int{return x+1 ashr 8;}").unwrap();
        assert_eq!(eval(&add_before_shift.result, &[255]), Ok(1));
        assert!(eval(&add_before_shift.result, &[i64::MAX]).is_err());
        let chained = parse("fnc main(x:int):int{return x ashr 8 ashr 8;}").unwrap();
        assert_eq!(eval(&chained.result, &[65536]), Ok(1));
        for invalid in [
            "fnc main(x:int):int{return x ashr 7;}",
            "fnc main(x:int):int{return x ashr 64;}",
            "fnc main(x:int):int{return x>>8;}",
            "fnc main(x:int):int{return x > > 8;}",
            "fnc main(x:int,y:int):int{return x ashr y;}",
            "fnc main(x:int):int{return x ashr 8+1;}",
            "fnc main(x:int):int{return x ashr -8;}",
            "fnc main(x:int):int{return x>>>8;}",
            "fnc main(x:int):int{return x>8;}",
            "fnc main(x:int):int{return x<<8;}",
        ] {
            assert!(parse(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn critical_suspend_modifiers_fail_closed_with_owned_diagnostics() {
        for (source, expected) in [
            ("async fnc main():int{return 1;}", "E_SUSPENDS_UNSUPPORTED"),
            (
                "async susp fnc main():int{return 1;}",
                "E_CALLABLE_MODIFIERS",
            ),
            (
                "critical suspends fnc main():int{return 1;}",
                "E_CALLABLE_MODIFIERS",
            ),
            (
                "suspends critical fnc main():int{return 1;}",
                "E_CALLABLE_MODIFIERS",
            ),
            (
                "critical fnc main():int{return 1;}",
                "E_CRITICAL_UNSUPPORTED",
            ),
            (
                "suspends fnc main():int{return 1;}",
                "E_SUSPENDS_UNSUPPORTED",
            ),
            (
                "fnc main():int{critical {return 1;}}",
                "E_CRITICAL_UNSUPPORTED",
            ),
            (
                "fnc main():int{try critical {return 1;} else {return 2;}}",
                "E_CRITICAL_UNSUPPORTED",
            ),
            (
                "fnc main():int{return critical {1};}",
                "E_CRITICAL_UNSUPPORTED",
            ),
            ("fnc main():int{return await 1;}", "E_CRITICAL_UNSUPPORTED"),
        ] {
            let error = parse(source).expect_err(source);
            assert!(error.contains(expected), "{source}: {error}");
        }
        // Lexical comments are not language modifiers or critical regions.
        assert!(parse("fnc main():int{return 42;} // critical suspends async").is_ok());
        assert!(parse("fnc main():int{return 42;} // try critical await").is_ok());
    }

    #[test]
    fn fail_closed() {
        for source in [
            "fnc main():int{return 5 ^ 3;}",
            "fnc main():int{return Integer.div(5,3);}",
            "fnc main():int{return Integer.bit_xor(5);}",
            "fnc main():int{return Integer.bit_xor(5,3,1);}",
            "fnc main(Integer:int):int{return Integer;}",
            "fnc main():float{return 1;}",
            "fnc main():int{return x;}",
            "fnc main():int{return 1;} fnc foo():int{return 2;}",
            "fnc main():int{return 1.0;}",
            "fnc main(x:int,x:int):int{return x;}",
            "fnc main():int{return 1;} unsafe",
            "fnc main():int{return 1;}\0",
            "fnc main():int{return 1;}\u{00a0}",
            "fnc main(io:int):int{return io;}",
            "fnc main(stdio:int):int{return stdio;}",
            "fnc main(print:int):int{return print;}",
        ] {
            assert!(parse(source).is_err(), "{source:?}");
        }
        assert!(parse(&format!("fnc main():int{{return {};}}", "(".repeat(150))).is_err());
        assert!(parse(&" ".repeat(MAX_SOURCE + 1)).is_err());
        assert!(parse("fnc main():int{return 42;} // café").is_ok());
        // Well-formed trailing block comments are inert, like trailing line comments.
        assert!(parse("fnc main():int{return 1;} /*no*/").is_ok());
        assert!(
            parse("fnc main():int{return 42;} // comment\rcritical fnc hidden():int{return 1;}")
                .is_err()
        );
        assert!(parse("fnc main():int{return 42;} // comment\r").is_ok());
    }
    #[test]
    fn critical_suspends_v1_fails_closed_without_runtime_lowering() {
        for (source, expected) in [
            ("async fnc main():int{return 1;}", "E_SUSPENDS_UNSUPPORTED"),
            (
                "async susp fnc main():int{return 1;}",
                "E_CALLABLE_MODIFIERS",
            ),
            (
                "suspends fnc main():int{return 1;}",
                "E_SUSPENDS_UNSUPPORTED",
            ),
            (
                "suspend fnc main():int{return 1;}",
                "E_SUSPENDS_UNSUPPORTED",
            ),
            (
                "critical fnc main():int{return 1;}",
                "E_CRITICAL_UNSUPPORTED",
            ),
            (
                "suspends critical fnc main():int{return 1;}",
                "E_CALLABLE_MODIFIERS",
            ),
            (
                "fnc main():int{critical{return 1;}}",
                "E_CRITICAL_UNSUPPORTED",
            ),
            (
                "fnc main():int{try critical{return 1;}}",
                "E_CRITICAL_UNSUPPORTED",
            ),
        ] {
            let error = parse(source).unwrap_err();
            assert!(error.contains(expected), "{source}: {error}");
        }
        assert!(parse("// critical suspends async\nfnc main():int{return 7;}").is_ok());
        let scalar = parse("fnc main(critical_count:int):int{return critical_count+1;}").unwrap();
        assert_eq!(eval(&scalar.result, &[41]), Ok(42));
        let scalar = parse("fnc main(suspend_count:int):int{return suspend_count+1;}").unwrap();
        assert_eq!(eval(&scalar.result, &[41]), Ok(42));
    }
    #[test]
    fn scalar_i64_identity_cast_is_not_inference_or_conversion() {
        // Explicit int casts preserve the already checked scalar i64 value.
        // No untyped local declarations or bool casts are implemented.
        for (source, expected) in [
            ("fnc main():int{return 7 as int + 35;}", 42),
            ("fnc main():int{return (2+5) as int * 6;}", 42),
            ("fnc main():int{return 7 as int as int + 35;}", 42),
            ("fnc main():int{return (7 as int)+35;}", 42),
            ("fnc main(x:int):int{return x as int + 35;}", 42),
            (
                "fnc main():int{return -9223372036854775808 as int;}",
                i64::MIN,
            ),
            (
                "fnc main():int{return (9223372036854775807 as int) - 9223372036854775765;}",
                42,
            ),
        ] {
            let parsed = parse(source).expect(source);
            let args = if parsed.parameters.is_empty() {
                vec![]
            } else {
                vec![7]
            };
            assert_eq!(eval(&parsed.result, &args), Ok(expected), "{source}");
        }
        for (source, expected_error) in [
            (
                "fnc main():int{return 7 as bool;}",
                "unsupported checked cast target",
            ),
            (
                "fnc main():int{return 7 as string;}",
                "unsupported checked cast target",
            ),
            (
                "fnc main():int{return 7 as Object;}",
                "unsupported checked cast target",
            ),
            (
                "fnc main():int{return 7 as int as bool;}",
                "unsupported checked cast target",
            ),
        ] {
            let error = parse(source).unwrap_err();
            assert!(error.contains(expected_error), "{source}: {error}");
        }
        for source in [
            "fnc main():int{return 7 as? int;}",
            "fnc main():int{return true as int;}",
            "fnc main():int{return 7 as int as? int;}",
            "fnc main():int{return 9223372036854775808 as int;}",
            "fnc main():int{return 7 as int + 9223372036854775808;}",
            "fnc main():int{return 7 as int;}\0",
            "fnc main():int{return 7 as int; unsafe}",
            "fnc main(as:int):int{return as;}",
            "fnc main():int{return 7 as int",
        ] {
            assert!(parse(source).is_err(), "{source:?}");
        }
    }
    #[test]
    fn named_arithmetic_refuses_unsafe_values_without_panicking() {
        for (expression, expected) in [
            ("Integer.rem(-9223372036854775808,-1)", Ok(0)),
            ("Integer.mod(-1,-9223372036854775808)", Ok(i64::MAX)),
            ("Integer.pow(-2,63)", Ok(i64::MIN)),
            ("Integer.pow(-1,9223372036854775807)", Ok(-1)),
            ("Integer.pow(2,63)", Err("overflow")),
            ("Integer.pow(3,-1)", Err("negative_exponent")),
            ("Integer.rem(7,0)", Err("divisor_zero")),
            ("Integer.mod(-7,0)", Err("divisor_zero")),
        ] {
            let source = format!("fnc main():int{{return {expression};}}");
            let program = parse(&source).unwrap();
            assert_eq!(eval(&program.result, &[]), expected, "{source}");
        }
    }
    #[test]
    fn actor_pubsub_alias_try_publish_denied_before_scalar_clif() {
        // Identical Git blob across LLVM/Wasm/.NET/JS/HDL/Forge/central:
        // c562ad380bb283da9ffa26160653c1186ab63462.
        // This target is scalar-only; it must not pretend to implement
        // Result<PublishReceipt,PublishError> or checked share! lowering.
        let canonical =
            include_str!("../tests/fixtures/atto-ensemble-v1/canonical-unlowered-try-publish.atto");
        for source in [
            canonical,
            "val receipt=imported_topic.try_publish(share! event)?;",
            "val receipt=local /* outer /* nested */ end */ . try_publish(share! event)?;",
            "val receipt=local?.try_publish(rt share event);",
            "val method=topic.try_publish;",
            "val receipt=topic.\ntry_publish(event);",
            "val receipt=topic.// inert .try_publish\ntry_publish(event);",
        ] {
            assert!(
                has_actor_pubsub_surface(source),
                "unlowered aliased Topic member was accepted by source gate: {source}"
            );
            assert_eq!(
                parse(source).unwrap_err(),
                "native ActorGroup/Topic source lowering unsupported",
                "no scalar CLIF, JIT, or artifact should be produced"
            );
        }
    }

    #[test]
    fn actor_pubsub_alias_preflight_ignores_inert_tokens() {
        for inert in [
            "fnc try_publish(value:int):int{return value;}",
            "fnc main():int{return 42;} // topic.try_publish(share! event)?",
            "fnc main():int{return 42;} /* nested /* x.try_publish() */ tail */",
            r#"fnc main():int{return 42;} "topic.try_publish(share! event)?""#,
            "fnc main(topic:int):int{return topic;}",
            "fnc main():int{return 42;} /* .try_publish member reference */",
            "fnc main():int{return 42;} /* topic. */ try_publish",
            "fnc main():int{return 42;} // imported_topic.try_publish\n",
        ] {
            assert!(
                !has_actor_pubsub_surface(inert),
                "inert syntax must not forge typed pub/sub capability: {inert}"
            );
        }
        let scalar = parse("fnc main():int{return 42;}").unwrap();
        assert_eq!(eval(&scalar.result, &[]), Ok(42));
    }

    #[test]
    fn actor_pubsub_preflight_ignores_inert_text_and_accepts_spacing() {
        assert!(!has_actor_pubsub_surface(
            "fnc main():int{return 42;} // actor.group(x) Topic<String>"
        ));
        assert!(!has_actor_pubsub_surface(
            "fnc main():int{return 42;} /* actor . group (x) .topic<String> */"
        ));
        assert!(!has_actor_pubsub_surface(
            r#"fnc main():int{return 42;} "actor.group(x) Topic<String>""#
        ));
        assert!(has_actor_pubsub_surface("actor . group ( x )"));
        assert!(has_actor_pubsub_surface("value . topic < String > (x)"));
        assert!(has_actor_pubsub_surface("Topic < String >"));
        assert!(has_actor_pubsub_surface("Subscription < String >"));
        assert!(has_actor_pubsub_surface(
            "runtime_pubsub.define_topic<PriceTick>(#prices)"
        ));
        assert!(has_actor_pubsub_surface("TopicPublisher < PriceTick >"));
        assert!(has_actor_pubsub_surface("TopicSubscriber < PriceTick >"));
        assert!(has_actor_pubsub_surface("my_group . pubsub ( )"));
        assert!(!has_actor_pubsub_surface(
            "fnc main():int{return 42;} /* TopicPublisher runtime_pubsub */"
        ));
        assert!(!has_actor_pubsub_surface(
            "fnc main():int{return 42;} // TopicSubscriber\\n"
        ));
        assert!(!has_actor_pubsub_surface(
            "fnc main(TopicPublisher:int):int{return TopicPublisher;}"
        ));
        assert!(!has_actor_pubsub_surface(
            "fnc main(runtime_pubsub:int):int{return runtime_pubsub;}"
        ));
        assert!(parse("fnc main(TopicPublisher:int):int{return TopicPublisher;}").is_ok());
        assert!(parse("fnc main(runtime_pubsub:int):int{return runtime_pubsub;}").is_ok());
    }

    #[test]
    fn actor_pipe_preflight_rejects_source_without_misreading_functional_forward() {
        for src in [
            "return spawn Source() pipe spawn Sink();",
            "return ActorUtils::pipe(spawn Source(), spawn Sink());",
            "return ActorUtils.pipe(spawn Source(), spawn Sink());",
            "return first pipe second;",
            "return first rpipe second;",
            "return sink rpipe source;",
            "return spawn Producer() pipe! spawn Consumer();",
            "return first pipe! second;",
            "return sink rpipe! source;",
            "return consumer rpipe! producer;",
            "return ActorUtils.rpipe(source, sink);",
            "return ActorUtils::rpipe(source, sink);",
        ] {
            assert!(has_actor_pipe_surface(src), "must reject actor pipe: {src}");
            assert!(
                parse(src)
                    .unwrap_err()
                    .contains("native actor pipe source lowering unsupported")
            );
        }
        for inert in [
            "fnc pipe(x:int):int{return x;}",
            "fnc main(pipe:int):int{return pipe+1;}",
            "fnc main(rpipe:int):int{return rpipe+1;}",
            "fnc main():int{return 42;} // sink rpipe source",
            "fnc main():int{return 42;} // first pipe! second",
            "fnc main():int{return 42;} /* sink rpipe! source */",
            r#"fnc main():int{return 42;} "first pipe! second""#,
            "return first pipe ! second;",
            "return sink rpipe /* gap */ ! source;",
            "fnc main():int{return 42;} // spawn A() pipe spawn B()",
            r#"fnc main():int{return 42;} "ActorUtils::pipe(A,B)""#,
            "fnc main(x:int):int{return x |> add_one;}",
        ] {
            assert!(!has_actor_pipe_surface(inert), "must ignore inert: {inert}");
        }
        assert!(
            parse("fnc main(pipe:int):int{return pipe+1;}").is_ok(),
            "a contextual pipe operator must not ban scalar parameters named pipe"
        );
    }

    #[test]
    fn unicode_line_boundaries_align_scalar_lexer_and_actor_preflight() {
        for separator in ["\r", "\n", "\r\n"] {
            let scalar = format!("// inert{separator}fnc main():int{{return 42;}}");
            let p = parse(&scalar).expect("line comment must end at separator");
            assert_eq!(eval(&p.result, &[]), Ok(42), "{separator:?}");
            let shielded = format!("// fake /*{separator}fnc main():int{{return 42;}}");
            let shielded_program = parse(&shielded).expect("inert block opener in line comment");
            assert_eq!(eval(&shielded_program.result, &[]), Ok(42), "{separator:?}");
            let nested = format!("/* outer{separator}/* inner */ */ fnc main():int{{return 42;}}");
            let nested_program = parse(&nested).expect("nested block comment remains inert");
            assert_eq!(eval(&nested_program.result, &[]), Ok(42), "{separator:?}");
            let inline = format!("fnc{separator}main():int{{return 42;}}");
            assert!(parse(&inline).is_ok(), "whitespace {separator:?}");

            let pubsub = format!("// inert{separator}runtime_pubsub.publish");
            assert!(
                has_actor_pubsub_surface(&pubsub),
                "pubsub hidden after {separator:?}"
            );
            assert!(
                parse(&pubsub)
                    .unwrap_err()
                    .contains("native ActorGroup/Topic"),
                "actor preflight denied with wrong class after {separator:?}"
            );
            let inert = format!("// runtime_pubsub.publish{separator}fnc main():int{{return 42;}}");
            assert!(!has_actor_pubsub_surface(&inert), "comment was active");
            assert!(parse(&inert).is_ok(), "comment was not inert");

            let pipe = format!("// inert{separator}first pipe second");
            assert!(
                has_actor_pipe_surface(&pipe),
                "actor pipe hidden after {separator:?}"
            );

            let task = format!("fnc main():int{{return task // inert{separator}{{ 42 }};}}");
            assert!(
                parse(&task)
                    .unwrap_err()
                    .contains("EXECUTION_DOMAIN_UNSUPPORTED"),
                "task block was not recognized after {separator:?}"
            );
        }
    }
    #[test]
    fn unicode_security_preflight_rejects_control_separators_even_in_literals() {
        for control in ["\u{0085}", "\u{2028}", "\u{2029}"] {
            for source in [
                format!("// comment{control}\nfnc main():int{{return 42;}}"),
                format!("fnc main():int{{return \"quoted{control}\";}}"),
            ] {
                assert!(
                    parse(&source)
                        .unwrap_err()
                        .contains("source_unicode_control"),
                    "Unicode security control must fail before quote/comment admission"
                );
            }
        }
    }

    #[test]
    fn actor_preflight_cr_comments_end_at_carriage_return() {
        assert!(has_actor_pubsub_surface("// inert\rruntime_pubsub.publish"));
        assert!(has_actor_pipe_surface("// inert\rfirst pipe second"));
        assert!(!has_actor_pubsub_surface(
            "// runtime_pubsub.publish\rfnc main():int{return 1;}"
        ));
    }

    #[test]
    fn scoped_scalar_seq_model_preserves_source_order_and_rejects_invalid_arity() {
        for expression in [
            "seq! (42)",
            "seq! (1,2,42)",
            "seq 1,2,42",
            "seq! 1,2,42",
            "seq!(1,2,42)",
            "(> 1,2,42)",
            "seq! (1,seq! (2,42))",
            "seq! (1,(> 2,42))",
            "seq! (1,2)+40",
            "seq! (1,Integer.bit_and(3,1),42)",
        ] {
            let source = format!("fnc main():int{{return {expression};}}");
            let parsed = parse(&source).expect("scoped scalar seq must parse");
            assert_eq!(eval(&parsed.result, &[]), Ok(42), "{source}");
        }
        for expression in [
            "seq! ()",
            "(>)",
            "seq! (1,)",
            "(> 1,)",
            "seq! (,1)",
            "seq! (1,,2)",
            "seq! (1;2)",
            "(1,2)",
            "seq 1,",
            "seq! 1,",
            "seq(1,42)",
            "seq (1,42)",
            "seq !(1,42)",
        ] {
            let source = format!("fnc main():int{{return {expression};}}");
            assert!(
                parse(&source).is_err(),
                "{source}: invalid seq was admitted"
            );
        }
        let too_many = format!(
            "fnc main():int{{return seq! ({});}}",
            (0..17).map(|n| n.to_string()).collect::<Vec<_>>().join(",")
        );
        assert!(parse(&too_many).unwrap_err().contains("E_SEQ_LIMIT"));
        assert!(parse("fnc main(seq:int):int{return seq;}").is_err());
        let model_trap = parse("fnc main():int{return seq! (9223372036854775807+1,42);}")
            .expect("arithmetic trapping sequence has valid syntax");
        assert_eq!(eval(&model_trap.result, &[]), Err("overflow"));
        let zero_divisor = parse("fnc main():int{return seq! (Integer.rem(8,0),42);}")
            .expect("guarded remainder syntax");
        assert_eq!(eval(&zero_divisor.result, &[]), Err("divisor_zero"));
        // These Program expressions may also be constructed without parsing;
        // the recursive native emitter must never receive unsafe arities.
        assert!(validate_ast_depth(&Expr::Seq(vec![])).is_err());
        assert!(validate_ast_depth(&Expr::Seq(vec![Expr::Literal(1); 17])).is_err());
    }

    #[test]
    fn canonical_scalar_local_slots_distinguish_const_and_val() {
        let parsed = parse("fnc main(a:int):int{const c=2;val v=a+c;return v;}").unwrap();
        assert_eq!(parsed.locals.len(), 1);
        assert_eq!(parsed.result, Expr::Local(0));
        // Ordinary local const is eager, not constexpr-only (#228 / spec #307).
        let implicit = parse("fnc main(a:int):int{int c=a;return c;}").unwrap();
        let explicit = parse("fnc main(a:int):int{const int c=a;return c;}").unwrap();
        assert_eq!(implicit.locals, vec![Expr::Param(0)]);
        assert_eq!(implicit.locals, explicit.locals);
        assert_eq!(implicit.result, explicit.result);
        assert_eq!(implicit.result, Expr::Local(0));
        assert!(parse("fnc main(a:int):int{int c=a;const c=2;return c;}").is_err());
    }

    #[test]
    fn inline_sync_task_scalar_semantics_and_fail_closed_admission() {
        for (source, arguments, expected) in [
            (
                "fnc main():int { do sync task {}; return 42; }",
                &[][..],
                42,
            ),
            (
                "fnc main():int { do sync task<void> { return; }; return 42; }",
                &[],
                42,
            ),
            (
                "fnc main():int { return sync task<int> { return 40+2; }; }",
                &[],
                42,
            ),
            (
                "fnc main(x:int):int { return 1 + sync /*ok*/ task<int> { return x; }; }",
                &[41],
                42,
            ),
            (
                "fnc main():int { return sync task { return sync task<int> { return 42; }; }; }",
                &[],
                42,
            ),
            (
                "fnc main():int { do sync task { do sync task<void> { return; }; return; }; return 42; }",
                &[],
                42,
            ),
            (
                "fnc main():int { do sync task { do sync task {}; return; } return 42; }",
                &[],
                42,
            ),
        ] {
            let p = parse(source).expect("non-suspending inline scalar task");
            assert_eq!(eval(&p.result, arguments), Ok(expected), "{source}");
        }
        for source in [
            "fnc main():int { return task<int> { return 42; }; }",
            "fnc main():int { return task /*c*/ <int> { return 42; }; }",
            "fnc main():int { do task<int> { return 42; }; return 0; }",
            "fnc main():int { return await task<int> { return 42; }; }",
            "fnc main():int { sync task {}; return 42; }",
            "fnc main():int { sync task<void> {}; return 42; }",
            "fnc main():int { return sync task {}; }",
            "fnc main():int { return sync task<void> { return; }; }",
            "fnc main():int { return sync task<int> {}; }",
            "fnc main():int { return sync task<int> { return; }; }",
            "fnc main():int { do sync task<int> {}; return 0; }",
            "fnc main():int { do sync task<int> { return 7; }; return 0; }",
            "fnc main():int { do sync task { return 7; }; return 0; }",
            "fnc main():int { do sync task { return sync task<int> { return 7; }; }; return 0; }",
            "fnc main():int { do sync task<void> { return 7; }; return 0; }",
            "fnc main():int { do sync task { await task<int> { return 1; }; } return 0; }",
            "fnc main():int { return sync task<int> { defer 1; return 42; }; }",
            "fnc main():int { return sync task<int> { task<int> {return 1;}; return 42; }; }",
            "fnc main():int { return sync task<int> { return 7; }; sync task {}; }",
        ] {
            assert!(
                parse(source).is_err(),
                "unsupported guest task admitted: {source}"
            );
        }
        for source in [
            "fnc main():int { do sync task<int> {}; return 42; }",
            "fnc main():int { do sync task<int> { return 1; }; return 42; }",
            "fnc main():int { do sync task { return 1; }; return 42; }",
            "fnc main():int { do sync task<void> { return 1; }; return 42; }",
        ] {
            let diagnostic = parse(source).expect_err("nonvoid do-sync must be rejected");
            assert!(
                diagnostic.contains("E_TASK_RETURN_TYPE"),
                "{source}: {diagnostic}"
            );
        }
        for source in [
            "fnc main():int { sync task {}; return 42; }",
            "fnc main():int { sync task<void> {}; return 42; }",
        ] {
            let diagnostic = parse(source).expect_err("bare inline-void task must be rejected");
            assert!(diagnostic.contains("E_SYNTAX"), "{source}: {diagnostic}");
        }
        let e = parse("fnc main(sync:int):int { return sync; }")
            .expect_err("reserved sync cannot be a parameter");
        assert!(e.contains("E_RESERVED"), "{e}");
        let good = parse("fnc main(sync_data:int):int { return sync_data; }").unwrap();
        assert_eq!(eval(&good.result, &[42]), Ok(42));
        let commented = parse("fnc main():int { /* do sync task<int> { } */ return 42; }").unwrap();
        assert_eq!(eval(&commented.result, &[]), Ok(42));
    }

    #[test]
    fn scoped_telemetry_is_bounded_and_does_not_hide_runtime_locals() {
        let program =
            parse("fnc main():int{using telemetry.span(\"outer\") as span{return 42;}}").unwrap();
        assert!(matches!(&program.trace_steps[..], [TraceStep::Begin(name)] if name == "outer"));
        let plain = parse("fnc main():int{return 42;}").unwrap();
        assert!(plain.trace_steps.is_empty());
        for source in [
            "fnc main(a:int):int{val x=a;using telemetry.span(\"s\") as span{return x;}}",
            "fnc main():int{using telemetry.span(\"\") as span{return 42;}}",
            "fnc main(a:int):int{using telemetry.span(\"s\") as a{return 42;}}",
        ] {
            assert!(parse(source).is_err(), "{source}");
        }
    }
}

// Opt-in restricted durable Counter source admission. Use the existing
// lexer, not the scalar program parser, and consume the complete source.
// Reject comments/directives in this initial profile to avoid divergence.
pub fn durable_counter_descriptor(source: &str) -> Result<Vec<u8>, String> {
    let deny = || "E_DURABLE_COUNTER_ACTOR_ABI".to_owned();
    if source.len() > 16384
        || source
            .bytes()
            .any(|b| b >= 127 || (b < 32 && !b"\t\r\n".contains(&b)))
        || source.contains('/')
    {
        return Err(deny());
    }
    validate_source_envelope(source)?;
    let mut p = Parser::new(source)?;
    fn expect<'a>(p: &mut Parser<'a>, tokens: &[Token<'a>]) -> Result<(), String> {
        for &token in tokens {
            if !p.take(token)? {
                return Err("E_DURABLE_COUNTER_ACTOR_ABI".into());
            }
        }
        Ok(())
    }
    use Token::{End, Number, Punct, Word};
    expect(
        &mut p,
        &[
            Word("define"),
            Word("durable"),
            Word("actor"),
            Word("Counter"),
            Word("as"),
            Word("state"),
        ],
    )?;
    // The typed state block and the original broker spelling share one ABI.
    let block = p.take(Punct(b'{'))?;
    if block {
        expect(&mut p, &[Word("let"), Word("int")])?;
    }
    let field = match p.current {
        Word(v @ ("count" | "balance")) => v,
        _ => return Err(deny()),
    };
    expect(&mut p, &[Word(field)])?;
    if !block {
        expect(&mut p, &[Punct(b':'), Word("int")])?;
    }
    let explicit_set = block && p.take(Punct(b':'))?;
    if !explicit_set {
        expect(&mut p, &[Punct(b'=')])?;
    }
    expect(&mut p, &[Number("0"), Punct(b';')])?;
    if block {
        expect(&mut p, &[Punct(b'}')])?;
    }
    expect(
        &mut p,
        &[
            Word("receive"),
            Punct(b'('),
            Word("ActorMail"),
            Punct(b'<'),
            Word("int"),
            Punct(b'>'),
        ],
    )?;
    let mail = match p.current {
        Word(v @ ("mail" | "event")) => v,
        _ => return Err(deny()),
    };
    expect(&mut p, &[Word(mail), Punct(b')')])?;
    // The scalar lexer splits operators. Do not join across whitespace.
    let compound = |p: &mut Parser<'_>, left, right| {
        if p.current != Punct(left) || source.as_bytes().get(p.pos) != Some(&right) {
            return Err(deny());
        }
        expect(p, &[Punct(left), Punct(right)])
    };
    if explicit_set {
        expect(
            &mut p,
            &[
                Punct(b':'),
                Word("void"),
                Word("using"),
                Word("state"),
                Punct(b'.'),
                Word("write"),
                Punct(b'{'),
            ],
        )?;
    } else {
        compound(&mut p, b'-', b'>')?;
        expect(&mut p, &[Word("void"), Punct(b'{')])?;
    }
    // Every actor, durable ones included, reaches its state through handle_state.
    let mut scan = Parser::new(source)?;
    let mut seen = [End; 3];
    while scan.current != End {
        seen = [seen[1], seen[2], scan.current];
        if seen == [Word("self"), Punct(b'.'), Word(field)] {
            return Err(format!(
                "E_SEALED: actor state '{field}' is reachable only through self.handle_state"
            ));
        }
        scan.next()?;
    }
    // One guarded update: self.handle_state(critical-write |s| -> { s.f = s.f + mail.value; });
    if p.current == Word("self") {
        expect(&mut p, &[Word("self"), Punct(b'.')])?;
    }
    expect(
        &mut p,
        &[
            Word("handle_state"),
            Punct(b'('),
            Word("critical"),
            Punct(b'-'),
            Word("write"),
            Punct(b'|'),
        ],
    )?;
    let guard = match p.current {
        Word(v)
            if v != field
                && v != mail
                && !["self", "handle_state", "critical", "read", "write", "value"].contains(&v) =>
        {
            v
        }
        _ => return Err(deny()),
    };
    expect(&mut p, &[Word(guard), Punct(b'|')])?;
    compound(&mut p, b'-', b'>')?;
    expect(&mut p, &[Punct(b'{')])?;
    if explicit_set {
        expect(&mut p, &[Word("set")])?;
    }
    expect(&mut p, &[Word(guard), Punct(b'.'), Word(field)])?;
    if explicit_set && p.current == Punct(b'+') {
        compound(&mut p, b'+', b'=')?;
    } else {
        if explicit_set {
            expect(&mut p, &[Word("<-")])?;
        } else {
            expect(&mut p, &[Punct(b'=')])?;
        }
        expect(
            &mut p,
            &[Word(guard), Punct(b'.'), Word(field), Punct(b'+')],
        )?;
    }
    expect(
        &mut p,
        &[
            Word(mail),
            Punct(b'.'),
            Word("value"),
            Punct(b';'),
            Punct(b'}'),
            Punct(b')'),
            Punct(b';'),
            Punct(b'}'),
            Word("end"),
        ],
    )?;
    if p.current != End {
        return Err(deny());
    }
    fn fnv(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf29ce484222325, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
        })
    }
    let mut sig = b"atto.actor.state.schema.v1\0".to_vec();
    for name in ["Counter", field] {
        sig.extend_from_slice(&(name.len() as u32).to_le_bytes());
        sig.extend_from_slice(name.as_bytes());
    }
    sig.push(1);
    let mut snapshot = b"ATTOST01\x01".to_vec();
    snapshot.extend_from_slice(&fnv(&sig).to_le_bytes());
    snapshot.extend_from_slice(&1u16.to_le_bytes());
    snapshot.push(1);
    snapshot.extend_from_slice(&0u64.to_le_bytes());
    snapshot.extend_from_slice(&fnv(&snapshot).to_le_bytes());
    let mut descriptor = vec![1, 7];
    descriptor.extend_from_slice(b"Counter");
    descriptor.push(field.len() as u8);
    descriptor.extend_from_slice(field.as_bytes());
    descriptor.extend_from_slice(&[1, 36]);
    descriptor.extend_from_slice(&snapshot);
    Ok(descriptor)
}

// Restricted schema-only profile, separate from executable actor lowering.
// Exact ASCII token stream, no comments/directives, bounded signed literals.
pub fn durable_scalar_schema(source: &str) -> Result<(Vec<u8>, Vec<u8>), String> {
    let deny = || "E_DURABLE_SCALAR_SCHEMA_V1".to_owned();
    if source.len() > 16384
        || source
            .bytes()
            .any(|b| b >= 127 || (b < 32 && !b"\t\r\n".contains(&b)))
        || source.contains('/')
    {
        return Err(deny());
    }
    validate_source_envelope(source)?;
    let mut p = Parser::new(source)?;
    use Token::{End, Number, Punct, Word};
    fn take<'a>(p: &mut Parser<'a>, token: Token<'a>) -> Result<(), String> {
        if p.take(token)? {
            Ok(())
        } else {
            Err("E_DURABLE_SCALAR_SCHEMA_V1".into())
        }
    }
    fn name<'a>(p: &mut Parser<'a>) -> Result<&'a str, String> {
        const RESERVED: &str = " define pub private durable persistent actor as state end int bool true false self receive init fnc mtd let val mut const return await suspends susp async critical using with import namespace module class struct contract enum new spawn stop if else match on default void ";
        if let Word(n) = p.current
            && !n.is_empty()
            && n.len() <= 128
            && n.bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && !RESERVED.contains(&format!(" {n} "))
        {
            take(p, Word(n))?;
            return Ok(n);
        }
        Err("E_DURABLE_SCALAR_SCHEMA_V1".into())
    }
    fn sized(sig: &mut Vec<u8>, n: &str) {
        sig.extend_from_slice(&(n.len() as u32).to_le_bytes());
        sig.extend_from_slice(n.as_bytes());
    }
    fn fnv(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf29ce484222325, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
        })
    }
    for word in ["define", "durable", "actor"] {
        take(&mut p, Word(word))?;
    }
    let mut sig = b"atto.actor.state.schema.v1\0".to_vec();
    sized(&mut sig, name(&mut p)?);
    take(&mut p, Word("as"))?;
    let mut names = std::collections::BTreeSet::new();
    let mut tags = Vec::new();
    let mut payload = Vec::new();
    let state = p.take(Word("state"))?;
    let block = state && p.take(Punct(b'{'))?;
    let mut another = if block {
        p.current != Punct(b'}')
    } else {
        state
    };
    while another {
        if tags.len() >= 256 {
            return Err(deny());
        }
        let (field, ty) = if block {
            take(&mut p, Word("let"))?;
            let ty = p.current;
            p.next()?;
            let field = name(&mut p)?;
            take(&mut p, Punct(b':'))?;
            (field, ty)
        } else {
            let field = name(&mut p)?;
            take(&mut p, Punct(b':'))?;
            let ty = p.current;
            p.next()?;
            take(&mut p, Punct(b'='))?;
            (field, ty)
        };
        if !names.insert(field) {
            return Err(deny());
        }
        sized(&mut sig, field);
        let tag = match ty {
            Word("int") => 1u8,
            Word("bool") => 2u8,
            _ => return Err(deny()),
        };
        tags.push(tag);
        sig.push(tag);
        payload.push(tag);
        if tag == 1 {
            let neg = p.take(Punct(b'-'))?;
            let lit = match p.current {
                Number(n) => n,
                _ => return Err(deny()),
            };
            if lit.is_empty()
                || lit.len() > 19
                || (lit.len() > 1 && lit.starts_with('0'))
                || !lit.bytes().all(|b| b.is_ascii_digit())
            {
                return Err(deny());
            }
            take(&mut p, Number(lit))?;
            let text = if neg {
                format!("-{lit}")
            } else {
                lit.to_owned()
            };
            let value = text.parse::<i64>().map_err(|_| deny())?;
            payload.extend_from_slice(&value.to_le_bytes());
        } else {
            let value = match p.current {
                Word("true") => 1,
                Word("false") => 0,
                _ => return Err(deny()),
            };
            let token = p.current;
            take(&mut p, token)?;
            payload.push(value);
        }
        take(&mut p, Punct(b';'))?;
        another = if block {
            p.current != Punct(b'}')
        } else {
            p.take(Word("state"))?
        };
    }
    if block {
        take(&mut p, Punct(b'}'))?;
    }
    take(&mut p, Word("end"))?;
    if p.current != End {
        return Err(deny());
    }
    let mut initial = b"ATTOST01\x01".to_vec();
    initial.extend_from_slice(&fnv(&sig).to_le_bytes());
    initial.extend_from_slice(&(tags.len() as u16).to_le_bytes());
    initial.extend_from_slice(&payload);
    let checksum = fnv(&initial);
    initial.extend_from_slice(&checksum.to_le_bytes());
    Ok((initial, tags))
}

#[path = "scalar_library.rs"]
pub mod scalar_library;

#[path = "frontend/physical_layout.rs"]
pub(crate) mod physical_layout;
#[path = "frontend/point_placement.rs"]
pub(crate) mod point_placement;

#[cfg(test)]
mod canonical_stdout_scalar_admission_tests {
    use super::{has_canonical_stdout_call, parse, parse_verified_strict_i64};
    #[test]
    fn canonical_aliases_are_denied_before_scalar_lowering() {
        for call in [
            "stdio.out.write(\"A\")",
            "process.stdout.write(\"A\")",
            "stdio /* nested /* comment */ */ .out.write(\"A\")",
            "process.stdout . write(\"A\")",
        ] {
            let source = format!("pub fnc main():int {{ {call}; return 42; }}");
            for result in [parse(&source), parse_verified_strict_i64(&source)] {
                assert!(
                    result
                        .expect_err("must reject")
                        .contains("E_STDOUT_PROFILE_UNSUPPORTED")
                );
            }
        }
    }
    #[test]
    fn stdout_detection_does_not_match_inert_or_qualified_tokens() {
        for source in [
            "// stdio.out.write(42)\nfnc main():int{return 42;}",
            "/* process.stdout.write(42) */ fnc main():int{return 42;}",
            "fnc main():int{return \"stdio.out.write(42)\";}",
            "fnc main():int{return obj.process.stdout.write(42);}",
        ] {
            assert!(!has_canonical_stdout_call(source));
        }
        assert!(parse("fnc main():int{return 42; /* process.stdout.write(42) */}").is_ok());
    }
}

#[path = "frontend/native_readonly.rs"]
pub(crate) mod native_readonly;

// Closed hosted literal profile; existing pure scalar admission is unchanged.
pub(crate) struct HostedStdioPlan {
    pub records: Vec<(Vec<u8>, u8)>,
    pub result: i64,
    pub endpoint_mode: bool,
}
pub(crate) fn hosted_stdio_plan(source: &str) -> Result<HostedStdioPlan, String> {
    fn deny() -> String {
        "E_HOSTED_STDIO_PROFILE: unsupported literal record or envelope".into()
    }
    fn expect(p: &mut Parser<'_>, t: Token<'_>) -> Result<(), String> {
        if p.current != t {
            return Err(deny());
        }
        p.next()
    }
    fn integer(p: &mut Parser<'_>) -> Result<i64, String> {
        let neg = p.take(Token::Punct(b'-'))?;
        let Token::Number(raw) = p.current else {
            return Err(deny());
        };
        if raw.len() > 64
            || raw.starts_with('_')
            || raw.ends_with('_')
            || raw.contains("__")
            || !raw.bytes().all(|b| b.is_ascii_digit() || b == b'_')
        {
            return Err(deny());
        }
        let digits = raw.replace('_', "");
        let text = if neg { format!("-{digits}") } else { digits };
        let n = text.parse::<i64>().map_err(|_| deny())?;
        p.next()?;
        Ok(n)
    }
    fn value(p: &mut Parser<'_>) -> Result<String, String> {
        match p.current {
            Token::Word("true") => {
                p.next()?;
                Ok("true".into())
            }
            Token::Word("false") => {
                p.next()?;
                Ok("false".into())
            }
            Token::Quoted(raw) => {
                if !raw.starts_with('"') || !raw.ends_with('"') || raw.len() < 2 {
                    return Err(deny());
                }
                let mut chars = raw[1..raw.len() - 1].chars();
                let mut out = String::new();
                while let Some(ch) = chars.next() {
                    if ch.is_control() {
                        return Err(deny());
                    }
                    if ch != '\\' {
                        out.push(ch);
                        continue;
                    }
                    match chars.next() {
                        Some('n') => out.push('\n'),
                        Some('r') => out.push('\r'),
                        Some('t') => out.push('\t'),
                        Some('\\') => out.push('\\'),
                        Some('"') => out.push('"'),
                        Some('u') => {
                            let mut n = 0u32;
                            for _ in 0..4 {
                                n = n * 16
                                    + chars.next().and_then(|c| c.to_digit(16)).ok_or_else(deny)?;
                            }
                            out.push(char::from_u32(n).ok_or_else(deny)?);
                        }
                        _ => return Err(deny()),
                    }
                }
                p.next()?;
                Ok(out)
            }
            _ => Ok(integer(p)?.to_string()),
        }
    }
    if source.len() > 16384 {
        return Err(deny());
    }
    let mut p = Parser::new(source)?;
    p.take(Token::Word("pub"))?;
    for t in [
        Token::Word("fnc"),
        Token::Word("main"),
        Token::Punct(b'('),
        Token::Punct(b')'),
        Token::Punct(b':'),
        Token::Word("int"),
        Token::Punct(b'{'),
    ] {
        expect(&mut p, t)?
    }
    let mut records = Vec::new();
    let mut total = 0usize;
    let mut endpoint_mode = false;
    while matches!(p.current, Token::Word("stdio" | "process")) {
        let process = p.take(Token::Word("process"))?;
        if !process {
            expect(&mut p, Token::Word("stdio"))?;
        }
        expect(&mut p, Token::Punct(b'.'))?;
        let endpoint = process || matches!(p.current, Token::Word("out" | "err" | "meta"));
        let sink;
        let (space, lf) = if endpoint {
            sink = if p.take(Token::Word(if process { "stderr" } else { "err" }))? {
                1
            } else if p.take(Token::Word(if process { "stdmeta" } else { "meta" }))? {
                2
            } else {
                expect(&mut p, Token::Word(if process { "stdout" } else { "out" }))?;
                0
            };
            expect(&mut p, Token::Punct(b'.'))?;
            expect(&mut p, Token::Word("write_line"))?;
            endpoint_mode = true;
            (false, true)
        } else {
            sink = 0;
            let mode = match p.current {
                Token::Word("print") => (false, false),
                Token::Word("println") => (false, true),
                Token::Word("log") => (true, true),
                _ => return Err(deny()),
            };
            p.next()?;
            mode
        };
        expect(&mut p, Token::Punct(b'('))?;
        if endpoint && !matches!(p.current, Token::Quoted(_)) {
            return Err(deny());
        }
        let mut record = String::new();
        let mut count = 0;
        if !p.take(Token::Punct(b')'))? {
            loop {
                if count == if endpoint { 1 } else { 32 } {
                    return Err(deny());
                }
                if count > 0 && space {
                    record.push(' ')
                }
                record.push_str(&value(&mut p)?);
                count += 1;
                if !p.take(Token::Punct(b','))? {
                    break;
                }
            }
            expect(&mut p, Token::Punct(b')'))?;
        }
        expect(&mut p, Token::Punct(b';'))?;
        if lf {
            record.push('\n')
        }
        if sink == 2 && record.len() > 256 {
            return Err(deny());
        }
        total = total.checked_add(record.len()).ok_or_else(deny)?;
        if total > 16384 || records.len() >= 256 {
            return Err(deny());
        }
        if !record.is_empty() {
            records.push((record.into_bytes(), sink))
        }
    }
    expect(&mut p, Token::Word("return"))?;
    let result = integer(&mut p)?;
    expect(&mut p, Token::Punct(b';'))?;
    expect(&mut p, Token::Punct(b'}'))?;
    if p.current != Token::End || !(0..=63).contains(&result) {
        return Err(deny());
    }
    Ok(HostedStdioPlan {
        records,
        result,
        endpoint_mode,
    })
}

// Closed scalar diagnostic pilot: authenticate the entire original token
// sequence, then invoke the same expression lookup and full scalar parser.
// Unsupported reserved/contextual tokens never qualify as unresolved names.
// Shared with the binary's diagnostic command; the host library does not publish it.
#[allow(dead_code)]
pub(crate) enum PortableCheck<'a> {
    Accepted(Program),
    Unresolved { subject: &'a str, start: usize },
    Unsupported,
}
#[allow(dead_code)] // Used by the binary frontend, not the host library.
pub(crate) fn portable_check(text: &str) -> PortableCheck<'_> {
    use PortableCheck::*;
    if validate_source_envelope(text).is_err() || preflight_execution_domains(text).is_err() {
        return Unsupported;
    }
    let Ok(mut p) = Parser::new(text) else {
        return Unsupported;
    };
    for token in [
        Token::Word("pub"),
        Token::Word("fnc"),
        Token::Word("main"),
        Token::Punct(b'('),
        Token::Punct(b')'),
        Token::Punct(b':'),
        Token::Word("int"),
        Token::Punct(b'{'),
        Token::Word("return"),
    ] {
        if p.expect(token).is_err() {
            return Unsupported;
        }
    }
    let candidate = p.current;
    let end = p.pos;
    if !matches!(candidate, Token::Word(_) | Token::Number(_)) {
        return Unsupported;
    }
    // Verify the remaining source with an independent lexer cursor, not substring matching.
    let Ok(mut scan) = Parser::new(text) else {
        return Unsupported;
    };
    for _ in 0..9 {
        if scan.next().is_err() {
            return Unsupported;
        }
    }
    if scan.next().is_err()
        || scan.expect(Token::Punct(b';')).is_err()
        || scan.expect(Token::Punct(b'}')).is_err()
        || scan.current != Token::End
    {
        return Unsupported;
    }
    match parse(text) {
        Ok(program) => Accepted(program),
        Err(_) => {
            let Token::Word(name) = candidate else {
                return Unsupported;
            };
            let mut bytes = name.bytes();
            if name.len() > 128
                || !bytes
                    .next()
                    .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
                || !bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || is_java_v1_reserved_parameter_name(name)
                || matches!(
                    name,
                    "sync"
                        | "task"
                        | "critical"
                        | "suspends"
                        | "Integer"
                        | "Pair"
                        | "Entry"
                        | "io"
                        | "stdio"
                        | "print"
                        | "rt"
                        | "int"
                        | "bool"
                        | "i32"
                        | "i64"
                        | "u64"
                        | "uint"
                        | "pipe"
                        | "rpipe"
                        | "Option"
                        | "Result"
                        | "None"
                        | "Some"
                        | "Ok"
                        | "Err"
                )
            {
                return Unsupported;
            }
            // Stage-0's legacy fallback conflates unknown/unsupported names.
            // Only this bounded grammar and typed lookup witness may map it.
            if p.atom(0).is_ok() {
                return Unsupported;
            }
            let Some((subject, start)) = p.portable_unresolved else {
                return Unsupported;
            };
            if subject != name
                || start.checked_add(name.len()) != Some(end)
                || text.get(start..end) != Some(name)
            {
                return Unsupported;
            }
            Unresolved { subject, start }
        }
    }
}

#[cfg(test)]
mod local_sigil_v2_tests {
    use super::*;
    #[test]
    fn aliases_are_fixed_and_scalar_only() {
        for d in [
            "@x=42;",
            "@ x:int=42;",
            "@ int x=42;",
            "int @x=42;",
            "@mut x=42;",
            "@ mut x:int=42;",
            "int @ mut x=42;",
            "val mut x=42;",
        ] {
            assert!(
                parse(&format!("pub fnc main():int{{{d}return x;}}")).is_ok(),
                "{d}"
            );
        }
        for d in [
            "@x=1;set x<-42;return x;",
            "val mut x=1;set x<-42;return x;",
            "int @ int x=42;return x;",
            "@ x=42;return @x;",
            "@ x=1;@ x=42;return x;",
            "val mut mut=42;return mut;",
            "@Inject x=42;return x;",
        ] {
            assert!(parse(&format!("pub fnc main():int{{{d}}}")).is_err(), "{d}");
        }
    }
}

#[cfg(test)]
mod removed_rt_fail_v1_tests {
    use super::*;
    #[test]
    fn removed_operation_before_scalar_lowering() {
        for pair in [
            "rt fail",
            "rt\tfail",
            "rt\nfail",
            "rt /* outer /* nested */ */ fail",
            "rt // comment\n fail",
        ] {
            let source = format!("fnc main():int{{{pair}(\"bad\"); return 42;}}");
            let err = parse(&source).unwrap_err();
            assert!(err.contains("E_REMOVED_RT_FAIL"), "{pair}: {err}");
            assert!(
                Parser::new(pair)
                    .err()
                    .is_some_and(|e| e.contains("E_REMOVED_RT_FAIL"))
            );
        }
        for source in [
            "fnc main():int{/* rt fail /* nested */ */ return 42;}",
            "fnc main():int{return 42;} // rt fail",
            "fnc main(rt_failure:int):int{return rt_failure;}",
        ] {
            assert!(parse(source).is_ok(), "{source}");
        }
    }
}

#[test]
fn grouped_getter_admission() {
    assert!(
        parse("pub fnc main(): int { val c = new Counter(); return 0; }")
            .unwrap_err()
            .contains("E_ACTOR_MEMORY_GUEST_UNSUPPORTED")
    );
    for src in [
        include_str!("../fixtures/grouped-impl-v1/class-local.atto"),
        include_str!("../fixtures/grouped-impl-v1/struct-grouped.atto"),
    ] {
        for n in [0, 42, 73, i64::MAX] {
            let program = parse(&src.replace("42", &n.to_string())).unwrap();
            assert_eq!(program.result, Expr::Literal(n));
            assert!(program.locals.is_empty() && program.parameters.is_empty());
        }
        assert!(parse(&src.replace("reading();", "missing();")).is_err());
        assert!(parse(&src.replace("42", "9223372036854775808")).is_err());
        assert!(parse(&src.replace("pub mtd", "private mtd")).is_err());
    }
    assert!(
        parse(include_str!(
            "../fixtures/grouped-impl-v1/missing-owner.atto"
        ))
        .is_err()
    );
    assert!(
        parse(include_str!(
            "../fixtures/grouped-impl-v1/duplicate-block.atto"
        ))
        .is_err()
    );
}
