//! Closed hosted counter frontend. Imports resolve only to compiler-embedded
//! units. A guest cannot name a path, provide a library body or call the ABI.
use std::collections::HashMap;
pub mod runtime;

pub type R<T> = Result<T, String>;
fn require(test: bool, error: &str) -> R<()> {
    if test { Ok(()) } else { Err(error.into()) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type {
    Int,
    U64,
    Float,
    Bool,
    Void,
    IntHandle,
    U64Handle,
    FloatHandle,
}
use Type::*;
impl Type {
    fn number(self) -> R<Type> {
        match self {
            IntHandle => Ok(Int),
            U64Handle => Ok(U64),
            FloatHandle => Ok(Float),
            _ => Err("expected a counter".into()),
        }
    }
    fn handle(self) -> bool {
        matches!(self, IntHandle | U64Handle | FloatHandle)
    }
}

pub type Reg = usize;
#[derive(Debug, Clone, Copy)]
pub enum Compare {
    Ult,
    Ugt,
    Ule,
    Uge,
    Lt,
    Gt,
    Eq,
    Ne,
    Le,
    Ge,
}
#[derive(Debug)]
pub enum Host {
    New { float: bool, automatic: bool },
    Add,
    Width,
    Load,
    Resize,
    Invalid,
    Print(Type),
    Text(String),
    Spawn(usize),
    Join(usize),
    Plus,
    Minus,
    Mul,
    Div,
    FloatPlus,
}
#[derive(Debug)]
pub enum Op {
    WrappingAdd(Reg, Reg, Reg),
    Const(Reg, i64),
    Copy(Reg, Reg),
    Compare(Reg, Compare, Reg, Reg),
    Host(Reg, Host, Reg, Reg),
    Call(Reg, usize, Vec<Reg>),
    BranchFalse(Reg, usize),
    Jump(usize),
    Return(Reg),
}
#[derive(Debug)]
pub struct Function {
    pub name: String,
    pub params: Vec<Type>,
    pub result: Type,
    pub code: Vec<Op>,
    pub registers: usize,
}
impl Function {
    fn new(name: String) -> Self {
        // Register zero is reserved as the constant zero / void result.
        Self {
            name,
            params: vec![],
            result: Void,
            code: vec![],
            registers: 1,
        }
    }
}
#[derive(Debug)]
pub struct Program {
    pub functions: Vec<Function>,
    pub entry: usize,
}

fn lex(mut s: &str) -> R<Vec<&str>> {
    require(
        s.len() <= 262144 && s.is_ascii(),
        "hosted counter source requires bounded ASCII",
    )?;
    let mut out = vec![];
    while !s.is_empty() {
        let b = s.as_bytes()[0];
        if b.is_ascii_whitespace() {
            s = &s[1..];
            continue;
        }
        if s.starts_with("//") {
            s = s.split_once('\n').map_or("", |x| x.1);
            continue;
        }
        require(out.len() < 16384, "counter token budget exceeded")?;
        let n = if b == b'"' {
            let end = s[1..].find('"').ok_or("unterminated string")? + 1;
            require(
                s[1..end].bytes().all(|x| x >= 32 && x != b'\\' && x != 127),
                "invalid string",
            )?;
            end + 1
        } else if b.is_ascii_alphabetic() || b == b'_' {
            let n = s
                .bytes()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == b'_')
                .count();
            require(n <= 128, "identifier budget exceeded")?;
            n
        } else if b.is_ascii_digit() {
            let mut n = s.bytes().take_while(u8::is_ascii_digit).count();
            if s[n..].starts_with('.') {
                n += 1;
                let decimals = s[n..].bytes().take_while(u8::is_ascii_digit).count();
                require(decimals > 0, "missing fractional digits")?;
                n += decimals;
            } else if s[n..].starts_with("u64") {
                n += 3;
            }
            n
        } else if ["==", "!=", "<=", ">=", "||", "&&", "<-"]
            .iter()
            .any(|op| s.starts_with(op))
        {
            2
        } else {
            require(
                b"{}();:.<>=!+-,*/".contains(&b),
                "unsupported counter token",
            )?;
            1
        };
        out.push(&s[..n]);
        s = &s[n..];
    }
    Ok(out)
}

#[derive(Clone, Copy)]
struct Value(Type, Reg);
#[derive(Clone, Copy)]
struct Binding {
    value: Value,
    mutable: bool,
}
#[derive(Default)]
struct Env<'a> {
    locals: HashMap<&'a str, Binding>,
    futures: HashMap<&'a str, Option<usize>>,
    outer: HashMap<&'a str, Binding>,
    captured: Option<Reg>,
    child: bool,
    asynchronous: bool,
    counters: usize,
    in_loop: bool,
}
struct Parser<'a, 'p> {
    tokens: Vec<&'a str>,
    pos: usize,
    library: bool,
    std_name: Option<&'a str>,
    core_name: Option<&'a str>,
    env: Env<'a>,
    f: Function,
    functions: &'p mut Vec<Function>,
}

