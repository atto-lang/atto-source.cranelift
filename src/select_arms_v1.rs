//! Portable static select arms, profile v1. Canonical source:
//! atto-common-source/shared/select_arms_v1/select_arms_v1.rs
//!
//! Checks a closed, single-owner `main` that uses `select` with `case`, `when`,
//! `upon`, `ready` and `once` arms, then lowers it to scalar Atto. Channels are
//! local and writes are unconditional, so which arm wins is known at compile
//! time. Loops are followed pass by pass, so a loop exit must be known too. The
//! guest still computes every payload and arm body. Anything whose readiness is not known statically is rejected.
//!
//! Every port must produce the same bytes for the same source, including the
//! text of a rejection. Do not edit a vendored copy.
use std::collections::{BTreeMap, BTreeSet};

type R<T> = Result<T, String>;
type Vars = BTreeSet<usize>;

const SOURCE_LIMIT: usize = 65536;
const DEPTH_LIMIT: usize = 64;
const OPERATOR_LIMIT: usize = 256;
const ARM_LIMIT: usize = 64;
const GROUP_LIMIT: usize = 16;
const ENDPOINT_LIMIT: usize = 256;
const STATEMENT_LIMIT: usize = 256;
const HELPER_LIMIT: usize = 1024;
const CAPTURE_LIMIT: usize = 8;
const CAPACITY_LIMIT: u64 = 256;
const COUNT_LIMIT: u64 = 2147483647;
const LOOP: &str = "loop cannot be followed";
const MAX: u64 = i64::MAX as u64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ty {
    Int,
    Bool,
}

fn ty_name(t: Ty) -> &'static str {
    match t {
        Ty::Int => "int",
        Ty::Bool => "bool",
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Word,
    Int,
    Sym,
    End,
}

#[derive(Clone)]
struct Token {
    kind: Kind,
    text: String,
    line: usize,
    col: usize,
    // True when no space separates this token from the previous one.
    joined: bool,
}

fn error(code: &str, message: &str, line: usize, col: usize) -> String {
    format!("E_SELECT_ARMS_{code}: {message} at {line}:{col}")
}

fn lex(source: &str) -> R<Vec<Token>> {
    let b = source.as_bytes();
    if b.len() > SOURCE_LIMIT {
        return Err(error("LIMIT", "source exceeds 65536 bytes", 1, 1));
    }
    let (mut out, mut i, mut line, mut start, mut last) = (vec![], 0, 1, 0, usize::MAX);
    while i < b.len() {
        let c = b[i];
        let col = i - start + 1;
        if c == b'\n' {
            i += 1;
            line += 1;
            start = i;
            continue;
        }
        if c == b' ' || c == b'\t' || c == b'\r' {
            i += 1;
            continue;
        }
        if c == b'/' && b.get(i + 1) == Some(&b'/') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        let from = i;
        let kind = if c.is_ascii_alphabetic() || c == b'_' {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            Kind::Word
        } else if c.is_ascii_digit() {
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'_') {
                i += 1;
            }
            Kind::Int
        } else {
            let pair = if i + 1 < b.len() { &b[i..i + 2] } else { &b[i..i + 1] };
            let wide: [&[u8]; 10] =
                [b">>", b"<<", b"->", b"=>", b"&&", b"||", b"==", b"!=", b"<=", b">="];
            if wide.contains(&pair) {
                i += 2;
            } else if b"(){}<>,;:.=+-*!^".contains(&c) {
                i += 1;
            } else {
                return Err(error("SYNTAX", "unsupported character", line, col));
            }
            Kind::Sym
        };
        let (kind, text) = match &source[from..i] {
            "and" => (Kind::Sym, "&&"),
            "or" => (Kind::Sym, "||"),
            text => (kind, text),
        };
        out.push(Token { kind, text: text.to_string(), line, col, joined: from == last });
        last = i;
    }
    let col = b.len() - start + 1;
    out.push(Token { kind: Kind::End, text: String::new(), line, col, joined: false });
    Ok(out)
}

