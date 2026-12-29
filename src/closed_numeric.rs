//! Closed, immutable numeric predicates and nonescaping checked Results.
//! Only literal binary64 expressions are folded. No general float ABI,
//! effectful calls, heap Results or unguarded unwraps are admitted here.
use super::closed_option::{adjacent_pair, identifier, signed_bound};
use super::{Expr, MAX_LOCALS, Parser, Program, Token, integer_digits, validate_ast_depth};
use Token::{Punct as P, Word as W};
use std::cmp::Ordering;
use std::collections::BTreeMap;

fn name(p: &mut Parser<'_>) -> Result<String, String> {
    let n = identifier(p)?;
    if matches!(
        n.as_str(),
        "float" | "bool" | "val" | "trap" | "is_err" | "is_ok"
    ) {
        return Err("reserved numeric binding".into());
    }
    Ok(n)
}

fn header(p: &mut Parser<'_>) -> Result<(), String> {
    p.expect(P(b')'))?;
    p.expect(P(b':'))?;
    p.expect(W("int"))?;
    p.expect(P(b'{'))
}

fn choose(c: Expr, y: Expr, n: Expr) -> Expr {
    Expr::Choose(Box::new(c), Box::new(y), Box::new(n))
}

fn cmp(op: u8, a: Expr, b: Expr) -> Expr {
    Expr::Compare(op, Box::new(a), Box::new(b))
}

// A single int helper with a literal left operand and one argument.
// The tag guards the payload instruction, including MIN / -1.
struct Helper {
    name: String,
    lhs: i64,
    op: u8,
}
fn helper(p: &mut Parser<'_>) -> Result<Helper, String> {
    let function = name(p)?;
    p.expect(P(b'('))?;
    p.expect(W("int"))?;
    let arg = name(p)?;
    header(p)?;
    p.expect(W("return"))?;
    let lhs = signed_bound(p)?;
    let P(op @ (b'+' | b'/')) = p.current else {
        return Err("expected checked operator".into());
    };
    p.next()?;
    if p.name()? != arg {
        return Err("unknown argument".into());
    }
    p.expect(P(b';'))?;
    p.expect(P(b'}'))?;
    p.expect(W("pub"))?;
    p.expect(W("fnc"))?;
    Ok(Helper {
        name: function,
        lhs,
        op,
    })
}

fn checked(h: Helper, arg: Expr) -> (Expr, Expr) {
    use Expr::Literal as I;
    if h.op == b'+' {
        let overflow = if h.lhs >= 0 {
            cmp(4, arg.clone(), I(i64::MAX - h.lhs))
        } else {
            cmp(2, arg.clone(), I(i64::MIN - h.lhs))
        };
        (overflow, Expr::Add(Box::new(I(h.lhs)), Box::new(arg)))
    } else {
        let zero = cmp(0, arg.clone(), I(0));
        let failed = if h.lhs == i64::MIN {
            choose(zero, I(1), cmp(0, arg.clone(), I(-1)))
        } else {
            zero
        };
        (failed, Expr::Div(Box::new(I(h.lhs)), Box::new(arg)))
    }
}

fn argument(p: &mut Parser<'_>) -> Result<Expr, String> {
    if let W(n) = p.current
        && p.parameters.first().is_some_and(|param| param == n)
    {
        p.next()?;
        return Ok(Expr::Param(0));
    }
    Ok(Expr::Literal(signed_bound(p)?))
}

