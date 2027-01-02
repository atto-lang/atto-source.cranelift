//! Opt-in unary signed-i32 native profile. No implicit widening, calls,
//! allocation, or general frontend support.
mod admission;
use crate::frontend::primitive_spelling::{canonical, is_type_name};
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::{AbiParam, Block, InstBuilder, TrapCode, Value, types};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_module::{Linkage, Module, default_libcall_names};
use cranelift_object::{ObjectBuilder, ObjectModule};
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, String>;
fn error(message: &str) -> String {
    format!("E_CHECKED_I32_SOURCE: {message}")
}

#[derive(Debug)]
enum Expr {
    Const(i32),
    Name(String),
    Neg(Box<Expr>),
    Binary(u8, Box<Expr>, Box<Expr>),
}
enum Cond {
    Compare(IntCC, Expr, Expr),
    And(Box<Cond>, Box<Cond>),
    Or(Box<Cond>, Box<Cond>),
}
struct Program {
    param: String,
    locals: Vec<(String, Expr)>,
    guard: Option<(Cond, Expr)>,
    tail: Expr,
}
struct Parser<'a> {
    tokens: Vec<&'a str>,
    at: usize,
    names: BTreeSet<String>,
}

fn tokenize(source: &str) -> Result<Vec<&str>> {
    if source.len() > 16384 || !source.is_ascii() {
        return Err(error("ASCII source budget"));
    }
    let bytes = source.as_bytes();
    let mut i = 0;
    let mut tokens = Vec::new();
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if tokens.len() == 512 {
            return Err(error("token budget"));
        }
        let start = i;
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
        } else if bytes[i].is_ascii_digit() {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
        } else {
            i += 1;
            match bytes[start] {
                b'<' | b'>' => {
                    if bytes.get(i) == Some(&b'=') {
                        i += 1;
                    }
                }
                b'&' | b'|' => {
                    if bytes.get(i) != Some(&bytes[start]) {
                        return Err(error("unsupported operator"));
                    }
                    i += 1;
                }
                b'(' | b')' | b'{' | b'}' | b':' | b';' | b'=' | b'+' | b'-' | b'*' => {}
                _ => return Err(error("unsupported token")),
            }
        }
        tokens.push(canonical(&source[start..i]));
    }
    Ok(tokens)
}
impl<'a> Parser<'a> {
    fn peek(&self) -> &'a str {
        self.tokens.get(self.at).copied().unwrap_or("")
    }
    fn take(&mut self, t: &str) -> bool {
        if self.peek() == t {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, t: &str) -> Result<()> {
        if self.take(t) {
            Ok(())
        } else {
            Err(error(&format!("expected {t}, found {}", self.peek())))
        }
    }
    fn name(&mut self) -> Result<String> {
        let t = self.peek();
        if !t
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
            || t.len() > 64
            || is_type_name(t)
            || matches!(
                t,
                "pub"
                    | "fnc"
                    | "main"
                    | "i32"
                    | "int"
                    | "const"
                    | "return"
                    | "do"
                    | "if"
                    | "then"
                    | "else"
                    | "fi"
                    | "eq"
                    | "neq"
                    | "true"
                    | "false"
                    | "cpu"
                    | "gpu"
                    | "quantum"
                    | "await"
                    | "task"
            )
        {
            return Err(error("invalid identifier"));
        }
        self.at += 1;
        Ok(t.to_owned())
    }
    fn number(&mut self, negative: bool) -> Result<Expr> {
        let t = self.peek();
        let n = t.parse::<i64>().map_err(|_| error("integer literal"))?;
        self.at += 1;
        let v = if negative { -n } else { n };
        Ok(Expr::Const(
            i32::try_from(v).map_err(|_| error("literal outside i32"))?,
        ))
    }
    fn expr(&mut self, min_prec: u8, depth: u8) -> Result<Expr> {
        if depth > 32 {
            return Err(error("expression depth"));
        }
        let mut lhs = if self.take("-") {
            if self
                .peek()
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_digit)
            {
                self.number(true)?
            } else {
                Expr::Neg(Box::new(self.expr(3, depth + 1)?))
            }
        } else if self.take("(") {
            let e = self.expr(0, depth + 1)?;
            self.expect(")")?;
            e
        } else if self
            .peek()
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_digit)
        {
            self.number(false)?
        } else {
            let name = self.name()?;
            if !self.names.contains(&name) {
                return Err(error("unresolved name"));
            }
            Expr::Name(name)
        };
        loop {
            let (op, prec) = match self.peek() {
                "+" => (b'+', 1),
                "-" => (b'-', 1),
                "*" => (b'*', 2),
                _ => break,
            };
            if prec < min_prec {
                break;
            }
            self.at += 1;
            let rhs = self.expr(prec + 1, depth + 1)?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }
    fn comparison(&mut self) -> Result<Cond> {
        let a = self.expr(0, 0)?;
        let cc = match self.peek() {
            "<" => IntCC::SignedLessThan,
            "<=" => IntCC::SignedLessThanOrEqual,
            ">" => IntCC::SignedGreaterThan,
            ">=" => IntCC::SignedGreaterThanOrEqual,
            "eq" => IntCC::Equal,
            "neq" => IntCC::NotEqual,
            _ => return Err(error("expected signed comparison")),
        };
        self.at += 1;
        Ok(Cond::Compare(cc, a, self.expr(0, 0)?))
    }
    fn conjunction(&mut self) -> Result<Cond> {
        let mut c = self.comparison()?;
        while self.take("&&") {
            c = Cond::And(Box::new(c), Box::new(self.comparison()?));
        }
        Ok(c)
    }
    fn condition(&mut self) -> Result<Cond> {
        let mut c = self.conjunction()?;
        while self.take("||") {
            c = Cond::Or(Box::new(c), Box::new(self.conjunction()?));
        }
        Ok(c)
    }
    fn ret(&mut self) -> Result<Expr> {
        self.expect("return")?;
        let e = self.expr(0, 0)?;
        self.expect(";")?;
        Ok(e)
    }
    fn parse(mut self) -> Result<Program> {
        for t in ["pub", "fnc", "main", "(", "i32"] {
            self.expect(t)?;
        }
        let param = self.name()?;
        self.names.insert(param.clone());
        for t in [")", ":", "i32", "{"] {
            self.expect(t)?;
        }
        let mut locals = Vec::new();
        while self.take("const") {
            self.expect("i32")?;
            let n = self.name()?;
            self.expect("=")?;
            let e = self.expr(0, 0)?;
            self.expect(";")?;
            if !self.names.insert(n.clone()) {
                return Err(error("duplicate binding"));
            }
            locals.push((n, e));
        }
        let (guard, tail) = if self.take("do") {
            self.expect("if")?;
            let c = self.condition()?;
            self.expect("then")?;
            let yes = self.ret()?;
            let tail = if self.take("else") {
                let e = self.ret()?;
                self.expect("fi")?;
                e
            } else {
                self.expect("fi")?;
                self.ret()?
            };
            (Some((c, yes)), tail)
        } else {
            (None, self.ret()?)
        };
        self.expect("}")?;
        if self.at != self.tokens.len() {
            return Err(error("trailing source"));
        }
        Ok(Program {
            param,
            locals,
            guard,
            tail,
        })
    }
}
fn scale_thresholds(factor: i32) -> Option<(i64, i64, i64, bool)> {
    let f = i64::from(factor);
    let magnitude = f.abs();
    if f == 0 || f == 1 || magnitude & (magnitude - 1) != 0 {
        return None;
    }
    let shift = i64::from(magnitude.trailing_zeros());
    let min = i64::from(i32::MIN);
    let max = i64::from(i32::MAX);
    if f < 0 {
        Some((-max / magnitude, (-min / magnitude).min(max), shift, true))
    } else {
        Some((min / magnitude, max / magnitude, shift, false))
    }
}
fn expression(
    b: &mut FunctionBuilder<'_>,
    e: &Expr,
    vars: &BTreeMap<String, Value>,
    optimize_scale: bool,
) -> Result<Value> {
    Ok(match e {
        Expr::Const(v) => b.ins().iconst(types::I32, i64::from(*v)),
        Expr::Name(n) => *vars
            .get(n)
            .ok_or_else(|| error("unresolved lowering name"))?,
        Expr::Neg(a) => {
            let v = expression(b, a, vars, optimize_scale)?;
            let z = b.ins().iconst(types::I32, 0);
            let (out, ov) = b.ins().ssub_overflow(z, v);
            b.ins().trapnz(ov, TrapCode::INTEGER_OVERFLOW);
            out
        }
        Expr::Binary(op, a, c) => {
            let lhs = expression(b, a, vars, optimize_scale)?;
            let rhs = expression(b, c, vars, optimize_scale)?;
            if optimize_scale && *op == b'*' {
                let candidate = match (a.as_ref(), c.as_ref()) {
                    (Expr::Name(_), Expr::Const(f)) => Some((lhs, *f)),
                    (Expr::Const(f), Expr::Name(_)) => Some((rhs, *f)),
                    _ => None,
                };
                if let Some((operand, factor)) = candidate
                    && let Some((lo, hi, shift, negative)) = scale_thresholds(factor)
                {
                    // Use explicit i32 constants and non-deprecated builders.
                    let lo = b.ins().iconst(types::I32, lo);
                    let low = b.ins().icmp(IntCC::SignedLessThan, operand, lo);
                    b.ins().trapnz(low, TrapCode::INTEGER_OVERFLOW);
                    let hi = b.ins().iconst(types::I32, hi);
                    let high = b.ins().icmp(IntCC::SignedGreaterThan, operand, hi);
                    b.ins().trapnz(high, TrapCode::INTEGER_OVERFLOW);
                    let shift = b.ins().iconst(types::I32, shift);
                    let shifted = b.ins().ishl(operand, shift);
                    // Admission checks the final signed product. An intermediate
                    // checked negation or shift would reject valid MIN results.
                    return Ok(if negative {
                        b.ins().ineg(shifted)
                    } else {
                        shifted
                    });
                }
            }
            let (out, ov) = match op {
                b'+' => b.ins().sadd_overflow(lhs, rhs),
                b'-' => b.ins().ssub_overflow(lhs, rhs),
                b'*' => b.ins().smul_overflow(lhs, rhs),
                _ => return Err(error("invalid IR operator")),
            };
            b.ins().trapnz(ov, TrapCode::INTEGER_OVERFLOW);
            out
        }
    })
}
fn condition(
    b: &mut FunctionBuilder<'_>,
    c: &Cond,
    vars: &BTreeMap<String, Value>,
    yes: Block,
    no: Block,
) -> Result<()> {
    match c {
        Cond::Compare(cc, a, d) => {
            let x = expression(b, a, vars, false)?;
            let y = expression(b, d, vars, false)?;
            let v = b.ins().icmp(*cc, x, y);
            b.ins().brif(v, yes, &[], no, &[]);
        }
        Cond::And(a, d) => {
            let rhs = b.create_block();
            condition(b, a, vars, rhs, no)?;
            b.switch_to_block(rhs);
            b.seal_block(rhs);
            condition(b, d, vars, yes, no)?;
        }
        Cond::Or(a, d) => {
            let rhs = b.create_block();
            condition(b, a, vars, yes, rhs)?;
            b.switch_to_block(rhs);
            b.seal_block(rhs);
            condition(b, d, vars, yes, no)?;
        }
    }
    Ok(())
}
pub fn emit(source: &str, static_admission: bool) -> Result<Vec<u8>> {
    emit_profile(source, static_admission, false)
}

