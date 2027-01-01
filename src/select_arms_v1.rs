//! Portable static select arms, profile v1. Canonical source:
//! atto-common-source/shared/select_arms_v1/select_arms_v1.rs
//!
//! Checks a closed, single-owner `main` that uses `select` with `case`, `when`,
//! `upon`, `ready` and `once` arms, then lowers it to scalar Atto. Channels are
//! local and writes are unconditional, so which arm wins is known at compile
//! time. Payloads and arm bodies are never evaluated here: the guest computes
//! them. Anything whose readiness is not known statically is rejected.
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
    Lit(String),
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
}

struct Site {
    arms: Vec<Arm>,
    ty: Ty,
    // Winning arm and the value taken for each of its inputs.
    winner: Option<(usize, Vec<Option<usize>>)>,
}

#[derive(Clone, Copy)]
enum Slot {
    Value(usize, Ty),
    Channel(usize),
    Future { site: usize, used: bool, line: usize, col: usize },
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
}

const RESERVED: &str = " pub susp suspends fnc int i64 int64 bool if then else fi true false \
 val let const mut select await writech readch return nb try do Channel Future over end default ";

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
    fn comparison(&mut self) -> R<Expr> {
        let start = self.at;
        let left = self.sum()?;
        for op in ["==", "!=", "<=", ">=", "<", ">"] {
            if !self.is(op) {
                continue;
            }
            self.operator()?;
            let from = self.at;
            let right = self.sum()?;
            if op != "==" && op != "!=" {
                self.expect_type(start, type_of(&left), Ty::Int)?;
            }
            self.expect_type(from, type_of(&right), type_of(&left))?;
            if ["==", "!=", "<=", ">=", "<", ">"].iter().any(|o| self.is(o)) {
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
                Expr::Lit(match n {
                    0 => "0".into(),
                    n if n > MAX => "(0 - 9223372036854775807 - 1)".into(),
                    n => format!("(0 - {n})"),
                })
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
            return Ok(Expr::Lit(self.number(MAX, "TYPE")?.to_string()));
        }
        if self.eat("true") {
            return Ok(Expr::Flag(true));
        }
        if self.eat("false") {
            return Ok(Expr::Flag(false));
        }
        if self.eat("(") {
            let e = self.expr()?;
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
            Some(Slot::Value(id, t)) => Ok(Expr::Local(*id, *t)),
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

    // Statements of a braced arm body. Every path must return a value.
    fn block(&mut self) -> R<Expr> {
        self.enter()?;
        let e = if self.eat("return") || self.eat("^") {
            let e = self.expr()?;
            self.need(";")?;
            e
        } else if self.eat("if") {
            let cond = self.condition()?;
            self.need("then")?;
            let saved = self.assume(&cond, true);
            let yes = self.block()?;
            self.restore(saved);
            let has_else = self.eat("else");
            if !has_else {
                self.need("fi")?;
            }
            let saved = self.assume(&cond, false);
            let from = self.at;
            let no = self.block()?;
            self.restore(saved);
            self.expect_type(from, type_of(&no), type_of(&yes))?;
            if has_else {
                self.need("fi")?;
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
    fn policies(&mut self, once: bool) -> R<Option<Option<usize>>> {
        let mut group = None;
        if !self.eat("<") {
            return Ok(group);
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
                return self.fail_at(at, "UNSUPPORTED", "guard policies are not in this profile");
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
        Ok(group)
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
        // A fresh selection starts at the first arm under either policy.
        if !self.eat("first") {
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
            let mut partial = false;
            if self.eat("default") {
                self.eat(":");
                fallback = true;
            } else {
                let once = self.is("once");
                if !["case", "when", "upon", "ready", "once"].iter().any(|w| self.is(w)) {
                    return self.fail("SYNTAX", "expected case, when, upon, ready, once or default");
                }
                self.at += 1;
                let group = self.policies(once)?;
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
            arms.push(Arm { channels, take, body });
            let ended = self.tokens[self.at - 1].text == "}";
            if !self.eat(";") && !self.eat(",") && !ended && !self.is(close) {
                return self.fail("SYNTAX", "expected ; or , between arms");
            }
        }
        self.at += 1;
        let Some(ty) = result.filter(|_| !arms.is_empty()) else {
            return self.fail_at(start, "SYNTAX", "select needs at least one arm");
        };
        self.sites.push(Site { arms, ty, winner: None });
        let site = self.sites.len() - 1;
        self.commit(site);
        Ok(site)
    }

    // Commit the first arm, in source order, that can take all it needs. A
    // group takes its first ready inputs in source order, or nothing at all.
    fn commit(&mut self, site: usize) {
        if self.sites[site].winner.is_some() {
            return;
        }
        for (index, arm) in self.sites[site].arms.iter().enumerate() {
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
            "  if {} {op} {} then return {}; fi\n  return {};\n",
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
            Expr::Lit(t) => Ok(fixed(t)),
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
    fn store(&mut self, code: &Code) -> usize {
        let id = self.values;
        self.values += 1;
        self.body.push(format!("  val int s{id} = {};\n", code.text));
        id
    }

    // `await f`, `await select ...` or a scalar expression.
    fn initializer(&mut self) -> R<(Code, Ty)> {
        if !self.is("await") {
            let e = self.expr()?;
            return Ok((self.value(&e, &[])?, type_of(&e)));
        }
        let at = self.at;
        self.at += 1;
        let site = if self.is("select") {
            self.select()?
        } else {
            let from = self.at;
            let name = self.name()?;
            match self.slots.get_mut(&name) {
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
        let Some((arm, taken)) = self.sites[site].winner.clone() else {
            return self.fail_at(at, "NEVER_READY", "no arm of this select can ever commit");
        };
        let body = self.sites[site].arms[arm].body.clone();
        Ok((self.value(&body, &taken)?, self.sites[site].ty))
    }
    fn declare(&mut self) -> R<()> {
        let constant = self.eat("const");
        let writable = !constant || self.eat("mut");
        if !constant && !self.eat("val") {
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
            self.slots.insert(name, Slot::Channel(self.channels.len() - 1));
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
            self.slots.insert(name, Slot::Future { site, used: false, line, col });
            return Ok(());
        }
        if future {
            return self.fail("TYPE", "a Future is initialized by select");
        }
        if self.is("select") {
            return self.fail("TYPE", "select yields a Future, use await select");
        }
        let (code, ty) = self.initializer()?;
        if let Some(want) = declared {
            self.expect_type(from, ty, want)?;
        }
        let id = self.store(&code);
        self.slots.insert(name, Slot::Value(id, ty));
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
    fn statement(&mut self) -> R<()> {
        self.operators = 0;
        if self.is("val") || self.is("const") || self.is("let") {
            return self.declare();
        }
        if self.is("await") {
            let (code, _) = self.initializer()?;
            self.store(&code);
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
        if self.channels[id].queue.len() >= self.channels[id].capacity {
            return self.fail_at(at, "WOULD_BLOCK", "this write can never complete, the channel is full");
        }
        let code = self.value(&e, &[])?;
        let value = self.store(&code);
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
        let mut count = 0;
        while !self.is("return") && !self.is("^") {
            count += 1;
            if count > STATEMENT_LIMIT {
                return self.fail("LIMIT", "main exceeds 256 statements");
            }
            self.statement()?;
            self.need(";")?;
        }
        self.at += 1;
        self.operators = 0;
        let from = self.at;
        let (code, ty) = self.initializer()?;
        self.expect_type(from, ty, Ty::Int)?;
        self.need(";")?;
        self.need("}")?;
        if self.peek().kind != Kind::End {
            return self.fail("SYNTAX", "expected the end of the file");
        }
        if self.sites.is_empty() {
            return self.fail("SYNTAX", "main has no select");
        }
        let unused = self.slots.values().filter_map(|s| match s {
            Slot::Future { used: false, line, col, .. } => Some((*line, *col)),
            _ => None,
        });
        if let Some((line, col)) = unused.min() {
            return Err(error("UNUSED_FUTURE", "this Future is never awaited", line, col));
        }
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
    }
    .program()
}