impl<'a, 'p> Parser<'a, 'p> {
    fn new(tokens: Vec<&'a str>, functions: &'p mut Vec<Function>, library: bool) -> Self {
        Self {
            tokens,
            pos: 0,
            library,
            std_name: None,
            core_name: None,
            env: Env::default(),
            f: Function::new(String::new()),
            functions,
        }
    }
    fn peek(&self) -> &'a str {
        self.tokens.get(self.pos).copied().unwrap_or("")
    }
    fn eat(&mut self, token: &str) -> bool {
        if self.peek() != token {
            return false;
        }
        self.pos += 1;
        true
    }
    fn need(&mut self, token: &str) -> R<()> {
        if self.eat(token) {
            Ok(())
        } else {
            Err(format!("expected {token} at token {}", self.pos))
        }
    }
    fn name(&mut self) -> R<&'a str> {
        let s = self.peek();
        require(
            s.as_bytes()
                .first()
                .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
                && !matches!(
                    s,
                    "pub"
                        | "import"
                        | "module"
                        | "fnc"
                        | "val"
                        | "let"
                        | "return"
                        | "if"
                        | "fi"
                        | "then"
                        | "do"
                        | "for"
                        | "await"
                        | "async"
                        | "cpu"
                        | "task"
                        | "true"
                        | "false"
                        | "new"
                        | "throw"
                        | "void"
                        | "bool"
                        | "u64"
                        | "float"
                        | "int"
                        | "end"
                        | "as"
                        | "from"
                        | "Future"
                        | "ShardedCounter"
                ),
            "expected identifier",
        )?;
        self.pos += 1;
        Ok(s)
    }
    fn fresh(&self, s: &str) -> R<()> {
        require(
            s != "stdio"
                && Some(s) != self.core_name
                && Some(s) != self.std_name
                && !self.env.locals.contains_key(s)
                && !self.env.outer.contains_key(s)
                && !self.env.futures.contains_key(s)
                && self.env.locals.len() < 256,
            "duplicate or reserved binding",
        )
    }
    fn ty(&mut self) -> R<Type> {
        if self.eat("u64") {
            return Ok(U64);
        }
        if self.eat("int") {
            return Ok(Int);
        }
        if self.eat("float") {
            return Ok(Float);
        }
        if self.eat("void") {
            return Ok(Void);
        }
        if self.eat("bool") {
            return Ok(Bool);
        }
        self.need("ShardedCounter")?;
        self.need("<")?;
        let t = if self.eat("int") {
            IntHandle
        } else if self.eat("u64") {
            U64Handle
        } else {
            self.need("float")?;
            FloatHandle
        };
        self.need(">")?;
        Ok(t)
    }
    fn imports(&mut self) -> R<()> {
        while self.eat("import") {
            self.need("module")?;
            let id = self.name()?;
            let alias = if self.eat("as") { self.name()? } else { id };
            self.fresh(alias)?;
            self.need("from")?;
            match id {
                "counter_math" if self.core_name.is_none() => {
                    self.need("\"atto.core/counter_math\"")?;
                    self.core_name = Some(alias);
                }
                "sharded_counter" if self.std_name.is_none() && !self.library => {
                    self.need("\"atto.std/sharded_counter\"")?;
                    self.std_name = Some(alias);
                }
                _ => return Err("invalid counter module identity".into()),
            }
            self.need(";")?;
        }
        Ok(())
    }
    fn reg(&mut self) -> Reg {
        let r = self.f.registers;
        self.f.registers += 1;
        r
    }
    fn constant(&mut self, t: Type, x: i64) -> Value {
        let r = self.reg();
        self.f.code.push(Op::Const(r, x));
        Value(t, r)
    }
    fn host(&mut self, t: Type, op: Host, a: Reg, b: Reg) -> Value {
        let r = self.reg();
        self.f.code.push(Op::Host(r, op, a, b));
        Value(t, r)
    }
    fn local(&mut self, id: &str) -> R<Value> {
        if let Some(b) = self.env.locals.get(id) {
            return Ok(b.value);
        }
        let v = self.env.outer.get(id).ok_or("unknown binding")?.value;
        require(
            v.0.handle() && self.env.captured.is_none_or(|prev| prev == v.1),
            "CPU task must capture one immutable counter",
        )?;
        self.env.captured = Some(v.1);
        Ok(Value(v.0, 1))
    }
    fn arguments(&mut self, depth: usize) -> R<Vec<Value>> {
        self.need("(")?;
        let mut args = vec![];
        if !self.eat(")") {
            loop {
                require(args.len() < 3, "too many arguments")?;
                let v = self.expr(depth + 1, 0)?;
                require(
                    !v.0.handle()
                        || self.env.locals.values().any(|b| b.value.1 == v.1)
                        || (self.env.child && v.1 == 1),
                    "bind a new counter to an immutable local",
                )?;
                args.push(v);
                if self.eat(")") {
                    break;
                }
                self.need(",")?;
            }
        }
        Ok(args)
    }
    fn call(&mut self, owner: &str, depth: usize) -> R<Value> {
        self.need(".")?;
        let member = self.name()?;
        let a = self.arguments(depth)?;
        let module = if Some(owner) == self.std_name {
            Some("sharded_counter")
        } else if Some(owner) == self.core_name {
            Some("counter_math")
        } else {
            None
        };
        if let Some(module) = module {
            let name = format!("{module}.{member}");
            let index = self
                .functions
                .iter()
                .position(|f| f.name == name)
                .ok_or("unknown module function")?;
            let function = &self.functions[index];
            require(
                function.params.iter().copied().eq(a.iter().map(|v| v.0)),
                "argument type mismatch",
            )?;
            let result = function.result;
            if result.handle()
                && !a.is_empty()
                && let Some(Op::Const(r, x)) = self.f.code.last()
                && *r == a[0].1
            {
                require((1..=4096).contains(x), "invalid counter parallelism")?;
            }
            let r = self.reg();
            self.f
                .code
                .push(Op::Call(r, index, a.iter().map(|v| v.1).collect()));
            return Ok(Value(result, r));
        }
        let Value(t, h) = self.local(owner)?;
        if let (U64, "wrapping_add", [Value(U64, delta)]) = (t, member, a.as_slice()) {
            let dst = self.reg();
            self.f.code.push(Op::WrappingAdd(dst, h, *delta));
            return Ok(Value(U64, dst));
        }
        let number = t.number()?;
        Ok(match (member, a.as_slice()) {
            ("add", [Value(t, x)]) if *t == number => self.host(Void, Host::Add, h, *x),
            ("load_cell" | "load_shard", [Value(Int, i)]) => self.host(number, Host::Load, h, *i),
            ("retained_shards", []) => self.host(Int, Host::Width, h, 0),
            ("set_parallelism", [Value(Int, n)]) if self.library => {
                self.host(Void, Host::Resize, h, *n)
            }
            _ => return Err("invalid counter method or argument type".into()),
        })
    }
    fn atom(&mut self, d: usize) -> R<Value> {
        if self.eat("(") {
            let x = self.expr(d + 1, 0)?;
            self.need(")")?;
            return Ok(x);
        }
        if self.eat("!") {
            let x = self.expr(d + 1, 7)?;
            require(x.0 == Bool, "expected bool")?;
            let r = self.reg();
            self.f.code.push(Op::Compare(r, Compare::Eq, x.1, 0));
            return Ok(Value(Bool, r));
        }
        if self.eat("true") {
            return Ok(self.constant(Bool, 1));
        }
        if self.eat("false") {
            return Ok(self.constant(Bool, 0));
        }
        let neg = self.eat("-");
        let word = self.peek();
        if neg || word.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            self.pos += 1;
            let digits = if neg {
                format!("-{word}")
            } else {
                word.to_owned()
            };
            if let Some(raw) = word.strip_suffix("u64") {
                require(!neg, "invalid u64 literal")?;
                let bits = raw.parse::<u64>().map_err(|_| "invalid u64 literal")?;
                return Ok(self.constant(U64, bits as i64));
            }
            if word.contains('.') {
                let x = digits.parse::<f64>().map_err(|_| "invalid float")?;
                require(x.is_finite(), "invalid float")?;
                return Ok(self.constant(Float, x.to_bits() as i64));
            }
            return Ok(self.constant(Int, digits.parse().map_err(|_| "invalid integer")?));
        }
        let id = self.name()?;
        if id == "Integer"
            && self.peek() == "."
            && self.tokens.get(self.pos + 1) == Some(&"div_trunc")
        {
            self.pos += 2;
            self.need("(")?;
            let x = self.expr(d + 1, 0)?;
            self.need(",")?;
            let y = self.expr(d + 1, 0)?;
            self.need(")")?;
            require(x.0 == Int && y.0 == Int, "expected integer operands")?;
            return Ok(self.host(Int, Host::Div, x.1, y.1));
        }
        if self.peek() == "." {
            self.call(id, d)
        } else {
            self.local(id)
        }
    }
    fn expr(&mut self, d: usize, min: u8) -> R<Value> {
        require(d <= 32, "expression depth exceeded")?;
        let mut x = self.atom(d)?;
        loop {
            let op = self.peek();
            let prec = match op {
                "||" => 1,
                "&&" => 2,
                "==" | "!=" => 3,
                "<" | ">" | "<=" | ">=" => 4,
                "+" | "-" => 5,
                "*" | "/" => 6,
                _ => break,
            };
            if prec < min {
                break;
            }
            // int / int is a double, and this lane has no floating-point division.
            require(
                op != "/",
                "E_INT_DIVISION: '/' on two ints gives a double, which is not supported here; use Integer.div_trunc(a, b)",
            )?;
            self.pos += 1;
            if prec <= 2 {
                require(x.0 == Bool, "expected bool")?;
                let r = self.reg();
                self.f.code.push(Op::Copy(r, x.1));
                let test = if op == "||" {
                    let tmp = self.reg();
                    self.f.code.push(Op::Compare(tmp, Compare::Eq, r, 0));
                    tmp
                } else {
                    r
                };
                let skip = self.branch(test);
                let y = self.expr(d + 1, prec + 1)?;
                require(y.0 == Bool, "expected bool")?;
                self.f.code.push(Op::Copy(r, y.1));
                self.end_branch(skip);
                x = Value(Bool, r);
                continue;
            }
            let y = self.expr(d + 1, prec + 1)?;
            require(x.0 == y.0, "argument type mismatch")?;
            if x.0 == Float && op == "+" {
                x = self.host(Float, Host::FloatPlus, x.1, y.1);
                continue;
            }
            require(
                x.0 == Int || (x.0 == U64 && prec < 5),
                "expected integer operands",
            )?;
            if prec >= 5 {
                let kind = match op {
                    "+" => Host::Plus,
                    "-" => Host::Minus,
                    _ => Host::Mul,
                };
                x = self.host(Int, kind, x.1, y.1);
            } else {
                let c = match op {
                    "==" => Compare::Eq,
                    "!=" => Compare::Ne,
                    "<" if x.0 == U64 => Compare::Ult,
                    ">" if x.0 == U64 => Compare::Ugt,
                    "<=" if x.0 == U64 => Compare::Ule,
                    ">=" if x.0 == U64 => Compare::Uge,
                    "<" => Compare::Lt,
                    ">" => Compare::Gt,
                    "<=" => Compare::Le,
                    _ => Compare::Ge,
                };
                let r = self.reg();
                self.f.code.push(Op::Compare(r, c, x.1, y.1));
                x = Value(Bool, r);
            }
        }
        Ok(x)
    }
    fn branch(&mut self, r: Reg) -> usize {
        let i = self.f.code.len();
        self.f.code.push(Op::BranchFalse(r, 0));
        i
    }
    fn end_branch(&mut self, i: usize) {
        let end = self.f.code.len();
        if let Op::BranchFalse(_, dest) = &mut self.f.code[i] {
            *dest = end
        }
    }
    fn task(&mut self) -> R<()> {
        require(
            self.env.asynchronous && !self.env.child && self.env.futures.len() < 32,
            "expected async main with available task slot",
        )?;
        self.need("<")?;
        self.need("void")?;
        self.need(">")?;
        let name = self.name()?;
        self.fresh(name)?;
        for t in ["=", "cpu", "task", "{"] {
            self.need(t)?
        }
        let task = Function::new(format!("task.{name}"));
        let parent = std::mem::replace(&mut self.f, task);
        let mut env = std::mem::take(&mut self.env);
        self.env.outer = std::mem::take(&mut env.locals);
        self.env.child = true;
        self.reg(); // one immutable parameter for the captured handle
        self.block(0, "}")?;
        self.need(";")?;
        let capture = self.env.captured.ok_or("expected a counter capture")?;
        env.locals = std::mem::take(&mut self.env.outer);
        self.env = env;
        let ty = self
            .env
            .locals
            .values()
            .find(|b| b.value.1 == capture)
            .ok_or("missing capture")?
            .value
            .0;
        self.f.params.push(ty);
        let index = self.functions.len();
        self.functions.push(std::mem::replace(&mut self.f, parent));
        let future = self.env.futures.len();
        self.env.futures.insert(name, Some(future));
        self.host(Void, Host::Spawn(index), capture, 0);
        Ok(())
    }
    fn explicit_update(&mut self) -> bool {
        self.tokens.get(self.pos + 2) == Some(&"<-") && self.eat("set")
    }
    fn counted(&mut self, d: usize) -> R<()> {
        require(!self.env.in_loop, "nested guest loops unsupported")?;
        self.need("(")?;
        self.need("let")?;
        let id = self.name()?;
        self.fresh(id)?;
        for t in ["=", "0", ";", id, "<"] {
            self.need(t)?
        }
        let limit = if self.library {
            self.expr(0, 0)?
        } else {
            let n = self
                .peek()
                .parse::<i64>()
                .map_err(|_| "expected literal loop bound")?;
            require((0..=10_000_000).contains(&n), "loop limit exceeded")?;
            self.pos += 1;
            self.constant(Int, n)
        };
        require(limit.0 == Int, "invalid loop bound")?;
        self.need(";")?;
        let op = if self.explicit_update() { "<-" } else { "=" };
        for t in [id, op, id, "+", "1", ")", "{"] {
            self.need(t)?
        }
        let i = self.constant(Int, 0);
        self.env.locals.insert(
            id,
            Binding {
                value: i,
                mutable: false,
            },
        );
        let one = self.constant(Int, 1);
        let start = self.f.code.len();
        let test = self.reg();
        self.f
            .code
            .push(Op::Compare(test, Compare::Lt, i.1, limit.1));
        let skip = self.branch(test);
        self.env.in_loop = true;
        self.block(d + 1, "}")?;
        self.env.in_loop = false;
        self.env.locals.remove(id);
        self.f.code.push(Op::Host(i.1, Host::Plus, i.1, one.1));
        self.f.code.push(Op::Jump(start));
        self.end_branch(skip);
        Ok(())
    }
    fn block(&mut self, d: usize, end: &str) -> R<()> {
        require(d <= 16, "block depth exceeded")?;
        let outer = self.env.locals.clone();
        let mut returned = false;
        while !self.eat(end) {
            require(!returned, "unreachable statement")?;
            if self.eat("return") {
                require(
                    self.library || d == 0 || self.f.result == Int,
                    "unexpected early return",
                )?;
                let v = if self.peek() == ";" {
                    Value(Void, 0)
                } else if self.library && self.eat("new") {
                    let ty = self.ty()?;
                    let a = self.arguments(0)?;
                    require(
                        ty.handle() && (a.is_empty() || matches!(a.as_slice(), [Value(Int, _)])),
                        "invalid constructor",
                    )?;
                    self.host(
                        ty,
                        Host::New {
                            float: ty == FloatHandle,
                            automatic: a.is_empty(),
                        },
                        a.first().map_or(0, |v| v.1),
                        0,
                    )
                } else {
                    let value = self.expr(0, 0)?;
                    require(value.0 != Void, "unexpected void expression")?;
                    value
                };
                require(v.0 == self.f.result, "incorrect return type")?;
                self.f.code.push(Op::Return(v.1));
                returned = true;
            } else if self.library && self.eat("throw") {
                for s in [
                    "!",
                    "new",
                    "Error",
                    "(",
                    "\"invalid counter parallelism\"",
                    ")",
                ] {
                    self.need(s)?
                }
                self.host(Void, Host::Invalid, 0, 0);
            } else if self.eat("if") {
                let v = self.expr(0, 0)?;
                require(v.0 == Bool, "expected bool")?;
                if !self.eat("then") {
                    self.need("do")?
                }
                let skip = self.branch(v.1);
                self.block(d + 1, "fi")?;
                self.end_branch(skip);
                continue;
            } else if self.eat("for") {
                self.counted(d)?;
                continue;
            } else if self.eat("await") {
                let id = self.name()?;
                require(d == 0 && !self.env.child, "await requires main scope")?;
                let slot = self
                    .env
                    .futures
                    .get_mut(id)
                    .and_then(Option::take)
                    .ok_or("await requires a live task exactly once")?;
                self.host(Void, Host::Join(slot), 0, 0);
            } else if self.eat("stdio") {
                require(
                    !self.library && !self.env.child && self.std_name.is_some(),
                    "stdout requires hosted main",
                )?;
                for s in [".", "stdout", ".", "write", "("] {
                    self.need(s)?
                }
                let text = self.peek();
                if text.starts_with('"') {
                    self.pos += 1;
                    self.host(Void, Host::Text(text[1..text.len() - 1].to_owned()), 0, 0);
                } else {
                    let x = self.expr(0, 0)?;
                    require(matches!(x.0, Int | U64 | Float), "invalid stdout argument")?;
                    self.host(Void, Host::Print(x.0), x.1, 0);
                }
                self.need(")")?;
            } else {
                let mutable = self.eat("let");
                if mutable || self.eat("val") {
                    if !mutable && self.eat("Future") {
                        require(d == 0, "task must be at main scope")?;
                        self.task()?;
                        continue;
                    }
                    let typed = matches!(
                        self.peek(),
                        "int" | "u64" | "float" | "bool" | "ShardedCounter"
                    );
                    let first = if typed { Some(self.ty()?) } else { None };
                    let id = self.name()?;
                    self.fresh(id)?;
                    let declared = if first.is_some() {
                        first
                    } else if self.eat(":") {
                        Some(self.ty()?)
                    } else {
                        None
                    };
                    self.need("=")?;
                    let x = self.expr(0, 0)?;
                    require(
                        x.0 != Void && declared.is_none_or(|t| t == x.0),
                        "invalid binding type",
                    )?;
                    if x.0.handle() {
                        require(
                            !mutable
                                && !self.env.child
                                && d == 0
                                && self.env.counters < 32
                                && matches!(self.f.code.last(),Some(Op::Call(r,_,_)) if *r==x.1),
                            "counter must be created once in a top-level val",
                        )?;
                        self.env.counters += 1;
                    }
                    let r = self.reg();
                    self.f.code.push(Op::Copy(r, x.1));
                    self.env.locals.insert(
                        id,
                        Binding {
                            value: Value(x.0, r),
                            mutable,
                        },
                    );
                } else {
                    let explicit = self.explicit_update();
                    let id = self.name()?;
                    if explicit || self.eat("=") {
                        if explicit {
                            self.need("<-")?;
                        }
                        let binding = *self.env.locals.get(id).ok_or("unknown local")?;
                        let x = self.expr(0, 0)?;
                        require(
                            binding.mutable && binding.value.0 == x.0,
                            "immutable or mistyped assignment",
                        )?;
                        self.f.code.push(Op::Copy(binding.value.1, x.1));
                    } else {
                        let x = self.call(id, 0)?;
                        require(!x.0.handle(), "counter result must have an owner")?;
                    }
                }
            }
            self.need(";")?;
        }
        require(d != 0 || returned, "missing final return")?;
        self.env.locals = outer;
        Ok(())
    }

    fn library(&mut self, module: &str) -> R<()> {
        self.imports()?;
        require(
            (module == "counter_math") == self.core_name.is_none(),
            "unexpected dependency",
        )?;
        for s in ["define", "module", module, "as"] {
            self.need(s)?
        }
        while !self.eat("end") {
            self.need("pub")?;
            self.need("fnc")?;
            let name = format!("{module}.{}", self.name()?);
            require(
                !self.functions.iter().any(|f| f.name == name),
                "duplicate function",
            )?;
            self.f = Function::new(name);
            self.env = Env::default();
            self.need("(")?;
            if !self.eat(")") {
                loop {
                    let t = self.ty()?;
                    let id = self.name()?;
                    self.fresh(id)?;
                    require(t != Void && self.f.params.len() < 3, "invalid parameter")?;
                    self.f.params.push(t);
                    let r = self.reg();
                    self.env.locals.insert(
                        id,
                        Binding {
                            value: Value(t, r),
                            mutable: false,
                        },
                    );
                    if self.eat(")") {
                        break;
                    }
                    self.need(",")?;
                }
            }
            self.need(":")?;
            self.f.result = self.ty()?;
            self.need("{")?;
            self.block(0, "}")?;
            self.functions
                .push(std::mem::replace(&mut self.f, Function::new(String::new())));
        }
        require(self.peek().is_empty(), "extra declarations")
    }
    fn main(mut self) -> R<()> {
        self.need("pub")?;
        self.env.asynchronous = self.eat("async") || self.eat("suspends");
        for s in ["fnc", "main", "(", ")", ":"] {
            self.need(s)?
        }
        self.f.name = "main".into();
        self.f.result = self.ty()?;
        require(
            self.f.result == Void
                || (self.std_name.is_none() && !self.env.asynchronous && self.f.result == Int),
            "expected void hosted main or int core main",
        )?;
        self.need("{")?;
        self.block(0, "}")?;
        require(
            self.env.futures.values().all(Option::is_none),
            "every CPU task must be awaited",
        )?;
        require(self.peek().is_empty(), "extra declarations")?;
        require(
            self.std_name.is_none() || self.env.counters > 0,
            "hosted main requires a counter binding",
        )?;
        self.functions.push(self.f);
        Ok(())
    }
}

/// Select this profile only for a real counter module header. Other sources
/// continue through the caller's normal frontend and capability gates.
pub fn compile(source: &str) -> R<Option<Program>> {
    let core = include_str!("../../stdlib/core/counter_math.atto");
    let std_unit = include_str!("../../stdlib/std/sharded_counter.atto");
    let Ok(tokens) = lex(source) else {
        return Ok(None);
    };
    if !matches!(
        tokens.as_slice(),
        ["import", "module", "counter_math" | "sharded_counter", ..]
    ) {
        return Ok(None);
    }
    let mut functions = vec![];
    Parser::new(lex(core)?, &mut functions, true).library("counter_math")?;
    let mut guest = Parser::new(tokens, &mut functions, false);
    guest.imports()?;
    if guest.std_name.is_some() {
        Parser::new(lex(std_unit)?, guest.functions, true).library("sharded_counter")?;
    }
    guest.main()?;
    require(
        functions
            .iter()
            .all(|f| f.registers <= 2048 && f.code.len() <= 4096),
        "counter function budget exceeded",
    )?;
    Ok(Some(Program {
        entry: functions.len() - 1,
        functions,
    }))
}