/// Separate experimental statically admitted profile. Runtime traps remain.
pub fn emit_scale(source: &str) -> Result<Vec<u8>> {
    emit_profile(source, true, true)
}

fn emit_profile(source: &str, static_admission: bool, optimize_scale: bool) -> Result<Vec<u8>> {
    if optimize_scale && !static_admission {
        return Err(error("strength reduction requires static admission"));
    }
    let p = Parser {
        tokens: tokenize(source)?,
        at: 0,
        names: BTreeSet::new(),
    }
    .parse()?;
    if static_admission {
        admission::admit(&p)?;
    }
    let mut flags = settings::builder();
    flags.set("is_pic", "true").map_err(|e| e.to_string())?;
    let isa = cranelift_native::builder()
        .map_err(|e| e.to_string())?
        .finish(settings::Flags::new(flags))
        .map_err(|e| e.to_string())?;
    let object =
        ObjectBuilder::new(isa, "atto_i32", default_libcall_names()).map_err(|e| e.to_string())?;
    let mut module = ObjectModule::new(object);
    let mut sig = module.make_signature();
    sig.params.push(AbiParam::new(types::I32));
    sig.returns.push(AbiParam::new(types::I32));
    let id = module
        .declare_function("atto_guest_main", Linkage::Export, &sig)
        .map_err(|e| e.to_string())?;
    let mut ctx = module.make_context();
    ctx.func.signature = sig;
    let mut fc = FunctionBuilderContext::new();
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut fc);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        b.seal_block(entry);
        let mut vars = BTreeMap::new();
        vars.insert(p.param, b.block_params(entry)[0]);
        for (n, e) in p.locals {
            let v = expression(&mut b, &e, &vars, optimize_scale)?;
            vars.insert(n, v);
        }
        if let Some((c, e)) = p.guard {
            let yes = b.create_block();
            let no = b.create_block();
            condition(&mut b, &c, &vars, yes, no)?;
            b.switch_to_block(yes);
            b.seal_block(yes);
            let v = expression(&mut b, &e, &vars, optimize_scale)?;
            b.ins().return_(&[v]);
            b.switch_to_block(no);
            b.seal_block(no);
        }
        let v = expression(&mut b, &p.tail, &vars, optimize_scale)?;
        b.ins().return_(&[v]);
        b.finalize(module.target_config());
    }
    module
        .define_function(id, &mut ctx)
        .map_err(|e| e.to_string())?;
    module.finish().emit().map_err(|e| e.to_string())
}