fn trapped(p: &mut Parser<'_>, h: Option<Helper>) -> Result<Expr, String> {
    let binding = name(p)?;
    if p.parameters.contains(&binding) {
        return Err("duplicate local".into());
    }
    p.expect(P(b'='))?;
    if !p.take(W("trap"))? {
        p.expect(W("trap!"))?;
    }
    let call = p.name()?;
    p.expect(P(b'('))?;
    let arg = argument(p)?;
    p.expect(P(b')'))?;
    p.expect(P(b';'))?;
    let (failed, payload) = match h {
        Some(h) if h.name == call && !p.parameters.contains(&call) && call != binding => {
            checked(h, arg)
        }
        None if call == "Ok" => (Expr::Literal(0), arg),
        _ => return Err("unverified trap target".into()),
    };
    p.expect(W("return"))?;
    if p.name()? != binding {
        return Err("wrong Result".into());
    }
    p.expect(P(b'.'))?;
    let ok = p.take(W("is_ok"))?;
    if !ok {
        p.expect(W("is_err"))?;
    }
    p.expect(P(b'('))?;
    p.expect(P(b')'))?;
    p.expect(P(b'?'))?;
    let arm = |p: &mut Parser<'_>, success: bool| -> Result<Expr, String> {
        if success && matches!(p.current,W(n) if n==binding) {
            p.next()?;
            p.expect(P(b'.'))?;
            p.expect(W("unwrap"))?;
            p.expect(P(b'('))?;
            p.expect(P(b')'))?;
            return Ok(payload.clone());
        }
        argument(p)
    };
    let yes = arm(p, ok)?;
    p.expect(P(b':'))?;
    let no = arm(p, !ok)?;
    p.expect(P(b';'))?;
    Ok(if ok {
        choose(failed, no, yes)
    } else {
        choose(failed, yes, no)
    })
}

#[derive(Clone, Copy)]
enum Number {
    Int(i64),
    Float(f64),
}
type Env = BTreeMap<String, Number>;

fn number(p: &mut Parser<'_>, env: &Env) -> Result<Number, String> {
    if let W(n) = p.current {
        let value = *env.get(n).ok_or("unbound number")?;
        p.next()?;
        return Ok(value);
    }
    let minus = p.take(P(b'-'))?;
    let Token::Number(raw) = p.current else {
        return Err("expected number".into());
    };
    let whole = integer_digits(raw)?;
    let end = p.pos;
    p.next()?;
    let sign = if minus { "-" } else { "" };
    if p.current != P(b'.') {
        if minus
            && whole.parse::<u64>().ok() == Some(1u64 << 63)
            && !super::is_i64_min_magnitude(&whole)
        {
            return Err("padded minimum".into());
        }
        return Ok(Number::Int(
            format!("{sign}{whole}").parse().map_err(|_| "i64 range")?,
        ));
    }
    if p.pos != end + 1 {
        return Err("split decimal".into());
    }
    p.next()?;
    let Token::Number(frac) = p.current else {
        return Err("missing fractional part".into());
    };
    if p.pos != end + 1 + frac.len() {
        return Err("split fraction".into());
    }
    let f: f64 = format!("{sign}{whole}.{}", integer_digits(frac)?)
        .parse()
        .map_err(|_| "bad float")?;
    if !f.is_finite() {
        return Err("float literal overflow".into());
    }
    p.next()?;
    Ok(Number::Float(f))
}

// Compare the integer before examining any fractional remainder. Never
// round the integer to binary64, even at the two signed range boundaries.
fn mixed(n: i64, f: f64) -> Option<Ordering> {
    if f.is_nan() {
        return None;
    }
    if f >= 9223372036854775808.0 {
        return Some(Ordering::Less);
    }
    if f < -9223372036854775808.0 {
        return Some(Ordering::Greater);
    }
    match n.cmp(&(f as i64)) {
        Ordering::Equal => 0.0_f64.partial_cmp(&f.fract()),
        other => Some(other),
    }
}

