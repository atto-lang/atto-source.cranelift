//! Closed, signed-i64 value-loop profile using the canonical source lexer.
//! Initializers are signed literals. The body is one guarded break followed
//! by terminal recur; all RHS expressions evaluate before any state update.
use super::{Expr, LoopStep, Parser, Program, Token, integer_digits, validate_ast_depth};

fn deny(why: &str) -> String {
    format!("E_VALUE_RECUR_PROFILE: {why}")
}

struct Reader<'a> {
    p: Parser<'a>,
    names: Vec<String>,
}

impl<'a> Reader<'a> {
    fn word(&mut self, w: &'a str) -> Result<(), String> {
        self.p.expect(Token::Word(w))
    }
    fn punct(&mut self, c: u8) -> Result<(), String> {
        self.p.expect(Token::Punct(c))
    }
    fn eat(&mut self, c: u8) -> Result<bool, String> {
        self.p.take(Token::Punct(c))
    }
    fn literal(&mut self) -> Result<Expr, String> {
        let negative = self.eat(b'-')?;
        let Token::Number(raw) = self.p.current else {
            return Err(deny("signed literal initializer required"));
        };
        let digits = integer_digits(raw)?;
        let value = if negative {
            format!("-{digits}").parse::<i64>()
        } else {
            digits.parse::<i64>()
        }
        .map_err(|_| deny("i64 literal range"))?;
        self.p.next()?;
        self.p.node(Expr::Literal(value))
    }
    fn atom(&mut self, depth: usize) -> Result<Expr, String> {
        if depth > 32 {
            return Err(deny("expression depth"));
        }
        if self.eat(b'(')? {
            let x = self.expr(0, depth + 1)?;
            self.punct(b')')?;
            return Ok(x);
        }
        if self.p.current == Token::Punct(b'-') {
            // A negative literal may be INT64_MIN; preserve checked unary negation
            // of a nonliteral expression in the ordinary backend.
            self.p.next()?;
            if let Token::Number(raw) = self.p.current {
                let digits = integer_digits(raw)?;
                let v = format!("-{digits}")
                    .parse::<i64>()
                    .map_err(|_| deny("i64 literal range"))?;
                self.p.next()?;
                return self.p.node(Expr::Literal(v));
            }
            let x = self.atom(depth + 1)?;
            return self.p.node(Expr::Neg(Box::new(x)));
        }
        match self.p.current {
            Token::Number(_) => self.literal(),
            Token::Word(name) => {
                let slot = self
                    .names
                    .iter()
                    .position(|n| n == name)
                    .ok_or_else(|| deny("unbound loop state"))?;
                self.p.next()?;
                self.p.node(Expr::Local(slot))
            }
            _ => Err(deny("signed scalar operand required")),
        }
    }
    fn expr(&mut self, min: u8, depth: usize) -> Result<Expr, String> {
        if depth > 32 {
            return Err(deny("expression depth"));
        }
        let mut lhs = self.atom(depth)?;
        loop {
            let Token::Punct(op) = self.p.current else {
                break;
            };
            let precedence = match op {
                b'+' | b'-' => 1,
                b'*' => 2,
                _ => break,
            };
            if precedence < min {
                break;
            }
            self.p.next()?;
            let rhs = self.expr(precedence + 1, depth + 1)?;
            let a = Box::new(lhs);
            let b = Box::new(rhs);
            lhs = self.p.node(match op {
                b'+' => Expr::Add(a, b),
                b'-' => Expr::Sub(a, b),
                b'*' => Expr::Mul(a, b),
                _ => unreachable!(),
            })?;
        }
        Ok(lhs)
    }
    fn condition(&mut self) -> Result<Expr, String> {
        let a = self.expr(0, 0)?;
        let Token::Punct(op) = self.p.current else {
            return Err(deny("comparison required"));
        };
        if !matches!(op, b'<' | b'>' | b'=' | b'!') {
            return Err(deny("comparison required"));
        }
        self.p.next()?;
        let eq = self.eat(b'=')?;
        let code = match (op, eq) {
            (b'=', true) => 0,
            (b'!', true) => 1,
            (b'<', false) => 2,
            (b'<', true) => 3,
            (b'>', false) => 4,
            (b'>', true) => 5,
            _ => return Err(deny("comparison required")),
        };
        let b = self.expr(0, 0)?;
        self.p.node(Expr::Compare(code, Box::new(a), Box::new(b)))
    }
    fn body(&mut self) -> Result<Program, String> {
        self.punct(b'(')?;
        let mut args = Vec::new();
        loop {
            if args.len() == 8 {
                return Err(deny("at most eight state slots"));
            }
            self.word("val")?;
            let n = self.p.aggregate_name()?;
            if matches!(n.as_str(), "int" | "recur") || self.names.contains(&n) {
                return Err(deny("duplicate or reserved state name"));
            }
            self.punct(b':')?;
            self.word("int")?;
            self.punct(b'=')?;
            let init = self.literal()?;
            self.names.push(n);
            args.push(init);
            if self.eat(b')')? {
                break;
            }
            self.punct(b',')?;
        }
        self.punct(b'{')?;
        self.word("if")?;
        let stop = self.condition()?;
        self.punct(b'{')?;
        self.word("break")?;
        let result = self.expr(0, 0)?;
        self.punct(b';')?;
        self.punct(b'}')?;
        self.word("recur")?;
        self.punct(b'(')?;
        let n = args.len();
        let mut steps = Vec::with_capacity(n * 2);
        for i in 0..n {
            if i != 0 {
                self.punct(b',')?;
            }
            // Every RHS can reference only the original state names. The fresh
            // temporary slots are never introduced into the source name table.
            steps.push(LoopStep::Bind(self.expr(0, 0)?, false));
        }
        self.punct(b')')?;
        self.punct(b';')?;
        self.punct(b'}')?;
        self.punct(b';')?;
        self.punct(b'}')?;
        self.p.expect(Token::End)?;
        for i in 0..n {
            steps.push(LoopStep::Set(i, self.p.node(Expr::Local(n + i))?));
        }
        let zero = self.p.node(Expr::Literal(0))?;
        let condition = self
            .p
            .node(Expr::Compare(0, Box::new(stop), Box::new(zero)))?;
        let result = self.p.node(Expr::ScalarLoop(
            args,
            (0..n).collect(),
            Box::new(condition),
            steps,
            Vec::new(),
            Box::new(result),
        ))?;
        validate_ast_depth(&result)?;
        Ok(Program {
            parameters: Vec::new(),
            locals: Vec::new(),
            result,
            trace_steps: Vec::new(),
        })
    }
}

/// Select only the complete canonical entry prefix followed by the loop token.
/// No fallback after selection; malformed selected sources remain denied.
pub(super) fn admit(source: &str) -> Option<Result<Program, String>> {
    let mut p = Parser::new(source).ok()?;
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
        Token::Word("loop"),
    ] {
        if p.current != token {
            return None;
        }
        if let Err(e) = p.next() {
            return Some(Err(e));
        }
    }
    Some(
        Reader {
            p,
            names: Vec::new(),
        }
        .body(),
    )
}