#[cfg(test)]
mod signed_scale_tests {
    use super::scale_thresholds;

    #[test]
    fn exact_negative_scale_guard() {
        let min = i64::from(i32::MIN);
        let max = i64::from(i32::MAX);
        for k in 0..=31 {
            let factor = -(1_i64 << k);
            let (lo, hi, shift, negative) = scale_thresholds(factor as i32).unwrap();
            assert!(negative);
            assert_eq!(shift, k);
            for x in (i64::from(i16::MIN)..=i64::from(i16::MAX)).chain(
                [min, max, lo - 1, lo, lo + 1, hi - 1, hi, hi + 1]
                    .into_iter()
                    .filter(|x| (min..=max).contains(x)),
            ) {
                let product = x * factor;
                let admitted = (lo..=hi).contains(&x);
                assert_eq!(admitted, (min..=max).contains(&product));
                if admitted {
                    let lowered = (x as i32).wrapping_shl(k as u32).wrapping_neg();
                    assert_eq!(i64::from(lowered), product);
                }
            }
        }
        for factor in [0, 1, -3, i32::MAX, i32::MIN + 1] {
            assert!(scale_thresholds(factor).is_none());
        }
        assert_eq!(
            scale_thresholds(-2),
            Some((-1073741823, 1073741824, 1, true))
        );
    }
}