fn predicate(p: &mut Parser<'_>, env: &Env) -> Result<bool, String> {
    if p.nodes >= super::MAX_NODES {
        return Err("numeric predicate budget".into());
    }
    p.nodes += 1;
    let a = number(p, env)?;
    let op = p.current;
    let inclusive = matches!(op, P(b'<' | b'>')) && p.input.as_bytes().get(p.pos) == Some(&b'=');
    p.next()?;
    if inclusive {
        p.expect(P(b'='))?;
    }
    let b = number(p, env)?;
    use Number::{Float, Int};
    let order = match (a, b) {
        (Int(x), Int(y)) => Some(x.cmp(&y)),
        (Float(x), Float(y)) => x.partial_cmp(&y),
        (Int(n), Float(f)) => mixed(n, f),
        (Float(f), Int(n)) => mixed(n, f).map(Ordering::reverse),
    };
    Ok(match op {
        W("eq") => order == Some(Ordering::Equal),
        W("neq") => order != Some(Ordering::Equal),
        P(b'<') => order.is_some_and(|o| o.is_lt() || inclusive && o.is_eq()),
        P(b'>') => order.is_some_and(|o| o.is_gt() || inclusive && o.is_eq()),
        _ => return Err("invalid numeric predicate".into()),
    })
}

fn comparisons(p: &mut Parser<'_>) -> Result<Expr, String> {
    let mut env = Env::new();
    loop {
        let float = p.take(W("float"))?;
        if !float {
            p.expect(W("int"))?;
        }
        let n = name(p)?;
        p.expect(P(b'='))?;
        let mut v = number(p, &env)?;
        if p.take(P(b'/'))? {
            let (Number::Float(a), Number::Float(b)) = (v, number(p, &env)?) else {
                return Err("float division required".into());
            };
            v = Number::Float(a / b);
        }
        if matches!(v, Number::Float(_)) != float
            || env.insert(n, v).is_some()
            || env.len() > MAX_LOCALS
        {
            return Err("invalid numeric binding".into());
        }
        p.expect(P(b';'))?;
        if !p.take(W("val"))? {
            break;
        }
    }
    if !env.values().any(|v| matches!(v, Number::Float(_))) {
        return Err("expected float".into());
    }
    let mut arms = Vec::new();
    while p.take(W("if"))? {
        let mut term = predicate(p, &env)?;
        let mut disjunction = false;
        while let P(op @ (b'&' | b'|')) = p.current {
            adjacent_pair(p, op, op)?;
            let next = predicate(p, &env)?;
            if op == b'|' {
                disjunction |= term;
                term = next;
            } else {
                term &= next;
            }
        }
        p.expect(W("then"))?;
        p.expect(W("return"))?;
        arms.push((disjunction || term, signed_bound(p)?));
        if arms.len() > MAX_LOCALS {
            return Err("too many predicates".into());
        }
        p.expect(P(b';'))?;
        p.expect(W("fi"))?;
    }
    p.expect(W("return"))?;
    let mut result = Expr::Literal(signed_bound(p)?);
    p.expect(P(b';'))?;
    for (test, value) in arms.into_iter().rev() {
        result = choose(Expr::Literal(i64::from(test)), Expr::Literal(value), result);
    }
    Ok(result)
}

pub(super) fn parse(text: &str) -> Result<Program, String> {
    let mut p = Parser::new(text)?;
    p.closed_option_profile = true;
    p.expect(W("pub"))?;
    p.expect(W("fnc"))?;
    let h = if p.current == W("main") {
        None
    } else {
        Some(helper(&mut p)?)
    };
    p.expect(W("main"))?;
    p.expect(P(b'('))?;
    if p.take(W("int"))? {
        let arg = name(&mut p)?;
        p.parameters.push(arg);
    }
    header(&mut p)?;
    p.expect(W("val"))?;
    let result =
        if h.is_none() && p.parameters.is_empty() && matches!(p.current, W("int" | "float")) {
            comparisons(&mut p)?
        } else {
            trapped(&mut p, h)?
        };
    p.expect(P(b'}'))?;
    p.expect(Token::End)?;
    validate_ast_depth(&result)?;
    Ok(Program {
        parameters: p.parameters,
        locals: vec![],
        result,
        trace_steps: vec![],
    })
}
