//! `double`, an IEEE 754 binary64 number. A value is kept as its 64 bits in
//! every place an `int` can be: locals, fields, array elements and messages.
//! Only the operations here read those bits as a number.
//!
//! An `int` operand next to a `double` converts to the nearest `double`. In a
//! comparison that could change the answer for a large `int`, so there only a
//! literal that converts exactly is admitted.
use super::*;

pub(super) const NO_INT: &str = "E_TYPE: type mismatch: a double does not become an int by itself; Integer.div_trunc(a, b) divides whole numbers";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DoubleOp {
    Add,
    Sub,
    Mul,
    Div,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}
impl DoubleOp {
    /// The operation of a source operator and whether it compares.
    fn parse(op: &str) -> Option<(Self, bool)> {
        Some(match op {
            "+" => (Self::Add, false),
            "-" => (Self::Sub, false),
            "*" => (Self::Mul, false),
            "/" => (Self::Div, false),
            "==" | "eq" => (Self::Eq, true),
            "!=" | "neq" => (Self::Ne, true),
            "<" => (Self::Lt, true),
            "<=" => (Self::Le, true),
            ">" => (Self::Gt, true),
            ">=" => (Self::Ge, true),
            _ => return None,
        })
    }
}

/// Whether the token at `at` starts a number with a fraction: digits, a point
/// and digits with nothing between them. After a point it is a tuple position,
/// so `pair.0.1` has no fraction in it. Returns where the number ends.
pub(super) fn fraction(bytes: &[u8], point: usize, previous: Option<&String>) -> Option<usize> {
    let digit = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_digit);
    if previous.is_some_and(|token| token == ".")
        || bytes.get(point) != Some(&b'.')
        || !digit(point + 1)
    {
        return None;
    }
    let digits = |mut at: usize| {
        while digit(at) || bytes.get(at) == Some(&b'_') {
            at += 1;
        }
        at
    };
    let mut at = digits(point + 1);
    if matches!(bytes.get(at), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(at + 1), Some(b'+' | b'-')));
        if digit(at + 1 + sign) {
            at = digits(at + 1 + sign);
        }
    }
    Some(at)
}
/// The bits of a literal that `fraction` found.
pub(super) fn literal(token: &str) -> Result<i64, String> {
    let digits = |part: &str| crate::frontend::integer_digits(part).map(|_| ());
    let (number, exponent) = token.split_once(['e', 'E']).unwrap_or((token, "0"));
    let (whole, rest) = number.split_once('.').expect("fraction");
    digits(whole)?;
    digits(rest)?;
    digits(exponent.trim_start_matches(['+', '-']))?;
    let value: f64 = token
        .replace('_', "")
        .parse()
        .map_err(|_| error("double literal"))?;
    if value.is_infinite() {
        return Err(error("E_LITERAL: the number is too large for a double"));
    }
    Ok(value.to_bits() as i64)
}

/// An `int` constant that a `double` holds exactly.
fn exact(value: &Value) -> bool {
    match value {
        Value::Int(value) => value.unsigned_abs() <= 1 << 53,
        Value::Unary(Unary::Negate, value) => exact(value),
        _ => false,
    }
}
/// Whether an operator works on `double`: one is on at least one side, or `/`
/// stands between two `int` values.
pub(super) fn applies(op: &str, lhs: Ty, rhs: Ty) -> bool {
    match (lhs, rhs) {
        (Ty::Int, Ty::Int) => op == "/",
        (Ty::Double, Ty::Int | Ty::Double) | (Ty::Int, Ty::Double) => true,
        _ => false,
    }
}
pub(super) fn negate(value: TypedValue) -> TypedValue {
    let value = Box::new(value.value);
    TypedValue::plain(Ty::Double, Value::Unary(Unary::NegateDouble, value))
}
pub(super) fn binary(op: &str, lhs: TypedValue, rhs: TypedValue) -> Result<TypedValue, String> {
    let Some((operation, compares)) = DoubleOp::parse(op) else {
        return Err(error(format!("E_TYPE: {op} is not defined for double")));
    };
    let operand = |side: TypedValue| {
        if side.ty == Ty::Double {
            return Ok(side.value);
        }
        if compares && !exact(&side.value) {
            return Err(error(
                "E_TYPE: an int and a double are compared only when the int is a literal; convert the int first, as in `1.0 * n`",
            ));
        }
        Ok(Value::Unary(Unary::ToDouble, Box::new(side.value)))
    };
    Ok(TypedValue::plain(
        if compares { Ty::Bool } else { Ty::Double },
        Value::Binary(
            Binary::Double(operation),
            Box::new(operand(lhs)?),
            Box::new(operand(rhs)?),
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_literal_has_digits_on_both_sides_of_the_point() {
        let number = |text: &str| fraction(text.as_bytes(), text.find('.').unwrap(), None);
        assert_eq!(number("1.5"), Some(3));
        assert_eq!(number("1.5e-3;"), Some(6));
        assert_eq!(number("1.5else"), Some(3));
        assert_eq!(number("1.size"), None);
        assert_eq!(number("1. 5"), None);
        assert_eq!(fraction(b"0.1", 1, Some(&".".into())), None);
        let value = |text: &str| literal(text).map(|bits| f64::from_bits(bits as u64));
        assert_eq!(value("1_000.25"), Ok(1000.25));
        assert_eq!(value("2.5E+2"), Ok(250.0));
        assert!(value("1_.5").is_err() && value("1.5_").is_err());
        assert!(value("1.0e999").is_err());
    }
}