#[derive(Clone)]
enum Expr {
    Lit(i64),
    Flag(bool),
    // A value already held by the owner.
    Local(usize, Ty),
    // A payload bound by the arm, by source ordinal.
    Input(usize, Ty),
    Selected(usize),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Arith(&'static str, Box<Expr>, Box<Expr>),
    Compare(&'static str, Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
}

// The int literal for `n`. Negative literals are spelled as a subtraction.
fn literal(n: i64) -> String {
    match n {
        i64::MIN => "(0 - 9223372036854775807 - 1)".into(),
        n if n < 0 => format!("(0 - {})", -n),
        n => n.to_string(),
    }
}

fn type_of(e: &Expr) -> Ty {
    match e {
        Expr::Lit(_) | Expr::Neg(_) | Expr::Arith(..) => Ty::Int,
        Expr::Local(_, t) | Expr::Input(_, t) => *t,
        Expr::If(_, a, _) => type_of(a),
        _ => Ty::Bool,
    }
}

// Ordinals proven present when `e` evaluates to `value`.
fn facts(e: &Expr, value: bool) -> Vars {
    match e {
        Expr::Selected(i) if value => [*i].into(),
        Expr::Not(x) => facts(x, !value),
        Expr::And(a, b) if value => &facts(a, true) | &facts(b, true),
        Expr::Or(a, b) if !value => &facts(a, false) | &facts(b, false),
        _ => Vars::new(),
    }
}

struct Channel {
    ty: Ty,
    capacity: usize,
    queue: Vec<usize>,
}

struct Arm {
    channels: Vec<usize>,
    take: usize,
    body: Expr,
    // How often this arm may win in one loop activation, and its counter.
    limit: u64,
    wins: usize,
}

struct Site {
    arms: Vec<Arm>,
    ty: Ty,
    // Winning arm and the value taken for each of its inputs.
    winner: Option<(usize, Vec<Option<usize>>)>,
    // `first` always scans from the top. Otherwise the scan starts at `turn`.
    first: bool,
    turn: usize,
    // Arms before the default.
    live: usize,
}

// One run of a loop. Names from `from` on belong to the current pass.
struct Activation {
    from: usize,
    counters: BTreeMap<usize, usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Exit {
    None,
    Continue,
    Break,
}

#[derive(Clone, Copy)]
enum Slot {
    // The last field is true for `let`, which `set` may change.
    Value(usize, Ty, bool),
    Channel(usize),
    Future { site: usize, used: bool, line: usize, col: usize, nest: usize },
}

struct Input {
    name: String,
    ty: Ty,
}

struct Scope {
    inputs: Vec<Input>,
    partial: bool,
    proven: Vars,
}

#[derive(Clone)]
struct Code {
    text: String,
    vars: Vars,
}

struct Compiler {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
    operators: usize,
    slots: BTreeMap<String, Slot>,
    channels: Vec<Channel>,
    sites: Vec<Site>,
    scope: Option<Scope>,
    values: usize,
    helpers: Vec<String>,
    body: Vec<String>,
    // What each stored value computes, or None after an overflow.
    known: Vec<Option<i64>>,
    // Declared names in order, so that a loop pass can drop its own.
    names: Vec<String>,
    counters: Vec<u64>,
    loops: Vec<Activation>,
    steps: usize,
    // Check only: no commits, writes or output.
    dry: bool,
    selects: bool,
    // Inside a guard, where a bare `>` closes the policy list.
    angle: bool,
}

const RESERVED: &str = " pub susp suspends fnc int i64 int64 bool if then else fi true false \
 val let const mut select await writech readch return nb try do Channel Future over end default \
 loop while for break continue set ";

impl Compiler {
    fn peek(&self) -> &Token {
        &self.tokens[self.at]
    }
    fn next_is(&self, ahead: usize, text: &str) -> bool {
        let t = &self.tokens[(self.at + ahead).min(self.tokens.len() - 1)];
        t.kind != Kind::End && t.kind != Kind::Int && t.text == text
    }
    fn is(&self, text: &str) -> bool {
        self.next_is(0, text)
    }
    fn eat(&mut self, text: &str) -> bool {
        let found = self.is(text);
        if found {
            self.at += 1;
        }
        found
    }
    // Two symbols written without a space, such as `+=` or `..`.
    fn pair(&mut self, a: &str, b: &str) -> bool {
        let found = self.is(a) && self.next_is(1, b) && self.tokens[self.at + 1].joined;
        if found {
            self.at += 2;
        }
        found
    }
    fn fail<T>(&self, code: &str, message: &str) -> R<T> {
        let t = self.peek();
        Err(error(code, message, t.line, t.col))
    }
    fn fail_at<T>(&self, at: usize, code: &str, message: &str) -> R<T> {
        let t = &self.tokens[at];
        Err(error(code, message, t.line, t.col))
    }
    fn need(&mut self, text: &str) -> R<()> {
        if self.eat(text) {
            return Ok(());
        }
        self.fail("SYNTAX", &format!("expected {text}"))
    }
    fn name(&mut self) -> R<String> {
        let t = self.peek();
        if t.kind != Kind::Word || t.text == "_" || RESERVED.contains(&format!(" {} ", t.text)) {
            return self.fail("SYNTAX", "expected a name");
        }
        let text = t.text.clone();
        self.at += 1;
        Ok(text)
    }
    fn enter(&mut self) -> R<()> {
        self.depth += 1;
        if self.depth > DEPTH_LIMIT {
            return self.fail("LIMIT", "nesting exceeds 64");
        }
        Ok(())
    }
    fn operator(&mut self) -> R<()> {
        self.operators += 1;
        if self.operators > OPERATOR_LIMIT {
            return self.fail("LIMIT", "expression exceeds 256 operators");
        }
        self.at += 1;
        Ok(())
    }
    fn number(&mut self, max: u64, code: &str) -> R<u64> {
        if self.peek().kind != Kind::Int {
            return self.fail("SYNTAX", "expected an integer literal");
        }
        let mut n: u64 = 0;
        for c in self.peek().text.bytes().filter(|c| *c != b'_') {
            let digit = u64::from(c - b'0');
            if n > (max - digit.min(max)) / 10 {
                return self.fail(code, "integer out of range");
            }
            n = n * 10 + digit;
        }
        self.at += 1;
        Ok(n)
    }
    fn try_type(&mut self) -> Option<Ty> {
        if self.eat("int") || self.eat("i64") || self.eat("int64") {
            return Some(Ty::Int);
        }
        if self.eat("bool") {
            return Some(Ty::Bool);
        }
        None
    }
    fn scalar_type(&mut self) -> R<Ty> {
        match self.try_type() {
            Some(t) => Ok(t),
            None => self.fail("TYPE", "expected int or bool"),
        }
    }
    fn type_argument(&mut self) -> R<Ty> {
        self.need("<")?;
        let t = self.scalar_type()?;
        self.need(">")?;
        Ok(t)
    }
    fn expect_type(&self, at: usize, got: Ty, want: Ty) -> R<()> {
        if got == want {
            return Ok(());
        }
        let message = format!("expected {}, got {}", ty_name(want), ty_name(got));
        self.fail_at(at, "TYPE", &message)
    }

    // Expressions. Precedence: || then && then comparison then + - then *.
    fn expr(&mut self) -> R<Expr> {
        self.enter()?;
        let mut left = self.conjunction()?;
        while self.is("||") {
            left = self.logic(left, false)?;
        }
        self.depth -= 1;
        Ok(left)
    }
    fn conjunction(&mut self) -> R<Expr> {
        let mut left = self.comparison()?;
        while self.is("&&") {
            left = self.logic(left, true)?;
        }
        Ok(left)
    }
    fn logic(&mut self, left: Expr, and: bool) -> R<Expr> {
        let at = self.at;
        self.operator()?;
        self.expect_type(at, type_of(&left), Ty::Bool)?;
        // The right side runs only when the left side did not decide.
        let saved = self.assume(&left, and);
        let start = self.at;
        let right = if and { self.comparison()? } else { self.conjunction()? };
        self.restore(saved);
        self.expect_type(start, type_of(&right), Ty::Bool)?;
        let (a, b) = (Box::new(left), Box::new(right));
        Ok(if and { Expr::And(a, b) } else { Expr::Or(a, b) })
    }
    fn assume(&mut self, e: &Expr, value: bool) -> Vars {
        match &mut self.scope {
            Some(s) => {
                let saved = s.proven.clone();
                s.proven.extend(facts(e, value));
                saved
            }
            None => Vars::new(),
        }
    }
    fn restore(&mut self, saved: Vars) {
        if let Some(s) = &mut self.scope {
            s.proven = saved;
        }
    }
    fn relation(&self, op: &str) -> bool {
        self.is(op) && !(self.angle && op == ">")
    }
    fn comparison(&mut self) -> R<Expr> {
        let start = self.at;
        let left = self.sum()?;
        for op in ["==", "!=", "<=", ">=", "<", ">"] {
            if !self.relation(op) {
                continue;
            }
            self.operator()?;
            let from = self.at;
            let right = self.sum()?;
            if op != "==" && op != "!=" {
                self.expect_type(start, type_of(&left), Ty::Int)?;
            }
            self.expect_type(from, type_of(&right), type_of(&left))?;
            if ["==", "!=", "<=", ">=", "<", ">"].iter().any(|o| self.relation(o)) {
                return self.fail("SYNTAX", "comparisons do not chain");
            }
            return Ok(Expr::Compare(op, Box::new(left), Box::new(right)));
        }
        Ok(left)
    }
    fn sum(&mut self) -> R<Expr> {
        let start = self.at;
        let mut left = self.product()?;
        loop {
            let op = match () {
                () if self.is("+") => "+",
                () if self.is("-") => "-",
                () => return Ok(left),
            };
            self.operator()?;
            left = self.arith(op, start, left, false)?;
        }
    }
    fn product(&mut self) -> R<Expr> {
        let start = self.at;
        let mut left = self.unary()?;
        while self.is("*") {
            self.operator()?;
            left = self.arith("*", start, left, true)?;
        }
        Ok(left)
    }
    fn arith(&mut self, op: &'static str, start: usize, left: Expr, tight: bool) -> R<Expr> {
        let from = self.at;
        let right = if tight { self.unary()? } else { self.product()? };
        self.expect_type(start, type_of(&left), Ty::Int)?;
        self.expect_type(from, type_of(&right), Ty::Int)?;
        Ok(Expr::Arith(op, Box::new(left), Box::new(right)))
    }
    fn unary(&mut self) -> R<Expr> {
        self.enter()?;
        let e = if self.eat("-") {
            if self.peek().kind == Kind::Int {
                let n = self.number(MAX + 1, "TYPE")?;
                // MAX + 1 wraps to the smallest int, which is its own negation.
                Expr::Lit((n as i64).wrapping_neg())
            } else {
                let from = self.at;
                let x = self.unary()?;
                self.expect_type(from, type_of(&x), Ty::Int)?;
                Expr::Neg(Box::new(x))
            }
        } else if self.eat("!") {
            let from = self.at;
            let x = self.unary()?;
            self.expect_type(from, type_of(&x), Ty::Bool)?;
            Expr::Not(Box::new(x))
        } else {
            self.primary()?
        };
        self.depth -= 1;
        Ok(e)
    }
    fn primary(&mut self) -> R<Expr> {
        if self.peek().kind == Kind::Int {
            return Ok(Expr::Lit(self.number(MAX, "TYPE")? as i64));
        }
        if self.eat("true") {
            return Ok(Expr::Flag(true));
        }
        if self.eat("false") {
            return Ok(Expr::Flag(false));
        }
        if self.eat("(") {
            let angle = std::mem::replace(&mut self.angle, false);
            let e = self.expr()?;
            self.angle = angle;
            self.need(")")?;
            return Ok(e);
        }
        if self.eat("if") {
            let cond = self.condition()?;
            self.need("then")?;
            let saved = self.assume(&cond, true);
            let yes = self.expr()?;
            self.restore(saved);
            self.need("else")?;
            let saved = self.assume(&cond, false);
            let from = self.at;
            let no = self.expr()?;
            self.restore(saved);
            self.expect_type(from, type_of(&no), type_of(&yes))?;
            self.need("fi")?;
            return Ok(Expr::If(Box::new(cond), Box::new(yes), Box::new(no)));
        }
        if self.is("await") || self.is("select") || self.is("readch") {
            return self.fail("UNSUPPORTED", "await, select and readch must be a whole initializer");
        }
        if self.is("selected") && self.next_is(1, "(") {
            self.at += 2;
            let at = self.at;
            let name = self.name()?;
            self.need(")")?;
            return match self.binding(&name) {
                Some((i, _, false)) => Ok(Expr::Selected(i)),
                _ => self.fail_at(at, "UNPROVEN", "selected() needs an unresolved binding of this arm"),
            };
        }
        let at = self.at;
        let name = self.name()?;
        match self.binding(&name) {
            Some((i, ty, true)) => return Ok(Expr::Input(i, ty)),
            Some(_) => {
                let message = format!("{name} may be absent, guard it with selected({name})");
                return self.fail_at(at, "UNPROVEN", &message);
            }
            None => {}
        }
        match self.slots.get(&name) {
            Some(Slot::Value(id, t, _)) => Ok(Expr::Local(*id, *t)),
            Some(_) => self.fail_at(at, "TYPE", &format!("{name} is not an int or bool value")),
            None => self.fail_at(at, "SCOPE", &format!("unknown name {name}")),
        }
    }
    // An input of the current arm: its position, its type and whether it is
    // known to hold a value.
    fn binding(&self, name: &str) -> Option<(usize, Ty, bool)> {
        let s = self.scope.as_ref()?;
        let i = s.inputs.iter().position(|x| x.name == name)?;
        Some((i, s.inputs[i].ty, !s.partial || s.proven.contains(&i)))
    }
    fn condition(&mut self) -> R<Expr> {
        let from = self.at;
        let e = self.expr()?;
        self.expect_type(from, type_of(&e), Ty::Bool)?;
        Ok(e)
    }

    // A `do if` on one line, which opens its body with `then`.
    fn prefixed(&self) -> bool {
        self.is("do") && self.next_is(1, "if") && self.peek().line == self.tokens[self.at + 1].line
    }
    // Opens the body of an `if`. True for `do`, false for the older `then`.
    fn opener(&mut self, prefixed: bool) -> R<bool> {
        if prefixed {
            self.need("then")?;
        } else if self.eat("do") {
            return Ok(true);
        } else if !self.eat("then") {
            return self.fail("SYNTAX", "expected do or then");
        }
        Ok(false)
    }
    // The optional `do` of `else do`, which belongs to `if ... do` only.
    fn else_do(&mut self, marked: bool) -> R<()> {
        if !self.is("do") || self.prefixed() {
            return Ok(());
        }
        if !marked {
            return self.fail("SYNTAX", "else do needs if ... do");
        }
        if self.peek().line != self.tokens[self.at - 1].line {
            return self.fail("SYNTAX", "do after else belongs on the same line");
        }
        self.at += 1;
        Ok(())
    }
    // The last `;` of a body, which is optional before `else`, `fi` or `}`.
    fn last_semicolon(&mut self) -> R<()> {
        if self.is("else") || self.is("fi") || self.is("}") {
            return Ok(());
        }
        self.need(";")
    }
    fn end_if(&mut self) -> R<()> {
        self.need("fi")?;
        self.eat(";");
        Ok(())
    }
    // Statements of a braced arm body. Every path must return a value.
    fn block(&mut self) -> R<Expr> {
        self.enter()?;
        let e = if self.eat("return") || self.eat("^") {
            let e = self.expr()?;
            self.last_semicolon()?;
            e
        } else if self.is("if") || self.prefixed() {
            let prefixed = self.eat("do");
            self.at += 1;
            let cond = self.condition()?;
            let marked = self.opener(prefixed)?;
            let saved = self.assume(&cond, true);
            let yes = self.block()?;
            self.restore(saved);
            let has_else = self.eat("else");
            if has_else {
                self.else_do(marked)?;
            } else {
                self.end_if()?;
            }
            let saved = self.assume(&cond, false);
            let from = self.at;
            let no = self.block()?;
            self.restore(saved);
            self.expect_type(from, type_of(&no), type_of(&yes))?;
            if has_else {
                self.end_if()?;
            }
            Expr::If(Box::new(cond), Box::new(yes), Box::new(no))
        } else {
            return self.fail("SYNTAX", "arm block must end every path with ^ value or return value");
        };
        self.depth -= 1;
        Ok(e)
    }

    fn duration(&mut self) -> R<u64> {
        let at = self.at;
        let n = self.number(MAX, "POLICY")?;
        let unit = self.peek();
        let scale: u64 = match unit.text.as_str() {
            _ if !unit.joined => 0,
            "ns" => 1,
            "us" => 1_000,
            "ms" => 1_000_000,
            "s" => 1_000_000_000,
            "m" => 60_000_000_000,
            "h" => 3_600_000_000_000,
            _ => 0,
        };
        if scale == 0 {
            return self.fail_at(at, "POLICY", "duration needs a unit: ns, us, ms, s, m or h");
        }
        self.at += 1;
        if n == 0 || n > MAX / scale {
            return self.fail_at(at, "POLICY", "duration out of range");
        }
        Ok(n * scale)
    }
    // Returns the combination, if any: Some(None) is all, Some(Some(n)) is n.
    // Then how often the arm may win in one loop activation.
    fn policies(&mut self, once: bool) -> R<(Option<Option<usize>>, u64)> {
        let mut group = None;
        let usual = if once { 1 } else { COUNT_LIMIT };
        if !self.eat("<") {
            return Ok((group, usual));
        }
        let open = self.at;
        let mut seen: BTreeMap<String, u64> = BTreeMap::new();
        loop {
            let at = self.at;
            let key = self.peek().text.clone();
            if self.peek().kind != Kind::Word {
                return self.fail("POLICY", "expected an arm policy");
            }
            self.at += 1;
            let combination = matches!(key.as_str(), "all" | "any" | "quorum");
            let bound = matches!(key.as_str(), "quorum" | "limit" | "count" | "rl" | "burst");
            if seen.contains_key(&key) {
                return self.fail_at(at, "POLICY", &format!("duplicate policy {key}"));
            }
            if combination && group.is_some() {
                return self.fail_at(at, "POLICY", "use one of all, any or quorum");
            }
            if (key == "count" && !once) || (key == "limit" && once) {
                return self.fail_at(at, "POLICY", "once takes count, other arms take limit");
            }
            if !self.loops.is_empty() && (key == "rl" || key == "cooldown") {
                let message = format!("{key} in a loop depends on time, which this profile does not know");
                return self.fail_at(at, "UNSUPPORTED", &message);
            }
            let mut n = 0;
            if bound {
                self.need("=")?;
                n = self.number(COUNT_LIMIT, "POLICY")?;
                if n == 0 {
                    return self.fail_at(at, "POLICY", &format!("{key} must be positive"));
                }
            } else if key == "per" || key == "cooldown" {
                self.need("=")?;
                n = self.duration()?;
            } else if key == "guard" {
                self.need("=")?;
                n = self.guard()?;
            } else if !combination {
                return self.fail_at(at, "POLICY", &format!("unknown policy {key}"));
            }
            match key.as_str() {
                "all" => group = Some(None),
                "any" => group = Some(Some(1)),
                "quorum" => group = Some(Some(n as usize)),
                _ => {}
            }
            seen.insert(key, n);
            if !self.eat(",") {
                break;
            }
        }
        self.need(">")?;
        let rl = seen.get("rl").copied().unwrap_or(0);
        if rl == 0 && (seen.contains_key("per") || seen.contains_key("burst")) {
            return self.fail_at(open, "POLICY", "per and burst require rl");
        }
        if seen.get("burst").copied().unwrap_or(0) > rl {
            return self.fail_at(open, "POLICY", "burst cannot exceed rl");
        }
        if seen.get("guard") == Some(&0) {
            return Ok((group, 0));
        }
        let limit = seen.get("count").or(seen.get("limit")).copied().unwrap_or(usual);
        Ok((group, limit))
    }
    /// The value of a guard, read once when the select starts.
    fn guard(&mut self) -> R<u64> {
        self.operators = 0;
        self.angle = true;
        let at = self.at;
        let e = self.expr()?;
        self.angle = false;
        if type_of(&e) != Ty::Bool {
            return self.fail_at(at, "TYPE", "a guard is a bool, and a comparison with > needs parentheses");
        }
        Ok(self.decide(at, &e, "guard is not known")? as u64)
    }
    fn channel(&mut self) -> R<usize> {
        let at = self.at;
        let name = self.name()?;
        match self.slots.get(&name) {
            Some(Slot::Channel(id)) => Ok(*id),
            Some(_) => self.fail_at(at, "TYPE", &format!("{name} is not a Channel")),
            None => self.fail_at(at, "SCOPE", &format!("unknown name {name}")),
        }
    }
    // `ch >> val x`, `ch >> val int x`, `ch >> val x: int`, `ch >> _`,
    // or the older `readch ch: int x`.
    fn receive(&mut self, inputs: &mut Vec<Input>) -> R<usize> {
        let legacy = self.eat("readch");
        if self.is("await") || self.is("writech") {
            return self.fail("UNSUPPORTED", "only channel receives are in this profile");
        }
        let at = self.at;
        let id = self.channel()?;
        let ty = self.channels[id].ty;
        if self.is("<<") {
            return self.fail("UNSUPPORTED", "only channel receives are in this profile");
        }
        self.need(if legacy { ":" } else { ">>" })?;
        if self.eat("_") {
            inputs.push(Input { name: String::new(), ty });
            return Ok(at);
        }
        if self.is("const") && !legacy {
            return self.fail("SYNTAX", "a received value binds with val or let");
        }
        let bound = self.eat("val") || self.eat("let") || (legacy && self.eat("const"));
        if !bound && !legacy {
            return self.fail("SYNTAX", "expected val, let or _");
        }
        let mut type_at = self.at;
        let mut declared = self.try_type();
        let name_at = self.at;
        let name = self.name()?;
        if declared.is_none() && !legacy && self.eat(":") {
            type_at = self.at;
            declared = Some(self.scalar_type()?);
        }
        if let Some(t) = declared {
            self.expect_type(type_at, t, ty)?;
        }
        if self.slots.contains_key(&name) || inputs.iter().any(|x| x.name == name) {
            return self.fail_at(name_at, "SCOPE", &format!("{name} is already declared"));
        }
        inputs.push(Input { name, ty });
        Ok(at)
    }
    fn arm_body(&mut self, scope: Scope) -> R<Expr> {
        if self.is("=>") {
            return self.fail("SYNTAX", "select arms use ->");
        }
        self.need("->")?;
        self.scope = Some(scope);
        self.operators = 0;
        let braced = self.eat("{");
        let body = if braced { self.block()? } else { self.expr()? };
        self.scope = None;
        if braced {
            self.need("}")?;
        }
        Ok(body)
    }
    fn select(&mut self) -> R<usize> {
        let start = self.at;
        self.need("select")?;
        if self.is("(") || self.is("from") || self.is("live") || self.is("random") {
            return self.fail("UNSUPPORTED", "counted, random and dynamic selection are not in this profile");
        }
        let mut result = None;
        if self.is("<") {
            if self.next_is(1, "void") {
                return self.fail("UNSUPPORTED", "select<void> is not in this profile");
            }
            result = Some(self.type_argument()?);
        }
        let first = self.eat("first");
        if !first {
            self.eat("fair");
        }
        let close = if self.eat("over") { "end" } else { "}" };
        if close == "}" {
            self.need("{")?;
        }
        let (mut arms, mut fallback, mut endpoints) = (vec![], false, 0);
        while !self.is(close) {
            if fallback {
                return self.fail("SYNTAX", "default must be the last arm");
            }
            let at = self.at;
            if arms.len() >= ARM_LIMIT {
                return self.fail("LIMIT", "select exceeds 64 arms");
            }
            let (mut channels, mut inputs, mut take) = (vec![], vec![], 0);
            let (mut partial, mut limit) = (false, COUNT_LIMIT);
            if self.eat("default") {
                self.eat(":");
                fallback = true;
            } else {
                let once = self.is("once");
                if !["case", "when", "upon", "ready", "once"].iter().any(|w| self.is(w)) {
                    return self.fail("SYNTAX", "expected case, when, upon, ready, once or default");
                }
                self.at += 1;
                let group;
                (group, limit) = self.policies(once)?;
                if group.is_none() && self.is("(") {
                    return self.fail("GROUP", "a combination needs all, any or quorum=N");
                }
                if group.is_some() {
                    self.need("(")?;
                }
                loop {
                    let from = self.receive(&mut inputs)?;
                    let Some(Slot::Channel(id)) = self.slots.get(&self.tokens[from].text) else {
                        return self.fail_at(from, "TYPE", "expected a Channel");
                    };
                    if channels.contains(id) {
                        return self.fail_at(from, "GROUP", "a combination cannot repeat a channel");
                    }
                    channels.push(*id);
                    endpoints += 1;
                    if channels.len() > GROUP_LIMIT {
                        return self.fail_at(from, "LIMIT", "combination exceeds 16 inputs");
                    }
                    if endpoints > ENDPOINT_LIMIT {
                        return self.fail_at(from, "LIMIT", "select exceeds 256 inputs");
                    }
                    if group.is_none() || !self.eat(",") {
                        break;
                    }
                }
                take = channels.len();
                if let Some(count) = group {
                    self.need(")")?;
                    if channels.len() < 2 {
                        return self.fail_at(at, "GROUP", "a combination needs at least two inputs");
                    }
                    if let Some(n) = count {
                        if n > channels.len() {
                            return self.fail_at(at, "GROUP", "quorum exceeds the number of inputs");
                        }
                        take = n;
                    }
                    partial = take < channels.len();
                }
            }
            let body = self.arm_body(Scope { inputs, partial, proven: Vars::new() })?;
            let ty = type_of(&body);
            match result {
                Some(want) => self.expect_type(at, ty, want)?,
                None => result = Some(ty),
            }
            let wins = self.counter(at);
            arms.push(Arm { channels, take, body, limit, wins });
            let ended = self.tokens[self.at - 1].text == "}";
            if !self.eat(";") && !self.eat(",") && !ended && !self.is(close) {
                return self.fail("SYNTAX", "expected ; or , between arms");
            }
        }
        self.at += 1;
        let Some(ty) = result.filter(|_| !arms.is_empty()) else {
            return self.fail_at(start, "SYNTAX", "select needs at least one arm");
        };
        self.selects = true;
        let (turn, live) = (self.counter(start), arms.len() - usize::from(fallback));
        self.sites.push(Site { arms, ty, winner: None, first, turn, live });
        let site = self.sites.len() - 1;
        self.commit(site);
        Ok(site)
    }

    // The commit counter of an arm, or the turn of a select. The nearest loop
    // activation owns it, so every pass through that loop shares it.
    fn counter(&mut self, key: usize) -> usize {
        let fresh = self.counters.len();
        let id = match self.loops.last_mut() {
            Some(home) => *home.counters.entry(key).or_insert(fresh),
            None => fresh,
        };
        if id == fresh {
            self.counters.push(0);
        }
        id
    }
    // Commit the first arm, from this select's turn on, that is under its limit
    // and can take all it needs. A group takes its first ready inputs in source
    // order, or nothing at all.
    fn commit(&mut self, site: usize) {
        if self.dry || self.sites[site].winner.is_some() {
            return;
        }
        let s = &self.sites[site];
        let turn = if s.first { 0 } else { self.counters[s.turn] as usize };
        for k in 0..s.arms.len() {
            let index = if k < s.live { (turn + k) % s.live } else { k };
            let arm = &s.arms[index];
            if self.counters[arm.wins] >= arm.limit {
                continue;
            }
            let mut left = arm.take;
            let chosen: Vec<bool> = arm
                .channels
                .iter()
                .map(|c| {
                    let yes = left > 0 && !self.channels[*c].queue.is_empty();
                    left -= usize::from(yes);
                    yes
                })
                .collect();
            if left > 0 {
                continue;
            }
            let mut taken = vec![];
            for (c, yes) in arm.channels.iter().zip(chosen) {
                taken.push(yes.then(|| self.channels[*c].queue.remove(0)));
            }
            if index < s.live {
                self.counters[arm.wins] += 1;
                self.counters[s.turn] = index as u64 + 1;
            }
            self.sites[site].winner = Some((index, taken));
            return;
        }
    }

    // Lowering. Every value is an int; bool is 0 or 1. Helpers hold one branch
    // each and take only the values they read, so laziness is preserved.
    fn helper(&mut self, text: String, vars: Vars) -> R<Code> {
        if self.helpers.len() >= HELPER_LIMIT {
            return self.fail("LIMIT", "lowering exceeds 1024 helpers");
        }
        if vars.len() > CAPTURE_LIMIT {
            return self.fail("LIMIT", "conditional captures more than 8 values");
        }
        let id = self.helpers.len();
        let list = |prefix: &str| -> String {
            let names: Vec<String> = vars.iter().map(|v| format!("{prefix}s{v}")).collect();
            names.join(", ")
        };
        self.helpers.push(format!("fnc h{id}({}): int {{\n{text}}}\n", list("int ")));
        Ok(Code { text: format!("h{id}({})", list("")), vars })
    }
    fn share(&mut self, c: Code) -> R<Code> {
        if !c.text.contains(' ') || c.text.starts_with('h') {
            return Ok(c);
        }
        self.helper(format!("  return {};\n", c.text), c.vars)
    }
    fn branch(&mut self, l: Code, op: &str, r: Code, yes: Code, no: Code) -> R<Code> {
        let text = format!(
            "  if {} {op} {} do return {}; fi\n  return {};\n",
            l.text, r.text, yes.text, no.text
        );
        let vars = &(&l.vars | &r.vars) | &(&yes.vars | &no.vars);
        self.helper(text, vars)
    }
    fn choose(&mut self, e: &Expr, taken: &[Option<usize>], yes: Code, no: Code) -> R<Code> {
        match e {
            Expr::Flag(v) => Ok(if *v { yes } else { no }),
            Expr::Selected(i) => Ok(if taken[*i].is_some() { yes } else { no }),
            Expr::Not(x) => self.choose(x, taken, no, yes),
            Expr::And(a, b) => {
                let no = self.share(no)?;
                let inner = self.choose(b, taken, yes, no.clone())?;
                self.choose(a, taken, inner, no)
            }
            Expr::Or(a, b) => {
                let yes = self.share(yes)?;
                let inner = self.choose(b, taken, yes.clone(), no)?;
                self.choose(a, taken, yes, inner)
            }
            Expr::If(c, a, b) => {
                let (yes, no) = (self.share(yes)?, self.share(no)?);
                let then = self.choose(a, taken, yes.clone(), no.clone())?;
                let other = self.choose(b, taken, yes, no)?;
                self.choose(c, taken, then, other)
            }
            Expr::Compare(op, a, b) => {
                let (l, r) = (self.value(a, taken)?, self.value(b, taken)?);
                match *op {
                    "!=" => self.branch(l, "==", r, no, yes),
                    "<=" => self.branch(l, ">", r, no, yes),
                    ">=" => self.branch(l, "<", r, no, yes),
                    op => self.branch(l, op, r, yes, no),
                }
            }
            _ => {
                let v = self.value(e, taken)?;
                self.branch(v, "==", Code { text: "1".into(), vars: Vars::new() }, yes, no)
            }
        }
    }
    fn value(&mut self, e: &Expr, taken: &[Option<usize>]) -> R<Code> {
        let fixed = |text: &str| Code { text: text.into(), vars: Vars::new() };
        let held = |id: usize| Code { text: format!("s{id}"), vars: [id].into() };
        match e {
            Expr::Lit(n) => Ok(fixed(&literal(*n))),
            Expr::Local(id, _) => Ok(held(*id)),
            // Absent inputs are unreachable here: selected() already chose.
            Expr::Input(i, _) => Ok(taken[*i].map_or_else(|| fixed("0"), held)),
            Expr::Neg(x) => {
                let x = self.value(x, taken)?;
                Ok(Code { text: format!("(0 - {})", x.text), vars: x.vars })
            }
            Expr::Arith(op, a, b) => {
                // A left operand of the same precedence needs no parentheses of its own, so a
                // long sum stays shallow.
                let chain = matches!(&**a, Expr::Arith(by, ..) if (*by == "*") == (*op == "*"));
                let (a, b) = (self.value(a, taken)?, self.value(b, taken)?);
                let left = if chain { &a.text[1..a.text.len() - 1] } else { &a.text };
                Ok(Code { text: format!("({left} {op} {})", b.text), vars: &a.vars | &b.vars })
            }
            Expr::If(c, a, b) => {
                let (a, b) = (self.value(a, taken)?, self.value(b, taken)?);
                self.choose(c, taken, a, b)
            }
            _ => self.choose(e, taken, fixed("1"), fixed("0")),
        }
    }
    // What `e` computes, with a bool as 0 or 1, or None when it overflows. Only
    // loop exits and ranges use this. The guest still computes every value.
    fn evaluate(&self, e: &Expr, taken: &[Option<usize>]) -> Option<i64> {
        let run = |e: &Expr| self.evaluate(e, taken);
        match e {
            Expr::Lit(n) => Some(*n),
            Expr::Flag(v) => Some(i64::from(*v)),
            Expr::Local(id, _) => self.known[*id],
            Expr::Input(i, _) => taken[*i].map_or(Some(0), |id| self.known[id]),
            Expr::Selected(i) => Some(i64::from(taken[*i].is_some())),
            Expr::Neg(a) => run(a)?.checked_neg(),
            Expr::Not(a) => Some(1 - run(a)?),
            Expr::And(a, b) => if run(a)? == 0 { Some(0) } else { run(b) },
            Expr::Or(a, b) => if run(a)? == 0 { run(b) } else { Some(1) },
            Expr::If(c, a, b) => if run(c)? == 0 { run(b) } else { run(a) },
            Expr::Arith(op, a, b) => {
                let (a, b) = (run(a)?, run(b)?);
                match *op {
                    "+" => a.checked_add(b),
                    "-" => a.checked_sub(b),
                    _ => a.checked_mul(b),
                }
            }
            Expr::Compare(op, a, b) => {
                let (a, b) = (run(a)?, run(b)?);
                Some(i64::from(match *op {
                    "==" => a == b,
                    "!=" => a != b,
                    "<=" => a <= b,
                    ">=" => a >= b,
                    "<" => a < b,
                    _ => a > b,
                }))
            }
        }
    }
    fn lower(&mut self, e: &Expr, taken: &[Option<usize>]) -> R<(Code, Option<i64>)> {
        if self.dry {
            return Ok((Code { text: "0".into(), vars: Vars::new() }, None));
        }
        Ok((self.value(e, taken)?, self.evaluate(e, taken)))
    }
    fn store(&mut self, code: &Code, known: Option<i64>) -> usize {
        if self.dry {
            return 0;
        }
        self.known.push(known);
        let id = self.values;
        self.values += 1;
        self.body.push(format!("  val int s{id} = {};\n", code.text));
        id
    }

    // `await f`, `await select ...` or a scalar expression.
    fn initializer(&mut self) -> R<((Code, Option<i64>), Ty)> {
        if !self.is("await") {
            let e = self.expr()?;
            return Ok((self.lower(&e, &[])?, type_of(&e)));
        }
        let at = self.at;
        self.at += 1;
        let site = if self.is("select") {
            self.select()?
        } else {
            let from = self.at;
            let name = self.name()?;
            let here = self.loops.len();
            match self.slots.get_mut(&name) {
                Some(Slot::Future { nest, .. }) if *nest != here => {
                    let message = format!("{name} would be awaited on every pass of this loop");
                    return self.fail_at(from, "SCOPE", &message);
                }
                Some(Slot::Future { site, used, .. }) if !*used => {
                    *used = true;
                    *site
                }
                Some(Slot::Future { .. }) => {
                    return self.fail_at(from, "SCOPE", &format!("{name} was already awaited"))
                }
                Some(_) => return self.fail_at(from, "TYPE", &format!("{name} is not a Future")),
                None => return self.fail_at(from, "SCOPE", &format!("unknown name {name}")),
            }
        };
        let ty = self.sites[site].ty;
        if self.dry {
            return Ok((self.lower(&Expr::Lit(0), &[])?, ty));
        }
        let Some((arm, taken)) = self.sites[site].winner.clone() else {
            let arms = &self.sites[site].arms;
            if arms.iter().all(|arm| self.counters[arm.wins] >= arm.limit) {
                let message = if arms.iter().any(|arm| arm.limit == 0) {
                    "every arm of this select has a false guard or has reached its limit"
                } else {
                    "every arm of this select has reached its limit"
                };
                return self.fail_at(at, "EXHAUSTED", message);
            }
            return self.fail_at(at, "NEVER_READY", "no arm of this select can ever commit");
        };
        let body = self.sites[site].arms[arm].body.clone();
        Ok((self.lower(&body, &taken)?, ty))
    }
    fn bind(&mut self, name: String, slot: Slot) {
        self.slots.insert(name.clone(), slot);
        self.names.push(name);
    }
    // Every Future declared since `from` must have been awaited.
    fn settled(&self, from: usize) -> R<()> {
        for name in &self.names[from..] {
            if let Some(Slot::Future { used: false, line, col, .. }) = self.slots.get(name) {
                return Err(error("UNUSED_FUTURE", "this Future is never awaited", *line, *col));
            }
        }
        Ok(())
    }
    fn declare(&mut self) -> R<()> {
        let constant = self.eat("const");
        let writable = !constant || self.eat("mut");
        let mutable = !constant && !self.eat("val");
        if mutable {
            self.need("let")?;
        }
        if self.is("Channel") {
            if !writable {
                return self.fail("TYPE", "a Channel binds with val");
            }
            self.at += 1;
            let ty = self.type_argument()?;
            let name = self.fresh()?;
            self.need("=")?;
            self.need("Channel")?;
            self.need(".")?;
            self.need("new")?;
            let at = self.at;
            let made = self.type_argument()?;
            self.expect_type(at + 1, made, ty)?;
            self.need("(")?;
            if self.peek().text == "0" {
                return self.fail("UNSUPPORTED", "unbuffered channels are not in this profile");
            }
            let capacity = self.number(CAPACITY_LIMIT, "LIMIT")? as usize;
            self.need(")")?;
            self.channels.push(Channel { ty, capacity, queue: vec![] });
            self.bind(name, Slot::Channel(self.channels.len() - 1));
            return Ok(());
        }
        let mut declared = None;
        let mut future = false;
        if self.eat("Future") {
            future = true;
            if self.is("<") {
                declared = Some(self.type_argument()?);
            }
        } else if let Some(t) = self.try_type() {
            declared = Some(t);
        }
        let at = self.at;
        let name = self.fresh()?;
        if declared.is_none() && !future && self.eat(":") {
            declared = Some(self.scalar_type()?);
        }
        self.need("=")?;
        if self.is("nb") || self.is("try") || self.is("do") {
            return self.wait_mode();
        }
        let from = self.at;
        if self.is("select") && (future || declared.is_none()) {
            let site = self.select()?;
            if let Some(want) = declared {
                self.expect_type(from, self.sites[site].ty, want)?;
            }
            let (line, col) = (self.tokens[at].line, self.tokens[at].col);
            let nest = self.loops.len();
            self.bind(name, Slot::Future { site, used: false, line, col, nest });
            return Ok(());
        }
        if future {
            return self.fail("TYPE", "a Future is initialized by select");
        }
        if self.is("select") {
            return self.fail("TYPE", "select yields a Future, use await select");
        }
        let ((code, known), ty) = self.initializer()?;
        if let Some(want) = declared {
            self.expect_type(from, ty, want)?;
        }
        let id = self.store(&code, known);
        self.bind(name, Slot::Value(id, ty, mutable));
        Ok(())
    }
    fn fresh(&mut self) -> R<String> {
        let at = self.at;
        let name = self.name()?;
        if self.slots.contains_key(&name) {
            return self.fail_at(at, "SCOPE", &format!("{name} is already declared"));
        }
        Ok(name)
    }
    fn wait_mode<T>(&self) -> R<T> {
        if self.is("nb") {
            return self.fail("SYNTAX", "nb select is retired, use select or await select");
        }
        self.fail("UNSUPPORTED", "try select and do select are not in this profile")
    }
    // `++` or `--`, as the operator it applies.
    fn counting(&mut self) -> Option<&'static str> {
        if self.pair("+", "+") {
            return Some("+");
        }
        self.pair("-", "-").then_some("-")
    }
    fn assign(&mut self) -> R<()> {
        let front = self.counting();
        let at = self.at;
        let name = self.name()?;
        let (old, ty) = match self.slots.get(&name) {
            Some(Slot::Value(id, ty, true)) => (*id, *ty),
            Some(_) => return self.fail_at(at, "TYPE", &format!("{name} is not a let value")),
            None => return self.fail_at(at, "SCOPE", &format!("unknown name {name}")),
        };
        let mut by = front.or_else(|| self.counting());
        let (code, known) = if by.is_none() && self.pair("<", "-") {
            let from = self.at;
            let (code, got) = self.initializer()?;
            self.expect_type(from, got, ty)?;
            code
        } else {
            self.expect_type(at, ty, Ty::Int)?;
            let mut right = Expr::Lit(1);
            if by.is_none() {
                by = ["+", "-", "*"].into_iter().find(|op| self.pair(op, "="));
                if by.is_none() {
                    return self.fail("SYNTAX", "set needs <-, +=, -=, *=, ++ or --");
                }
                let from = self.at;
                let ((code, known), got) = self.initializer()?;
                self.expect_type(from, got, Ty::Int)?;
                right = Expr::Local(self.store(&code, known), Ty::Int);
            }
            let old = Box::new(Expr::Local(old, ty));
            self.lower(&Expr::Arith(by.unwrap_or("+"), old, Box::new(right)), &[])?
        };
        let id = self.store(&code, known);
        if !self.dry {
            self.slots.insert(name, Slot::Value(id, ty, true));
        }
        Ok(())
    }

    // The value a loop depends on. A dry pass only checks, so any value will do.
    fn decide(&self, at: usize, e: &Expr, problem: &str) -> R<i64> {
        if self.dry {
            return Ok(0);
        }
        match self.evaluate(e, &[]) {
            Some(n) => Ok(n),
            None => self.fail_at(at, "UNSUPPORTED", &format!("this value overflows, so the {problem}")),
        }
    }
    fn bound(&mut self) -> R<i64> {
        let at = self.at;
        let e = self.expr()?;
        self.expect_type(at, type_of(&e), Ty::Int)?;
        self.decide(at, &e, LOOP)
    }
    fn step(&mut self) -> R<()> {
        self.steps += usize::from(!self.dry);
        if self.dry || self.steps <= STATEMENT_LIMIT {
            return Ok(());
        }
        let looping = !self.loops.is_empty();
        self.fail("LIMIT", if looping { "loops run more than 256 statements" } else { "main exceeds 256 statements" })
    }
    fn activate(&mut self) {
        self.loops.push(Activation { from: self.names.len(), counters: BTreeMap::new() });
    }
    // A loop is checked once without effects, then followed pass by pass.
    fn repeat(&mut self) -> R<()> {
        self.enter()?;
        let word = self.peek().text.clone();
        let (dry, sites) = (self.dry, self.sites.len());
        self.at += 1;
        let (mut name, mut low, mut high, mut more) = (None, 0, 0, true);
        if word == "for" {
            if self.peek().kind != Kind::Word || !self.next_is(1, "in") {
                return self.fail("UNSUPPORTED", "only for name in start..end is in this profile");
            }
            name = Some(self.fresh()?);
            self.at += 1;
            low = self.bound()?;
            if !self.pair(".", ".") {
                return self.fail("SYNTAX", "expected ..");
            }
            let inclusive = self.eat("=");
            high = self.bound()?;
            more = if inclusive { low <= high } else { low < high };
            high -= i64::from(more && !inclusive);
        }
        let start = self.at;
        self.dry = true;
        self.activate();
        self.pass(start, &word, &name, low)?;
        self.loops.pop();
        self.sites.truncate(sites);
        self.dry = dry;
        let after = self.at;
        if word == "loop" && self.is("while") {
            return self.fail("UNSUPPORTED", "loop with a trailing while is not in this profile, end the loop with ;");
        }
        if !dry {
            self.activate();
            while more && self.pass(start, &word, &name, low)? {
                more = word != "for" || low < high;
                low += i64::from(name.is_some() && more);
            }
            self.loops.pop();
        }
        self.at = after;
        self.depth -= 1;
        Ok(())
    }
    // One pass through a loop. False when the loop ends here.
    fn pass(&mut self, start: usize, word: &str, name: &Option<String>, n: i64) -> R<bool> {
        self.at = start;
        self.step()?;
        self.operators = 0;
        if word == "while" {
            let cond = self.condition()?;
            if self.decide(start, &cond, LOOP)? == 0 && !self.dry {
                return Ok(false);
            }
        }
        let (open, braced) = (self.eat("do"), self.eat("{"));
        if !open && !braced {
            self.need("{")?;
        }
        let from = self.loops.last().map_or(0, |home| home.from);
        if let Some(name) = name {
            let id = self.store(&Code { text: literal(n), vars: Vars::new() }, Some(n));
            self.bind(name.clone(), Slot::Value(id, Ty::Int, false));
        }
        let mut exit = Exit::None;
        while exit == Exit::None && !(if braced { self.is("}") } else { self.is("end") || self.is("done") }) {
            exit = self.statement()?;
        }
        self.at += usize::from(exit == Exit::None);
        self.settled(from)?;
        for gone in self.names.split_off(from) {
            self.slots.remove(&gone);
        }
        Ok(exit != Exit::Break)
    }
    // `break;` or `continue;`, when this pass takes it.
    fn exit(&mut self, taken: bool, in_if: bool) -> R<Exit> {
        let exit = if self.is("break") { Exit::Break } else { Exit::Continue };
        let Some(from) = self.loops.last().map(|home| home.from) else {
            return self.fail("SYNTAX", &format!("{} outside a loop", self.peek().text));
        };
        self.at += 1;
        if in_if {
            self.last_semicolon()?;
        } else {
            self.need(";")?;
        }
        self.settled(from)?;
        Ok(if taken && !self.dry { exit } else { Exit::None })
    }
    // Runs one statement and its separator.
    fn statement(&mut self) -> R<Exit> {
        self.step()?;
        self.operators = 0;
        if self.is("loop") || self.is("while") || self.is("for") {
            self.repeat()?;
            self.eat(";");
            return Ok(Exit::None);
        }
        if self.is("break") || self.is("continue") {
            return self.exit(true, false);
        }
        if self.is("if") || (self.is("do") && self.next_is(1, "if")) {
            let prefixed = self.eat("do");
            self.at += 1;
            let from = self.at;
            let cond = self.condition()?;
            let close = if self.eat("{") { "}" } else { "fi" };
            if close == "fi" {
                self.opener(prefixed)?;
            }
            if !self.is("break") && !self.is("continue") {
                return self.fail("UNSUPPORTED", "a statement if can only break or continue in this profile");
            }
            let taken = self.decide(from, &cond, LOOP)? != 0;
            let exit = self.exit(taken, true)?;
            self.need(close)?;
            self.eat(";");
            return Ok(exit);
        }
        if !self.loops.is_empty() && (self.is("return") || self.is("^")) {
            return self.fail("UNSUPPORTED", "return inside a loop is not in this profile, use break");
        }
        self.simple()?;
        self.need(";")?;
        Ok(Exit::None)
    }
    fn simple(&mut self) -> R<()> {
        if self.eat("set") {
            return self.assign();
        }
        if self.is("val") || self.is("const") || self.is("let") {
            return self.declare();
        }
        if self.is("await") {
            let ((code, known), _) = self.initializer()?;
            self.store(&code, known);
            return Ok(());
        }
        if self.is("select") {
            return self.fail("UNUSED_FUTURE", "bind this Future or use await select");
        }
        if self.is("nb") || self.is("try") || self.is("do") {
            return self.wait_mode();
        }
        let at = self.at;
        let id = if self.eat("writech") {
            let id = self.channel()?;
            self.need(",")?;
            id
        } else if self.next_is(1, "<<") {
            let id = self.channel()?;
            self.at += 1;
            id
        } else {
            return self.fail("SYNTAX", "expected a declaration, write, await or return");
        };
        let from = self.at;
        let e = self.expr()?;
        self.expect_type(from, type_of(&e), self.channels[id].ty)?;
        if self.dry {
            return Ok(());
        }
        if self.channels[id].queue.len() >= self.channels[id].capacity {
            return self.fail_at(at, "WOULD_BLOCK", "this write can never complete, the channel is full");
        }
        let (code, known) = self.lower(&e, &[])?;
        let value = self.store(&code, known);
        self.channels[id].queue.push(value);
        // Waits already registered are served first, oldest first.
        for site in 0..self.sites.len() {
            self.commit(site);
        }
        Ok(())
    }
    fn program(&mut self) -> R<String> {
        self.eat("pub");
        if !self.eat("susp") && !self.eat("async") {
            self.need("suspends")?;
        }
        for word in ["fnc", "main", "(", ")", ":"] {
            self.need(word)?;
        }
        if !(self.eat("int") || self.eat("i64") || self.eat("int64")) {
            return self.fail("TYPE", "main returns int");
        }
        self.need("{")?;
        while !self.is("return") && !self.is("^") {
            self.statement()?;
        }
        self.at += 1;
        self.operators = 0;
        let from = self.at;
        let ((code, _), ty) = self.initializer()?;
        self.expect_type(from, ty, Ty::Int)?;
        self.need(";")?;
        self.need("}")?;
        if self.peek().kind != Kind::End {
            return self.fail("SYNTAX", "expected the end of the file");
        }
        if !self.selects {
            return self.fail("SYNTAX", "main has no select");
        }
        self.settled(0)?;
        let (helpers, body) = (self.helpers.concat(), self.body.concat());
        Ok(format!("{helpers}pub fnc main(): int {{\n{body}  return {};\n}}\n", code.text))
    }
}

/// Check `source` and lower it to scalar Atto.
///
/// # Errors
/// Returns one line, `E_SELECT_ARMS_<KIND>: <message> at <line>:<column>`.
pub fn lower(source: &str) -> Result<String, String> {
    let tokens = lex(source)?;
    Compiler {
        tokens,
        at: 0,
        depth: 0,
        operators: 0,
        slots: BTreeMap::new(),
        channels: vec![],
        sites: vec![],
        scope: None,
        values: 0,
        helpers: vec![],
        body: vec![],
        known: vec![],
        names: vec![],
        counters: vec![],
        loops: vec![],
        steps: 0,
        dry: false,
        selects: false,
        angle: false,
    }
    .program()
}
