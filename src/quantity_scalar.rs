//! Bounded rational-scale quantity admission on the existing stage-0 lexer and native Expr IR.
//! Dimensions are erased only after the entire closed expression is type checked.
use super::{
    Expr, LoopStep, MAX_DEPTH, Parser, Program, Token, integer_digits, validate_ast_depth,
};
type Dim = [i16; 8];
type GuardFacts = (Expr, Vec<(String, Binding)>, Vec<(String, Binding)>);
type LoopPlan = (Expr, Vec<LoopStep>, Vec<(String, Binding)>);
const SCALAR: Dim = [0; 8];
use super::{QuantityScale as Scale, ScaleUInt};
#[derive(Clone, Copy)]
struct Range {
    lo: i64,
    hi: i64,
    holes: u8,
}
impl Range {
    const FULL: Self = Self {
        lo: i64::MIN,
        hi: i64::MAX,
        holes: 0,
    };
    fn exact(v: i64) -> Self {
        Self {
            lo: v,
            hi: v,
            holes: 0,
        }
    }
    fn contained(self, lo: i64, hi: i64) -> bool {
        self.lo >= lo && self.hi <= hi
    }
    fn bit(n: i64) -> u8 {
        match n {
            0 => 1,
            -1 => 2,
            _ => 0,
        }
    }
    fn has(self, n: i64) -> bool {
        self.lo <= n && n <= self.hi && self.holes & Self::bit(n) == 0
    }
    fn normalize(mut self) -> Option<Self> {
        while self.lo <= self.hi && self.holes & Self::bit(self.lo) != 0 {
            self.lo += 1;
        }
        while self.lo <= self.hi && self.holes & Self::bit(self.hi) != 0 {
            self.hi -= 1;
        }
        if self.lo > self.hi { None } else { Some(self) }
    }
    fn restrict(self, op: u8, n: i64) -> Self {
        let mut r = self;
        match op {
            0 => {
                r.lo = r.lo.max(n);
                r.hi = r.hi.min(n);
            }
            1 => {
                if !r.has(n) {
                    return r;
                }
                if r.lo == r.hi {
                    return self;
                }
                if r.lo == n {
                    r.lo += 1;
                } else if r.hi == n {
                    r.hi -= 1;
                } else {
                    r.holes |= Self::bit(n);
                }
            }
            2 => {
                let Some(v) = n.checked_sub(1) else {
                    return self;
                };
                r.hi = r.hi.min(v);
            }
            3 => r.hi = r.hi.min(n),
            4 => {
                let Some(v) = n.checked_add(1) else {
                    return self;
                };
                r.lo = r.lo.max(v);
            }
            5 => r.lo = r.lo.max(n),
            _ => return self,
        }
        r.normalize().unwrap_or(self)
    }
    fn join(self, r: Self) -> Self {
        let holes = (if !self.has(0) && !r.has(0) { 1 } else { 0 })
            | (if !self.has(-1) && !r.has(-1) { 2 } else { 0 });
        Self {
            lo: self.lo.min(r.lo),
            hi: self.hi.max(r.hi),
            holes,
        }
    }
    fn bounds(lo: i128, hi: i128) -> Self {
        let lo = lo.max(i64::MIN as i128);
        let hi = hi.min(i64::MAX as i128);
        if lo > hi {
            Self::FULL
        } else {
            Self {
                lo: lo as i64,
                hi: hi as i64,
                holes: 0,
            }
        }
    }
    fn neg(self) -> Self {
        Self::bounds(-(self.hi as i128), -(self.lo as i128))
    }
    fn proves(self, rhs: Self, op: u8) -> bool {
        let (a, b, c, d) = (
            self.lo as i128,
            self.hi as i128,
            rhs.lo as i128,
            rhs.hi as i128,
        );
        let fits = |lo: i128, hi: i128| lo >= i64::MIN as i128 && hi <= i64::MAX as i128;
        match op {
            b'+' => fits(a + c, b + d),
            b'-' => fits(a - d, b - c),
            b'*' => {
                let v = [a * c, a * d, b * c, b * d];
                fits(*v.iter().min().unwrap(), *v.iter().max().unwrap())
            }
            b'/' => !rhs.has(0) && !(self.has(i64::MIN) && rhs.has(-1)),
            _ => false,
        }
    }
    fn binary(self, rhs: Self, op: u8) -> Self {
        let (a, b, c, d) = (
            self.lo as i128,
            self.hi as i128,
            rhs.lo as i128,
            rhs.hi as i128,
        );
        match op {
            b'+' => Self::bounds(a + c, b + d),
            b'-' => Self::bounds(a - d, b - c),
            b'*' => {
                let v = [a * c, a * d, b * c, b * d];
                Self::bounds(*v.iter().min().unwrap(), *v.iter().max().unwrap())
            }
            b'/' if c > 0 || d < 0 => {
                let v = [a / c, a / d, b / c, b / d];
                Self::bounds(*v.iter().min().unwrap(), *v.iter().max().unwrap())
            }
            _ => Self::FULL,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Width {
    Literal,
    I32,
    I64,
}
const I32_LO: i64 = i32::MIN as i64;
const I32_HI: i64 = i32::MAX as i64;
impl Range {
    fn intersect(self, other: Self) -> Self {
        let lo = self.lo.max(other.lo);
        let hi = self.hi.min(other.hi);
        // Disjoint checked cast has no normal successor. Retain target
        // bounds, never claim an impossible pre-cast value survived.
        if lo > hi {
            other
        } else {
            Self {
                lo,
                hi,
                holes: self.holes | other.holes,
            }
        }
    }
}
struct Typed {
    expr: Expr,
    dim: Dim,
    scale: Scale,
    range: Range,
    width: Width,
}
#[derive(Clone, Copy)]
struct Binding {
    dim: Dim,
    scale: Scale,
    range: Range,
    slot: usize,
    width: Width,
}
#[derive(Clone, Copy)]
struct Refinement {
    dim: Dim,
    scale: Scale,
    lo: i64,
    hi: i64,
    holes: u8,
    width: Width,
}
#[derive(Clone)]
struct Contract {
    op: u8,
    parameter: Option<usize>,
    bound: Option<i64>,
}
#[derive(Clone)]
struct Helper {
    params: Vec<Refinement>,
    result: Refinement,
    locals: Vec<Expr>,
    body: Expr,
}
fn remap(expr: &Expr, slots: &[usize]) -> Result<Expr, String> {
    let one = |e: &Expr| remap(e, slots).map(Box::new);
    Ok(match expr {
        Expr::Literal(n) => Expr::Literal(*n),
        Expr::Local(i) => Expr::Local(
            *slots
                .get(*i)
                .ok_or("E_UNIT_CALL: invalid local reference")?,
        ),
        Expr::Neg(x) => Expr::Neg(one(x)?),
        Expr::Add(a, b) => Expr::Add(one(a)?, one(b)?),
        Expr::Sub(a, b) => Expr::Sub(one(a)?, one(b)?),
        Expr::Mul(a, b) => Expr::Mul(one(a)?, one(b)?),
        Expr::Div(a, b) => Expr::Div(one(a)?, one(b)?),
        Expr::NamedRem(a, b) => Expr::NamedRem(one(a)?, one(b)?),
        Expr::NamedMod(a, b) => Expr::NamedMod(one(a)?, one(b)?),
        Expr::Compare(op, a, b) => Expr::Compare(*op, one(a)?, one(b)?),
        Expr::Choose(c, y, n) => Expr::Choose(one(c)?, one(y)?, one(n)?),
        // Only call-site arguments refer to the outer helper's slots.
        Expr::ScalarLoop(args, w, c, steps, tail, body) => Expr::ScalarLoop(
            args.iter()
                .map(|a| remap(a, slots))
                .collect::<Result<Vec<_>, _>>()?,
            w.clone(),
            c.clone(),
            steps.clone(),
            tail.clone(),
            body.clone(),
        ),
        Expr::ScopedCall(args, locals, body) => Expr::ScopedCall(
            args.iter()
                .map(|a| remap(a, slots))
                .collect::<Result<Vec<_>, _>>()?,
            locals.clone(),
            body.clone(),
        ),
        Expr::I32Checked(x) => Expr::I32Checked(one(x)?),
        Expr::RefinementCast(x, l, h) => Expr::RefinementCast(one(x)?, *l, *h),
        _ => return Err("E_UNIT_CALL: unsupported helper expression".into()),
    })
}
type Cursor<'a> = (usize, Token<'a>, bool);
type MutableTypes = Vec<(String, Refinement)>;
type Tail<'a> = std::rc::Rc<BranchTail<'a>>;
struct BranchTail<'a> {
    resume: Cursor<'a>,
    scope: Vec<String>,
    mutable: MutableTypes,
    outer: Option<Tail<'a>>,
    end: std::cell::Cell<Option<Cursor<'a>>>,
}
struct Quantities<'a> {
    p: Parser<'a>,
    dimensions: Vec<String>,
    dimension_vectors: Vec<Dim>,
    base_dimensions: usize,
    units: Vec<(String, usize, Scale)>,
    refinements: Vec<(String, Refinement)>,
    bindings: Vec<(String, Binding)>,
    strict: bool,
    plain_helpers: bool,
    guarded: bool,
    return_proof: (Vec<Contract>, Vec<Refinement>),
    locals: Vec<Expr>,
    helpers: Vec<(String, Helper)>,
    arrays: Vec<(String, Vec<String>)>,
}
impl<'a> Quantities<'a> {
    fn declaration_name(&mut self) -> Result<String, String> {
        let name = self.p.name()?;
        if self.dimensions.contains(&name)
            || self.units.iter().any(|(n, _, _)| n == &name)
            || self.refinements.iter().any(|(n, _)| n == &name)
        {
            return Err("E_UNIT_DUPLICATE: duplicate nominal name".into());
        }
        if !name.as_bytes().first().is_some_and(u8::is_ascii_uppercase) {
            return Err("E_UNIT_NAME: invalid nominal name".into());
        }
        Ok(name)
    }
    fn factor(&mut self) -> Result<i64, String> {
        if let Token::Number(n) = self.p.current {
            let v = integer_digits(n)?
                .parse::<i64>()
                .map_err(|_| "E_UNIT_SCALE: invalid factor")?;
            if v > 0 {
                self.p.next()?;
                return Ok(v);
            }
        }
        Err("E_UNIT_SCALE: expected positive i64 factor".into())
    }
    fn read_declared_dimension(&mut self) -> Result<Dim, String> {
        let name = self.p.name()?;
        let index = self
            .dimensions
            .iter()
            .position(|n| n == &name)
            .ok_or("E_UNIT_NAME: unknown or forward dimension")?;
        Ok(self.dimension_vectors[index])
    }
    fn declarations(&mut self) -> Result<(), String> {
        while self.p.take(Token::Word("define"))? {
            if self.units.len() + self.dimensions.len() >= 128 {
                return Err("E_UNIT_LIMIT: declarations".into());
            }
            let dimension = self.p.take(Token::Word("dimension"))?;
            if !dimension {
                self.p.expect(Token::Word("unit"))?;
            }
            let name = self.declaration_name()?;
            if dimension {
                let mut vector = SCALAR;
                if self.p.take(Token::Punct(b'='))? {
                    if self.strict {
                        return Err("E_VERIFY_UNSUPPORTED: compound dimension pilot is not strict-profile admitted".into());
                    }
                    vector = self.read_declared_dimension()?;
                    let mut factors = 1;
                    loop {
                        let divide = if self.p.take(Token::Punct(b'/'))? {
                            true
                        } else if self.p.take(Token::Punct(b'*'))? {
                            false
                        } else {
                            break;
                        };
                        factors += 1;
                        if factors > 128 {
                            return Err(
                                "E_UNIT_LIMIT: compound dimension factor budget exceeded".into()
                            );
                        }
                        let rhs = self.read_declared_dimension()?;
                        for (i, d) in vector.iter_mut().enumerate() {
                            *d += if divide { -rhs[i] } else { rhs[i] };
                            if !(-64..=64).contains(d) {
                                return Err("E_UNIT_LIMIT: exponent".into());
                            }
                        }
                    }
                    if vector == SCALAR || self.dimension_vectors.contains(&vector) {
                        return Err("E_UNIT_DIMENSION: equal or empty vectors require explicit nominal kind admission".into());
                    }
                } else {
                    if self.base_dimensions == vector.len() {
                        return Err("E_UNIT_LIMIT: dimensions".into());
                    }
                    vector[self.base_dimensions] = 1;
                    self.base_dimensions += 1;
                }
                self.dimensions.push(name);
                self.dimension_vectors.push(vector);
            } else {
                self.p.expect(Token::Punct(b':'))?;
                let target = self.p.name()?;
                let index = self
                    .dimensions
                    .iter()
                    .position(|n| n == &target)
                    .ok_or("E_UNIT_NAME: unknown dimension")?;
                let scale = if self.p.take(Token::Punct(b'='))? {
                    let (base, factor) = if matches!(self.p.current, Token::Number(_)) {
                        let n = self.factor()?;
                        self.p.expect(Token::Punct(b'*'))?;
                        (
                            self.p.name()?,
                            Scale(ScaleUInt::from_u64(n as u64), ScaleUInt::ONE),
                        )
                    } else {
                        let base = self.p.name()?;
                        let factor = if self.p.take(Token::Punct(b'*'))? {
                            Scale(ScaleUInt::from_u64(self.factor()? as u64), ScaleUInt::ONE)
                        } else if self.p.take(Token::Punct(b'/'))? {
                            Scale(ScaleUInt::ONE, ScaleUInt::from_u64(self.factor()? as u64))
                        } else {
                            Scale::ONE
                        };
                        (base, factor)
                    };
                    let (_, base_dim, scale) = self
                        .units
                        .iter()
                        .find(|(n, _, _)| n == &base)
                        .ok_or("E_UNIT_NAME: unknown alias")?;
                    if *base_dim != index {
                        return Err("E_UNIT_DIMENSION: incompatible alias".into());
                    }
                    scale.mul(factor)?
                } else {
                    if self.units.iter().any(|(_, i, _)| *i == index) {
                        return Err("E_UNIT_DUPLICATE: duplicate base unit".into());
                    }
                    Scale::ONE
                };
                self.units.push((name, index, scale));
            }
            self.p.expect(Token::Punct(b';'))?;
        }
        Ok(())
    }
    fn signed_bound(&mut self) -> Result<i64, String> {
        let neg = self.p.take(Token::Punct(b'-'))?;
        let Token::Number(n) = self.p.current else {
            return Err("E_REFINEMENT_BOUND: expected literal".into());
        };
        let n = integer_digits(n)?;
        self.p.next()?;
        let signed = if neg { format!("-{n}") } else { n };
        signed
            .parse::<i64>()
            .map_err(|_| "E_REFINEMENT_BOUND: out of range".into())
    }
    fn refinement_declarations(&mut self) -> Result<(), String> {
        while self.p.take(Token::Word("type"))? {
            if self.refinements.len() == 32 {
                return Err("E_REFINEMENT_LIMIT".into());
            }
            if matches!(self.p.current, Token::Word("int" | "i64" | "i32")) {
                return Err("E_REFINEMENT_DUPLICATE: reserved carrier".into());
            }
            let name = self.declaration_name()?;
            self.p.expect(Token::Punct(b'='))?;
            let width = if self.p.take(Token::Word("i32"))? {
                Width::I32
            } else {
                if !self.p.take(Token::Word("int"))? {
                    self.p.expect(Token::Word("i64"))?;
                }
                Width::I64
            };
            self.p.expect(Token::Word("where"))?;
            let (mut lo, mut hi) = if width == Width::I32 {
                (I32_LO, I32_HI)
            } else {
                (i64::MIN, i64::MAX)
            };
            let mut count = 0;
            let mut has_units = false;
            loop {
                if self.p.take(Token::Word("units"))? {
                    has_units = true;
                    break;
                }
                self.p.expect(Token::Word("self"))?;
                if self.p.take(Token::Word("eq"))? {
                    let n = self.signed_bound()?;
                    lo = lo.max(n);
                    hi = hi.min(n);
                    count += 1;
                    if count > 16 || lo > hi {
                        return Err("E_REFINEMENT_EMPTY: empty interval".into());
                    }
                    if !self.p.take(Token::Word("and"))? {
                        break;
                    }
                    continue;
                }
                let end = self.p.pos;
                let lower = if self.p.take(Token::Punct(b'>'))? {
                    true
                } else {
                    self.p.expect(Token::Punct(b'<'))?;
                    false
                };
                let inclusive = self.p.pos == end + 1 && self.p.take(Token::Punct(b'='))?;
                let bound = self.signed_bound()?;
                if lower {
                    let n = if inclusive {
                        bound
                    } else {
                        bound.checked_add(1).ok_or("E_REFINEMENT_EMPTY: empty")?
                    };
                    lo = lo.max(n);
                } else {
                    let n = if inclusive {
                        bound
                    } else {
                        bound.checked_sub(1).ok_or("E_REFINEMENT_EMPTY: empty")?
                    };
                    hi = hi.min(n);
                }
                count += 1;
                if count > 16 || lo > hi {
                    return Err("E_REFINEMENT_EMPTY: empty or excessive predicates".into());
                }
                if !self.p.take(Token::Word("and"))? {
                    break;
                }
                if self.p.take(Token::Word("units"))? {
                    has_units = true;
                    break;
                }
            }
            let (mut dim, mut scale) = (SCALAR, Scale::ONE);
            if has_units {
                self.p.expect(Token::Word("in"))?;
                let name = self.p.name()?;
                let (_, i, s) = self
                    .units
                    .iter()
                    .find(|(n, _, _)| n == &name)
                    .ok_or("E_UNIT_NAME: unknown refinement unit")?;
                dim = self.dimension_vectors[*i];
                scale = *s;
            }
            self.p.expect(Token::Punct(b';'))?;
            self.refinements.push((
                name,
                Refinement {
                    dim,
                    scale,
                    lo,
                    hi,
                    holes: 0,
                    width,
                },
            ));
        }
        Ok(())
    }
    fn attach(&mut self, value: &mut Typed) -> Result<(), String> {
        if value.dim != SCALAR || value.scale != Scale::ONE {
            return Err("E_UNIT_ATTACHMENT: already dimensioned".into());
        }
        let name = self.p.name()?;
        let (_, index, scale) = self
            .units
            .iter()
            .find(|(n, _, _)| n == &name)
            .ok_or("E_UNIT_NAME: unknown or unsupported unit")?;
        value.dim = self.dimension_vectors[*index];
        value.scale = *scale;
        Ok(())
    }
    fn scalar(value: &Typed) -> Result<(), String> {
        if value.dim != SCALAR || value.scale != Scale::ONE {
            return Err("E_UNIT_ERASURE: scalar cast or return would erase units".into());
        }
        Ok(())
    }
    fn checked_refinement(&mut self, value: Typed, target: Refinement) -> Result<Typed, String> {
        if value.dim != target.dim {
            return Err("E_UNIT_DIMENSION: refinement dimension mismatch".into());
        }
        if value.scale != target.scale {
            return Err("E_UNIT_SCALE: refinement scale mismatch".into());
        }
        if self.strict && !value.range.contained(target.lo, target.hi) {
            return Err("E_VERIFY_UNPROVEN: refinement cast may fail".into());
        }
        let expr = self.p.node(Expr::RefinementCast(
            Box::new(value.expr),
            target.lo,
            target.hi,
        ))?;
        Ok(Typed {
            expr,
            dim: value.dim,
            scale: value.scale,
            range: value.range.intersect(Range {
                lo: target.lo,
                hi: target.hi,
                holes: 0,
            }),
            width: target.width,
        })
    }
    fn target(&mut self, value: Typed, cast: bool) -> Result<Typed, String> {
        let mut value = value;
        if cast && matches!(self.p.current, Token::Word("int" | "i64")) {
            self.p.checked_i64_cast_target()?;
            Self::scalar(&value)?;
            value.width = Width::I64;
        } else if cast {
            let target = self
                .refinements
                .iter()
                .find(|(n, _)| matches!(self.p.current,Token::Word(s) if s==n))
                .map(|(_, r)| *r);
            if let Some(r) = target {
                self.p.next()?;
                return self.checked_refinement(value, r);
            }
            self.attach(&mut value)?;
        } else {
            self.attach(&mut value)?;
        }
        Ok(value)
    }
    fn postfix(
        &mut self,
        mut value: Typed,
        mut compact: bool,
        mut conversion: bool,
    ) -> Result<Typed, String> {
        loop {
            let cast = self.p.current == Token::Punct(b':')
                && self.p.input.as_bytes().get(self.p.pos) == Some(&b':');
            if cast {
                self.p.expect(Token::Punct(b':'))?;
                self.p.expect(Token::Punct(b':'))?;
            } else if self.p.take(Token::Punct(b'.'))? {
                if self.p.take(Token::Word("to_unit"))? {
                    if !conversion {
                        return Err("E_UNIT_PROFILE: conversion requires quantity literal".into());
                    }
                    self.p.expect(Token::Punct(b'<'))?;
                    let name = self.p.name()?;
                    self.p.expect(Token::Punct(b'>'))?;
                    self.p.expect(Token::Punct(b'('))?;
                    self.p.expect(Token::Punct(b')'))?;
                    let (_, index, scale) = self
                        .units
                        .iter()
                        .find(|(n, _, _)| n == &name)
                        .ok_or("E_UNIT_NAME: unknown conversion target")?;
                    let dim = self.dimension_vectors[*index];
                    if value.dim != dim {
                        return Err("E_UNIT_DIMENSION: conversion dimensions differ".into());
                    }
                    let Expr::Literal(n) = value.expr else {
                        return Err("E_UNIT_PROFILE: conversion requires literal".into());
                    };
                    let converted = value.scale.convert(n, *scale)?;
                    value.expr = Expr::Literal(converted);
                    value.scale = *scale;
                    value.range = Range::exact(converted);
                    conversion = false;
                    compact = false;
                    continue;
                }
            } else if !(compact && self.p.current == Token::Punct(b'<')) {
                break;
            }
            self.p.expect(Token::Punct(b'<'))?;
            value = self.target(value, cast)?;
            self.p.expect(Token::Punct(b'>'))?;
            compact = false;
        }
        Ok(value)
    }
    fn atom(&mut self, depth: usize) -> Result<Typed, String> {
        if depth > MAX_DEPTH {
            return Err("expression depth budget exceeded".into());
        }
        if self.p.take(Token::Punct(b'<'))? {
            let target = self
                .refinements
                .iter()
                .find(|(n, _)| matches!(self.p.current,Token::Word(s) if s==n))
                .map(|(_, r)| *r);
            if let Some(r) = target {
                self.p.next()?;
                self.p.expect(Token::Punct(b'>'))?;
                let value = self.atom(depth + 1)?;
                return self.checked_refinement(value, r);
            }
            self.p.checked_i64_cast_target()?;
            self.p.expect(Token::Punct(b'>'))?;
            let mut value = self.atom(depth + 1)?;
            Self::scalar(&value)?;
            value.width = Width::I64;
            return Ok(value);
        }
        if self.p.take(Token::Punct(b'+'))? {
            return self.atom(depth + 1);
        }
        if self.p.take(Token::Punct(b'-'))? {
            if let Token::Number(n) = self.p.current
                && integer_digits(n)? == "9223372036854775808"
            {
                let end = self.p.pos;
                self.p.next()?;
                let compact = self.p.pos == end + 1;
                let expr = self.p.node(Expr::Literal(i64::MIN))?;
                return self.postfix(
                    Typed {
                        expr,
                        dim: SCALAR,
                        scale: Scale::ONE,
                        range: Range::exact(i64::MIN),
                        width: Width::Literal,
                    },
                    compact,
                    true,
                );
            }
            let value = self.atom(depth + 1)?;
            if self.strict && value.range.lo == i64::MIN {
                return Err("E_VERIFY_UNPROVEN: signed negation may overflow".into());
            }
            let range = value.range.neg();
            let expr = self.p.node(Expr::Neg(Box::new(value.expr)))?;
            let (expr, range) = self.checked_width(expr, range, value.width)?;
            return Ok(Typed {
                expr,
                dim: value.dim,
                scale: value.scale,
                range,
                width: value.width,
            });
        }
        if self.p.take(Token::Punct(b'('))? {
            let value = self.expr(0, depth + 1)?;
            self.p.expect(Token::Punct(b')'))?;
            return self.postfix(value, false, false);
        }
        if let Token::Number(n) = self.p.current {
            let v = integer_digits(n)?
                .parse::<i64>()
                .map_err(|_| "i64 literal out of range")?;
            let end = self.p.pos;
            self.p.next()?;
            let compact = self.p.pos == end + 1;
            let expr = self.p.node(Expr::Literal(v))?;
            return self.postfix(
                Typed {
                    expr,
                    dim: SCALAR,
                    scale: Scale::ONE,
                    range: Range::exact(v),
                    width: Width::Literal,
                },
                compact,
                true,
            );
        }
        // Named signed-integer intrinsics are also accepted inside the
        // bounded private-helper grammar. Keep this on the same typed Expr IR
        // as the main frontend so helper argument remapping cannot erase it.
        if self.p.current == Token::Word("Integer") && self.p.next_significant_is(b'.') {
            self.p.next()?;
            self.p.expect(Token::Punct(b'.'))?;
            let operation = self.p.name()?;
            if !matches!(operation.as_str(), "rem" | "mod" | "div_trunc") {
                return Err(format!(
                    "unsupported Integer operation in plain helper: {operation}"
                ));
            }
            self.p.expect(Token::Punct(b'('))?;
            let lhs = self.expr(0, depth + 1)?;
            self.p.expect(Token::Punct(b','))?;
            let rhs = self.expr(0, depth + 1)?;
            self.p.expect(Token::Punct(b')'))?;
            Self::scalar(&lhs)?;
            Self::scalar(&rhs)?;
            let width = if operation == "div_trunc" {
                Self::one_integer_type(&lhs, &rhs)?
            } else {
                Width::I64
            };
            if self.strict && rhs.range.has(0) {
                return Err("E_VERIFY_UNPROVEN: named integer divisor may be zero".into());
            }
            if self.strict && operation == "div_trunc" && !lhs.range.proves(rhs.range, b'/') {
                return Err("E_VERIFY_UNPROVEN: named integer division may overflow".into());
            }
            let range = match operation.as_str() {
                "mod" => Range {
                    lo: 0,
                    hi: i64::MAX,
                    holes: 0,
                },
                "div_trunc" => lhs.range.binary(rhs.range, b'/'),
                _ => Range::FULL,
            };
            let left = Box::new(lhs.expr);
            let right = Box::new(rhs.expr);
            let expr = self.p.node(match operation.as_str() {
                "rem" => Expr::NamedRem(left, right),
                "mod" => Expr::NamedMod(left, right),
                _ => Expr::Div(left, right),
            })?;
            let (expr, range) = self.checked_width(expr, range, width)?;
            return self.postfix(
                Typed {
                    expr,
                    dim: SCALAR,
                    scale: Scale::ONE,
                    range,
                    width,
                },
                false,
                false,
            );
        }
        if let Token::Word(name) = self.p.current
            && let Some((_, b)) = self.bindings.iter().find(|(n, _)| n == name)
        {
            let b = *b;
            self.p.next()?;
            if let Some((_, names)) = self.arrays.iter().find(|(n, _)| n == name).cloned() {
                if !self.p.take(Token::Punct(b'['))? {
                    return Err(
                        "E_VERIFY_UNSUPPORTED: array cannot escape or be used as scalar".into(),
                    );
                }
                let index = self.expr(0, depth + 1)?;
                self.p.expect(Token::Punct(b']'))?;
                Self::scalar(&index)?;
                let (lo, hi) = (index.range.lo, index.range.hi);
                if lo < 0 || hi >= names.len() as i64 {
                    return Err("E_VERIFY_UNPROVEN: index not proved within receiver bounds".into());
                }
                if !matches!(index.expr, Expr::Local(_) | Expr::Literal(_)) {
                    return Err(
                        "E_VERIFY_UNSUPPORTED: fixed index requires local or literal".into(),
                    );
                }
                let read = |k: i64| {
                    self.bindings
                        .iter()
                        .find(|(n, _)| n == &names[k as usize])
                        .map(|(_, b)| *b)
                        .ok_or("E_VERIFY_UNSUPPORTED: array cell outside scope")
                };
                let last = read(hi)?;
                let mut value = Expr::Local(last.slot);
                let mut range = last.range;
                for k in (lo..hi).rev() {
                    let cell = read(k)?;
                    range = range.join(cell.range);
                    value = Expr::Choose(
                        Box::new(Expr::Compare(
                            0,
                            Box::new(index.expr.clone()),
                            Box::new(Expr::Literal(k)),
                        )),
                        Box::new(Expr::Local(cell.slot)),
                        Box::new(value),
                    );
                }
                validate_ast_depth(&value)?;
                return self.postfix(
                    Typed {
                        expr: value,
                        dim: SCALAR,
                        scale: Scale::ONE,
                        range,
                        width: Width::I64,
                    },
                    false,
                    false,
                );
            }
            let expr = self.p.node(Expr::Local(b.slot))?;
            return self.postfix(
                Typed {
                    expr,
                    dim: b.dim,
                    scale: b.scale,
                    range: b.range,
                    width: b.width,
                },
                false,
                false,
            );
        }
        if let Token::Word(name) = self.p.current
            && let Some((_, helper)) = self.helpers.iter().find(|(n, _)| n == name)
        {
            let helper = helper.clone();
            self.p.next()?;
            return self.call(helper, depth + 1);
        }
        if let Token::Word(_) = self.p.current
            && self
                .p
                .input
                .as_bytes()
                .get(self.p.pos..)
                .is_some_and(|tail| {
                    tail.iter().copied().find(|c| !c.is_ascii_whitespace()) == Some(b'(')
                })
        {
            return Err("E_REFINEMENT_CALL: unknown or recursive helper".into());
        }
        Err(
            "E_UNIT_PROFILE: expected quantity expression, binding or earlier private helper"
                .into(),
        )
    }
    /// `Integer.div_trunc` takes two values of one integer type and gives that
    /// type (atto-spec #1289). A literal takes the type of the other operand.
    fn one_integer_type(lhs: &Typed, rhs: &Typed) -> Result<Width, String> {
        let narrow = |literal: &Typed| {
            if literal.range.contained(I32_LO, I32_HI) {
                Ok(Width::I32)
            } else {
                Err("E_I32_RANGE: literal operand out of range".to_owned())
            }
        };
        match (lhs.width, rhs.width) {
            (Width::I32, Width::I32) => Ok(Width::I32),
            (Width::I32, Width::Literal) => narrow(rhs),
            (Width::Literal, Width::I32) => narrow(lhs),
            (Width::I32, Width::I64) | (Width::I64, Width::I32) => Err(
                "E_TYPE: Integer.div_trunc requires two values of one integer type, found i32 and int"
                    .into(),
            ),
            _ => Ok(Width::I64),
        }
    }
    fn checked_width(
        &mut self,
        expr: Expr,
        range: Range,
        width: Width,
    ) -> Result<(Expr, Range), String> {
        if width != Width::I32 {
            return Ok((expr, range));
        }
        if self.strict && !range.contained(I32_LO, I32_HI) {
            return Err("E_VERIFY_UNPROVEN: i32 arithmetic may overflow".into());
        }
        Ok((
            self.p.node(Expr::I32Checked(Box::new(expr)))?,
            range.intersect(Range {
                lo: I32_LO,
                hi: I32_HI,
                holes: 0,
            }),
        ))
    }
    fn push_local(&mut self, expr: Expr) -> Result<usize, String> {
        if self.locals.len() >= 64 {
            return Err("E_UNIT_LIMIT: runtime locals".into());
        }
        validate_ast_depth(&expr)?;
        let slot = self.locals.len();
        self.locals.push(expr);
        Ok(slot)
    }
    fn materialize(&mut self, mut value: Typed) -> Result<Typed, String> {
        let slot = self.push_local(value.expr)?;
        value.expr = self.p.node(Expr::Local(slot))?;
        Ok(value)
    }
    fn boundary(want: Refinement, value: &Typed, code: &str) -> Result<(), String> {
        if want.dim != value.dim {
            return Err("E_UNIT_DIMENSION: incompatible boundary".into());
        }
        if want.scale != value.scale {
            return Err("E_UNIT_SCALE: incompatible boundary".into());
        }
        if !value.range.contained(want.lo, want.hi)
            || (want.holes & 1 != 0 && value.range.has(0))
            || (want.holes & 2 != 0 && value.range.has(-1))
        {
            return Err(format!("{code}: unproved refinement"));
        }
        Ok(())
    }
    // Eager arguments and helper locals get fresh slots; never substitute an
    // effectful expression at multiple uses of a parameter.
    fn call(&mut self, h: Helper, depth: usize) -> Result<Typed, String> {
        if self.guarded {
            self.p.expect(Token::Punct(b'('))?;
            let mut args = Vec::new();
            for (i, want) in h.params.iter().enumerate() {
                if i > 0 {
                    self.p.expect(Token::Punct(b','))?;
                }
                if self.p.current == Token::Punct(b')') {
                    return Err("E_REFINEMENT_CALL: missing argument".into());
                }
                let value = self.expr(0, depth + 1)?;
                Self::boundary(*want, &value, "E_REFINEMENT_PRECONDITION")?;
                args.push(value.expr);
            }
            self.p.expect(Token::Punct(b')'))?;
            let inits = h
                .locals
                .into_iter()
                .skip(h.params.len())
                .collect::<Vec<_>>();
            let expr = self
                .p
                .node(Expr::ScopedCall(args, inits, Box::new(h.body)))?;
            validate_ast_depth(&expr)?;
            return self.postfix(
                Typed {
                    expr,
                    dim: h.result.dim,
                    scale: h.result.scale,
                    range: Range {
                        lo: h.result.lo,
                        hi: h.result.hi,
                        holes: 0,
                    },
                    width: h.result.width,
                },
                false,
                false,
            );
        }
        self.p.expect(Token::Punct(b'('))?;
        let mut slots = Vec::new();
        for (i, want) in h.params.iter().enumerate() {
            if i > 0 {
                self.p.expect(Token::Punct(b','))?;
            }
            if self.p.current == Token::Punct(b')') {
                return Err("E_REFINEMENT_CALL: missing argument".into());
            }
            let value = self.expr(0, depth + 1)?;
            Self::boundary(*want, &value, "E_REFINEMENT_PRECONDITION")?;
            slots.push(self.push_local(value.expr)?);
        }
        self.p.expect(Token::Punct(b')'))?;
        for init in h.locals.iter().skip(h.params.len()) {
            let value = remap(init, &slots)?;
            slots.push(self.push_local(value)?);
        }
        let slot = self.push_local(remap(&h.body, &slots)?)?;
        let expr = self.p.node(Expr::Local(slot))?;
        self.postfix(
            Typed {
                expr,
                dim: h.result.dim,
                scale: h.result.scale,
                range: Range {
                    lo: h.result.lo,
                    hi: h.result.hi,
                    holes: 0,
                },
                width: h.result.width,
            },
            false,
            false,
        )
    }
    fn annotation(&self, name: &str) -> Result<Refinement, String> {
        if matches!(name, "int" | "i64") {
            return Ok(Refinement {
                dim: SCALAR,
                scale: Scale::ONE,
                lo: i64::MIN,
                hi: i64::MAX,
                holes: 0,
                width: Width::I64,
            });
        }
        if name == "i32" {
            return Ok(Refinement {
                dim: SCALAR,
                scale: Scale::ONE,
                lo: I32_LO,
                hi: I32_HI,
                holes: 0,
                width: Width::I32,
            });
        }
        self.refinements
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, r)| *r)
            .ok_or_else(|| "E_UNIT_NAME: unknown annotation".into())
    }
    fn binding_name(&self, name: &str) -> Result<(), String> {
        let valid_start = if self.plain_helpers {
            super::identifier_start_width(name, 0) != 0
                && !super::is_java_v1_reserved_parameter_name(name)
        } else {
            name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        };
        if !valid_start
            || matches!(
                name,
                "using"
                    | "dimension"
                    | "unit"
                    | "val"
                    | "let"
                    | "int"
                    | "i64"
                    | "i32"
                    | "bool"
                    | "float"
                    | "string"
                    | "void"
                    | "return"
                    | "self"
                    | "main"
                    | "fnc"
                    | "pub"
                    | "define"
                    | "type"
                    | "where"
                    | "as"
                    | "and"
                    | "units"
                    | "in"
                    | "true"
                    | "false"
                    | "if"
                    | "else"
                    | "end"
                    | "begin"
                    | "while"
                    | "loop"
                    | "task"
                    | "await"
                    | "suspends"
                    | "infer"
                    | "new"
                    | "match"
                    | "const"
                    | "mut"
                    | "_"
            )
            || self.dimensions.iter().any(|n| n == name)
            || self.units.iter().any(|(n, _, _)| n == name)
            || self.refinements.iter().any(|(n, _)| n == name)
            || self.bindings.iter().any(|(n, _)| n == name)
            || self.helpers.iter().any(|(n, _)| n == name)
            || self.arrays.iter().any(|(n, _)| n == name)
        {
            return Err("E_UNIT_BINDING: reserved or duplicate binding".into());
        }
        Ok(())
    }
    /// Takes the `set` of `set name <- value;` and leaves the name as current.
    fn arrow_write(&mut self) -> Result<bool, String> {
        if self.p.current != Token::Word("set") {
            return Ok(false);
        }
        let start = self.cursor();
        self.p.next()?;
        let place = self.cursor();
        let named = matches!(self.p.current, Token::Word(_));
        self.p.next()?;
        let arrowed = named && self.p.current == Token::Word("<-");
        self.seek(if arrowed { place } else { start });
        Ok(arrowed)
    }
    fn bindings(&mut self, mutable_types: &mut MutableTypes) -> Result<(), String> {
        loop {
            let immutable = self.p.take(Token::Word("val"))?;
            let mutable = !immutable && self.strict && self.p.take(Token::Word("let"))?;
            if !immutable && !mutable {
                let arrowed = self.strict && self.arrow_write()?;
                let assignment = if arrowed {
                    Some(self.p.name()?)
                } else if let Token::Word(n) = self.p.current {
                    let tail = self
                        .p
                        .input
                        .as_bytes()
                        .get(self.p.pos..)
                        .unwrap_or_default();
                    let tail = tail
                        .iter()
                        .copied()
                        .skip_while(|c| c.is_ascii_whitespace())
                        .collect::<Vec<_>>();
                    if tail.first() == Some(&b'=') && tail.get(1) != Some(&b'=') {
                        Some(n.to_owned())
                    } else {
                        None
                    }
                } else {
                    None
                };
                if !self.strict || assignment.is_none() {
                    break;
                }
                let name = assignment.unwrap();
                let want = mutable_types
                    .iter()
                    .find(|(n, _)| n == &name)
                    .map(|(_, w)| *w)
                    .ok_or("E_VERIFY_UNSUPPORTED: assignment requires mutable scalar")?;
                let index = self
                    .bindings
                    .iter()
                    .position(|(n, _)| n == &name)
                    .ok_or("E_VERIFY_UNSUPPORTED: assignment outside scope")?;
                if arrowed {
                    self.p.expect(Token::Word("<-"))?;
                } else {
                    self.p.next()?;
                    self.p.expect(Token::Punct(b'='))?;
                }
                let value = self.expr(0, 0)?;
                self.p.expect(Token::Punct(b';'))?;
                Self::boundary(want, &value, "E_REFINEMENT_BINDING")?;
                let slot = self.push_local(value.expr)?;
                // A new SSA identity replaces the fact; old slots remain available
                // to existing immutable snapshots and ordered eager initializers.
                self.bindings[index].1 = Binding {
                    dim: value.dim,
                    scale: value.scale,
                    range: value.range,
                    slot,
                    width: want.width,
                };
                continue;
            }
            if self.locals.len() == 64 {
                return Err("E_UNIT_LIMIT: local bindings".into());
            }
            let first = self.p.name()?;
            let (name, want) = if self.p.take(Token::Punct(b':'))? {
                let ty = self.p.name()?;
                (first, Some(self.annotation(&ty)?))
            } else if self.p.current == Token::Punct(b'=') {
                (first, None)
            } else {
                let want = self.annotation(&first)?;
                (self.p.name()?, Some(want))
            };
            if mutable && want.is_none() {
                return Err("E_VERIFY_UNSUPPORTED: mutable binding requires explicit type".into());
            }
            self.binding_name(&name)?;
            if self.strict && self.p.current == Token::Punct(b';') {
                return Err("E_MISSING_INITIALIZER: explicit initializer required".into());
            }
            self.p.expect(Token::Punct(b'='))?;
            if self.strict && self.p.take(Token::Word("Array"))? {
                if mutable || want.is_some() {
                    return Err("E_VERIFY_UNSUPPORTED: fixed array requires inferred val".into());
                }
                self.p.expect(Token::Punct(b'.'))?;
                self.p.expect(Token::Word("of"))?;
                self.p.expect(Token::Punct(b'('))?;
                let mut names = Vec::new();
                let serial = self.arrays.len();
                let mut pending_cells = Vec::new();
                loop {
                    if names.len() >= 16 {
                        return Err("E_UNIT_LIMIT: fixed array cell budget".into());
                    }
                    let v = self.expr(0, 0)?;
                    Self::scalar(&v)?;
                    let cell = if names.is_empty() {
                        name.clone()
                    } else {
                        format!("$array{serial}:{}", names.len())
                    };
                    let slot = self.push_local(v.expr)?;
                    pending_cells.push((
                        cell.clone(),
                        Binding {
                            dim: SCALAR,
                            scale: Scale::ONE,
                            range: v.range,
                            slot,
                            width: Width::I64,
                        },
                    ));
                    names.push(cell);
                    if self.p.take(Token::Punct(b')'))? {
                        break;
                    }
                    self.p.expect(Token::Punct(b','))?;
                }
                self.p.expect(Token::Punct(b';'))?;
                self.bindings.extend(pending_cells);
                self.arrays.push((name, names));
                continue;
            }
            let mut value = self.expr(0, 0)?;
            self.p.expect(Token::Punct(b';'))?;
            if let Some(w) = want {
                Self::boundary(w, &value, "E_REFINEMENT_BINDING")?;
                value.width = w.width;
            } else if value.width == Width::Literal {
                value.width = Width::I64;
            }
            let slot = self.push_local(value.expr)?;
            if mutable {
                mutable_types.push((name.clone(), want.unwrap()));
            }
            self.bindings.push((
                name,
                Binding {
                    dim: value.dim,
                    scale: value.scale,
                    range: value.range,
                    slot,
                    width: value.width,
                },
            ));
        }
        Ok(())
    }
    fn contract_op(&mut self) -> Result<u8, String> {
        if self.p.take(Token::Word("eq"))? {
            return Ok(0);
        }
        let Token::Punct(symbol) = self.p.current else {
            return Err("E_REFINEMENT_CONTRACT: comparison required".into());
        };
        let paired = self.p.input.as_bytes().get(self.p.pos) == Some(&b'=');
        self.p.next()?;
        if paired {
            self.p.expect(Token::Punct(b'='))?;
        }
        match (symbol, paired) {
            (b'=', true) => Ok(0),
            (b'<', false) => Ok(2),
            (b'<', true) => Ok(3),
            (b'>', false) => Ok(4),
            (b'>', true) => Ok(5),
            _ => Err("E_REFINEMENT_CONTRACT: unsupported comparison".into()),
        }
    }
    fn contract_bound(&mut self, w: Refinement) -> Result<i64, String> {
        let n = self.signed_bound()?;
        let mut dim = SCALAR;
        let mut scale = Scale::ONE;
        let dotted = self.p.take(Token::Punct(b'.'))?;
        if dotted || self.p.current == Token::Punct(b'<') {
            self.p.expect(Token::Punct(b'<'))?;
            let name = self.p.name()?;
            self.p.expect(Token::Punct(b'>'))?;
            let (_, index, s) = self
                .units
                .iter()
                .find(|(u, _, _)| u == &name)
                .ok_or("E_UNIT_NAME: contract unit")?;
            dim = self.dimension_vectors[*index];
            scale = *s;
        }
        if dim != w.dim {
            return Err("E_UNIT_DIMENSION: contract operand".into());
        }
        if scale != w.scale {
            return Err("E_UNIT_SCALE: contract operand".into());
        }
        Ok(n)
    }
    fn contract_annotations(&mut self) -> Result<Vec<(Cursor<'a>, Cursor<'a>, bool)>, String> {
        let mut spans = Vec::new();
        while self.p.take(Token::Punct(b'@'))? {
            if spans.len() >= 16 {
                return Err("E_REFINEMENT_CONTRACT: contract budget".into());
            }
            let req = self.p.take(Token::Word("requires"))?;
            if !req && !self.p.take(Token::Word("ensures"))? {
                return Err("E_REFINEMENT_CONTRACT: unsupported annotation".into());
            }
            self.p.expect(Token::Punct(b'('))?;
            let start = self.cursor();
            let mut count = 0;
            while self.p.current != Token::Punct(b')') {
                count += 1;
                if count > 32
                    || matches!(
                        self.p.current,
                        Token::End | Token::Punct(b'(' | b'{' | b'}' | b';' | b'@')
                    )
                {
                    return Err(
                        "E_REFINEMENT_CONTRACT: invalid bounded annotation predicate".into(),
                    );
                }
                self.p.next()?;
            }
            let end = self.cursor();
            self.p.next()?;
            spans.push((start, end, req));
        }
        Ok(spans)
    }
    fn contracts(
        &mut self,
        params: &mut [Refinement],
        result: Refinement,
        main: bool,
        annotations: &[(Cursor<'a>, Cursor<'a>, bool)],
    ) -> Result<Vec<Contract>, String> {
        let mut out = Vec::new();
        let mut count = 0;
        let mut spans = annotations.iter();
        loop {
            let resume = self.cursor();
            let span = spans.next();
            let require = if let Some(&(start, _, req)) = span {
                self.seek(start);
                req
            } else {
                let req = self.p.take(Token::Word("requires"))?;
                if !req && !self.p.take(Token::Word("ensures"))? {
                    break;
                }
                req
            };
            count += 1;
            if main || count > 16 {
                return Err("E_REFINEMENT_CONTRACT: contract limit or exported entry".into());
            }
            let name = self.p.name()?;
            let op = if require
                && self.p.current == Token::Punct(b'!')
                && self.p.input.as_bytes().get(self.p.pos) == Some(&b'=')
            {
                self.p.next()?;
                self.p.expect(Token::Punct(b'='))?;
                1
            } else {
                self.contract_op()?
            };
            if require {
                let i = self
                    .bindings
                    .iter()
                    .position(|(n, _)| n == &name)
                    .ok_or("E_REFINEMENT_CONTRACT: unknown parameter")?;
                let w = params[i];
                let n = self.contract_bound(w)?;
                let (mut lo, mut hi) = (w.lo, w.hi);
                let mut holes = w.holes;
                match op {
                    1 => {
                        if Range::bit(n) == 0 {
                            return Err("E_REFINEMENT_CONTRACT: unsupported exclusion".into());
                        }
                        holes |= Range::bit(n);
                    }
                    0 => {
                        lo = lo.max(n);
                        hi = hi.min(n);
                    }
                    2 => {
                        hi = hi.min(
                            n.checked_sub(1)
                                .ok_or("E_REFINEMENT_EMPTY: impossible requires")?,
                        )
                    }
                    3 => hi = hi.min(n),
                    4 => {
                        lo = lo.max(
                            n.checked_add(1)
                                .ok_or("E_REFINEMENT_EMPTY: impossible requires")?,
                        )
                    }
                    5 => lo = lo.max(n),
                    _ => unreachable!(),
                }
                let range = Range { lo, hi, holes }
                    .normalize()
                    .ok_or("E_REFINEMENT_EMPTY: contradictory requires")?;
                params[i].lo = range.lo;
                params[i].hi = range.hi;
                params[i].holes = range.holes;
                self.bindings[i].1.range = range;
            } else {
                if name != "result" {
                    return Err("E_REFINEMENT_CONTRACT: ensures must constrain result".into());
                }
                if let Token::Word(p) = self.p.current {
                    let i = self
                        .bindings
                        .iter()
                        .position(|(n, _)| n == p)
                        .ok_or("E_REFINEMENT_CONTRACT: unknown relational parameter")?;
                    if params[i].dim != result.dim {
                        return Err("E_UNIT_DIMENSION: ensures operand".into());
                    }
                    if params[i].scale != result.scale {
                        return Err("E_UNIT_SCALE: ensures operand".into());
                    }
                    self.p.next()?;
                    out.push(Contract {
                        op,
                        parameter: Some(i),
                        bound: None,
                    });
                } else {
                    let n = self.contract_bound(result)?;
                    out.push(Contract {
                        op,
                        parameter: None,
                        bound: Some(n),
                    });
                }
            }
            if let Some(&(_, end, _)) = span {
                if self.cursor() != end {
                    return Err("E_REFINEMENT_CONTRACT: trailing annotation tokens".into());
                }
                self.seek(resume);
            }
        }
        Ok(out)
    }
    // Prove a relation to the original parameter, not a call-site sample.
    // Only identity, checked casts and positive division of an already
    // nonnegative parameter are admitted. Every recursive edge decreases
    // depth; local references stop at parameter slots.
    fn relation(
        &self,
        e: &Expr,
        param: usize,
        param_count: usize,
        nonnegative: bool,
        depth: usize,
    ) -> bool {
        if depth >= 64 {
            return false;
        }
        match e {
            Expr::Local(i) if *i < param_count => *i == param,
            Expr::Local(i) => self
                .locals
                .get(*i)
                .is_some_and(|v| self.relation(v, param, param_count, nonnegative, depth + 1)),
            Expr::RefinementCast(v, _, _) | Expr::I32Checked(v) => {
                self.relation(v, param, param_count, nonnegative, depth + 1)
            }
            Expr::Div(a, b) if nonnegative => {
                self.relation(a, param, param_count, nonnegative, depth + 1)
                    && self.positive_constant(b, param_count, depth + 1)
            }
            _ => false,
        }
    }
    fn positive_constant(&self, e: &Expr, param_count: usize, depth: usize) -> bool {
        if depth >= 64 {
            return false;
        }
        match e {
            Expr::Literal(n) => *n >= 1,
            Expr::Local(i) if *i >= param_count => self
                .locals
                .get(*i)
                .is_some_and(|v| self.positive_constant(v, param_count, depth + 1)),
            _ => false,
        }
    }
    fn prove_contracts(
        &self,
        contracts: &[Contract],
        value: &Typed,
        params: &[Refinement],
    ) -> Result<(), String> {
        for c in contracts {
            let proven = if let Some(n) = c.bound {
                match c.op {
                    0 => value.range.lo == n && value.range.hi == n,
                    2 => value.range.hi < n,
                    3 => value.range.hi <= n,
                    4 => value.range.lo > n,
                    5 => value.range.lo >= n,
                    _ => false,
                }
            } else if let Some(i) = c.parameter {
                let p = params[i];
                match c.op {
                    3 => {
                        value.range.hi <= p.lo
                            || self.relation(&value.expr, i, params.len(), p.lo >= 0, 0)
                    }
                    2 => value.range.hi < p.lo,
                    4 => value.range.lo > p.hi,
                    5 => value.range.lo >= p.hi,
                    0 => value.range.lo == value.range.hi && p.lo == p.hi && p.lo == value.range.lo,
                    _ => false,
                }
            } else {
                false
            };
            if !proven {
                return Err("E_REFINEMENT_POSTCONDITION: unproved ensures".into());
            }
        }
        Ok(())
    }
    fn pair(&mut self, b: u8) -> Result<bool, String> {
        if self.p.current != Token::Punct(b) || self.p.input.as_bytes().get(self.p.pos) != Some(&b)
        {
            return Ok(false);
        }
        self.p.next()?;
        self.p.expect(Token::Punct(b))?;
        Ok(true)
    }
    fn join_facts(a: &[(String, Binding)], b: &[(String, Binding)]) -> Vec<(String, Binding)> {
        a.iter()
            .zip(b)
            .map(|((name, x), (_, y))| {
                let mut v = *x;
                v.range = x.range.join(y.range);
                (name.clone(), v)
            })
            .collect()
    }
    fn predicate(
        &mut self,
        incoming: &[(String, Binding)],
        depth: usize,
    ) -> Result<GuardFacts, String> {
        if depth > 16 {
            return Err("E_UNIT_LIMIT: guard depth".into());
        }
        self.bindings = incoming.to_vec();
        // Typed predicate-only negation. Do not reinterpret integer values as
        // booleans or route the Unicode token through macro/ownership bangs.
        if self.p.take(Token::UnicodeNot)? {
            if !matches!(
                self.p.current,
                Token::UnicodeNot | Token::Punct(b'(') | Token::Word("true" | "false")
            ) {
                return Err(
                    "E_VERIFY_UNSUPPORTED: Unicode NOT requires a Boolean predicate".into(),
                );
            }
            let (p, yes, no) = self.predicate(incoming, depth + 1)?;
            let not = self.p.node(Expr::Choose(
                Box::new(p),
                Box::new(Expr::Literal(0)),
                Box::new(Expr::Literal(1)),
            ))?;
            return Ok((not, no, yes));
        }
        if matches!(self.p.current, Token::Word("true" | "false")) {
            let value = i64::from(self.p.current == Token::Word("true"));
            self.p.next()?;
            return Ok((
                self.p.node(Expr::Literal(value))?,
                incoming.to_vec(),
                incoming.to_vec(),
            ));
        }
        if self.p.take(Token::Punct(b'('))? {
            let p = self.guard_or(incoming, depth + 1)?;
            self.p.expect(Token::Punct(b')'))?;
            return Ok(p);
        }
        let left = self.expr(0, 0)?;
        let Token::Punct(symbol) = self.p.current else {
            return Err("E_VERIFY_UNSUPPORTED: expected comparison".into());
        };
        let paired = self.p.input.as_bytes().get(self.p.pos) == Some(&b'=');
        self.p.next()?;
        if paired {
            self.p.expect(Token::Punct(b'='))?;
        }
        let op = match (symbol, paired) {
            (b'=', true) => 0,
            (b'!', true) => 1,
            (b'<', false) => 2,
            (b'<', true) => 3,
            (b'>', false) => 4,
            (b'>', true) => 5,
            _ => return Err("E_VERIFY_UNSUPPORTED: expected comparison".into()),
        };
        let right = self.expr(0, 0)?;
        if left.dim != right.dim {
            return Err("E_UNIT_DIMENSION: incompatible guard operands".into());
        }
        if left.scale != right.scale {
            return Err("E_UNIT_SCALE: incompatible guard operands".into());
        }
        let mut yes = incoming.to_vec();
        let mut no = incoming.to_vec();
        // Project only direct locals, using the original peer range.
        for (expr, peer, cmp) in [
            (&left.expr, right.range, op),
            (&right.expr, left.range, [0, 1, 4, 5, 2, 3][op as usize]),
        ] {
            let Expr::Local(slot) = expr else { continue };
            let Some(i) = incoming.iter().position(|(_, b)| b.slot == *slot) else {
                continue;
            };
            let r = incoming[i].1.range;
            let edge = |cmp| {
                if cmp == 0 {
                    return r.restrict(5, peer.lo).restrict(3, peer.hi);
                }
                if cmp == 1 && peer.lo != peer.hi {
                    return r;
                }
                let n = if matches!(cmp, 2 | 3) {
                    peer.hi
                } else {
                    peer.lo
                };
                if cmp == 1 && Range::bit(n) != 0 && r.lo == n && r.hi == n {
                    let (lo, hi) = if incoming[i].1.width == Width::I32 {
                        (I32_LO, I32_HI)
                    } else {
                        (i64::MIN, i64::MAX)
                    };
                    return Range {
                        lo,
                        hi,
                        holes: Range::bit(n),
                    };
                }
                r.restrict(cmp, n)
            };
            yes[i].1.range = edge(cmp);
            no[i].1.range = edge([1, 0, 5, 4, 3, 2][cmp as usize]);
        }
        Ok((
            self.p
                .node(Expr::Compare(op, Box::new(left.expr), Box::new(right.expr)))?,
            yes,
            no,
        ))
    }
    fn guard_and(
        &mut self,
        incoming: &[(String, Binding)],
        depth: usize,
    ) -> Result<GuardFacts, String> {
        let (mut e, mut yes, mut no) = self.predicate(incoming, depth)?;
        let mut count = 0;
        while self.pair(b'&')? {
            count += 1;
            if count > 16 {
                return Err("E_UNIT_LIMIT: conjunction budget".into());
            }
            let (q, y, n) = self.predicate(&yes, depth)?;
            e = self.p.node(Expr::Choose(
                Box::new(e),
                Box::new(q),
                Box::new(Expr::Literal(0)),
            ))?;
            no = Self::join_facts(&no, &n);
            yes = y;
        }
        Ok((e, yes, no))
    }
    fn guard_or(
        &mut self,
        incoming: &[(String, Binding)],
        depth: usize,
    ) -> Result<GuardFacts, String> {
        let (mut e, mut yes, mut no) = self.guard_and(incoming, depth)?;
        let mut count = 0;
        while self.pair(b'|')? {
            count += 1;
            if count > 16 {
                return Err("E_UNIT_LIMIT: disjunction budget".into());
            }
            let (q, y, n) = self.guard_and(&no, depth)?;
            e = self.p.node(Expr::Choose(
                Box::new(e),
                Box::new(Expr::Literal(1)),
                Box::new(q),
            ))?;
            yes = Self::join_facts(&yes, &y);
            no = n;
        }
        Ok((e, yes, no))
    }
    fn cursor(&self) -> Cursor<'a> {
        (self.p.pos, self.p.current, self.p.newline_before_current)
    }
    fn seek(&mut self, c: Cursor<'a>) {
        self.p.pos = c.0;
        self.p.current = c.1;
        self.p.newline_before_current = c.2;
    }
    fn closing(&mut self) -> Result<Cursor<'a>, String> {
        if self.p.current != Token::Punct(b'{') {
            return Err("E_VERIFY_UNSUPPORTED: expected branch block".into());
        }
        let mut depth = 0usize;
        loop {
            match self.p.current {
                Token::Punct(b'{') => depth += 1,
                Token::Punct(b'}') => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(self.cursor());
                    }
                }
                Token::End => return Err("E_VERIFY_UNSUPPORTED: unterminated branch".into()),
                _ => {}
            }
            self.p.next()?;
        }
    }
    fn record_tail(t: &Tail<'a>, end: Cursor<'a>) -> Result<(), String> {
        if t.end.get().is_some_and(|prior| prior != end) {
            return Err("E_VERIFY_UNSUPPORTED: inconsistent branch continuation".into());
        }
        t.end.set(Some(end));
        Ok(())
    }
    fn scoped_path(
        &mut self,
        mut incoming: Vec<(String, Binding)>,
        mutable: MutableTypes,
        depth: usize,
        tail: Option<Tail<'a>>,
    ) -> Result<Typed, String> {
        if incoming.len() > 8 {
            return Err("E_UNIT_LIMIT: scoped branch frame".into());
        }
        let args = incoming
            .iter()
            .map(|(_, b)| Expr::Local(b.slot))
            .collect::<Vec<_>>();
        for (i, (_, b)) in incoming.iter_mut().enumerate() {
            b.slot = i;
        }
        let old_locals = std::mem::replace(&mut self.locals, vec![Expr::Literal(0); args.len()]);
        let old_bindings = std::mem::replace(&mut self.bindings, incoming);
        let mut value = self.sequence(mutable, depth, tail)?;
        let inits = std::mem::replace(&mut self.locals, old_locals)
            .into_iter()
            .skip(args.len())
            .collect::<Vec<_>>();
        self.bindings = old_bindings;
        value.expr = self
            .p
            .node(Expr::ScopedCall(args, inits, Box::new(value.expr)))?;
        validate_ast_depth(&value.expr)?;
        Ok(value)
    }
    fn loop_plan(
        &mut self,
        mutable: &MutableTypes,
        frame_len: usize,
        depth: usize,
    ) -> Result<LoopPlan, String> {
        if depth > 16 {
            return Err("E_UNIT_LIMIT: loop depth".into());
        }
        let saved = self.cursor();
        while !matches!(self.p.current, Token::Punct(b'{') | Token::End) {
            self.p.next()?;
        }
        if self.p.current == Token::End {
            return Err("E_VERIFY_UNSUPPORTED: loop block required".into());
        }
        let mut nesting = 1;
        let mut writes = std::collections::BTreeSet::new();
        self.p.next()?;
        while nesting > 0 {
            match self.p.current {
                Token::End => return Err("E_VERIFY_UNSUPPORTED: unterminated loop".into()),
                Token::Punct(b'{') => nesting += 1,
                Token::Punct(b'}') => nesting -= 1,
                Token::Word(n) => {
                    // Use the real lexer so comments cannot conceal a write
                    // from the invariant header pre-scan.
                    let cursor = self.cursor();
                    self.p.next()?;
                    let assignment =
                        matches!(self.p.current, Token::Punct(b'=') | Token::Word("<-"));
                    self.seek(cursor);
                    if assignment && mutable.iter().any(|(key, _)| key == n) {
                        writes.insert(n.to_owned());
                    }
                }
                _ => {}
            }
            self.p.next()?;
        }
        self.seek(saved);
        let mut header = self.bindings.clone();
        for (n, b) in &mut header {
            if writes.contains(n) {
                let want = mutable.iter().find(|(key, _)| key == n).unwrap().1;
                if !b.range.contained(want.lo, want.hi) {
                    return Err("E_REFINEMENT_BINDING: loop entry".into());
                }
                b.range = Range {
                    lo: want.lo,
                    hi: want.hi,
                    holes: 0,
                };
            }
        }
        let (c, yes, no) = self.guard_or(&header, 0)?;
        self.p.expect(Token::Punct(b'{'))?;
        self.bindings = yes;
        let mut decls = mutable.clone();
        let mut steps = Vec::new();
        let mut len = frame_len;
        let mut has_break = false;
        while !self.p.take(Token::Punct(b'}'))? {
            if steps.len() >= 64 {
                return Err("E_UNIT_LIMIT: loop statements".into());
            }
            if matches!(self.p.current, Token::Word("if" | "break" | "continue")) {
                let guarded = self.p.take(Token::Word("if"))?;
                let incoming = self.bindings.clone();
                let (test, yes, no) = if guarded {
                    self.guard_or(&incoming, 0)?
                } else {
                    (Expr::Literal(1), incoming.clone(), incoming)
                };
                if guarded {
                    self.p.expect(Token::Punct(b'{'))?;
                }
                let breaking = self.p.take(Token::Word("break"))?;
                if !breaking && !self.p.take(Token::Word("continue"))? {
                    return Err("E_VERIFY_UNSUPPORTED: loop if requires a direct exit".into());
                }
                self.p.expect(Token::Punct(b';'))?;
                if guarded {
                    self.p.expect(Token::Punct(b'}'))?;
                } else if self.p.current != Token::Punct(b'}') {
                    return Err(
                        "E_VERIFY_UNSUPPORTED: statement after unconditional loop exit".into(),
                    );
                }
                if breaking {
                    has_break = true;
                } else {
                    for (name, b) in &yes {
                        if writes.contains(name) {
                            let w = mutable.iter().find(|(n, _)| n == name).unwrap().1;
                            if !b.range.contained(w.lo, w.hi) {
                                return Err("E_REFINEMENT_BINDING: continue backedge".into());
                            }
                        }
                    }
                }
                steps.push(LoopStep::Exit(test, breaking));
                self.bindings = no;
                continue;
            }
            if self.p.take(Token::Word("while"))? {
                let (c, inner, exit) = self.loop_plan(&decls, len, depth + 1)?;
                steps.push(LoopStep::Loop(c, inner));
                self.bindings = exit;
                continue;
            }
            let imm = self.p.take(Token::Word("val"))?;
            let mutating = !imm && self.p.take(Token::Word("let"))?;
            if imm || mutating {
                let first = self.p.name()?;
                let (name, want) = if self.p.take(Token::Punct(b':'))? {
                    let ty = self.p.name()?;
                    (first, Some(self.annotation(&ty)?))
                } else if self.p.current == Token::Punct(b'=') {
                    (first, None)
                } else {
                    let w = self.annotation(&first)?;
                    (self.p.name()?, Some(w))
                };
                if mutating && want.is_none() {
                    return Err(
                        "E_VERIFY_UNSUPPORTED: mutable loop local requires explicit type".into(),
                    );
                }
                self.binding_name(&name)?;
                if self.p.current == Token::Punct(b';') {
                    return Err("E_MISSING_INITIALIZER: explicit initializer required".into());
                }
                self.p.expect(Token::Punct(b'='))?;
                let value = self.expr(0, 0)?;
                self.p.expect(Token::Punct(b';'))?;
                if let Some(w) = want {
                    Self::boundary(w, &value, "E_REFINEMENT_BINDING")?;
                }
                if len >= 64 {
                    return Err("E_UNIT_LIMIT: loop locals".into());
                }
                self.bindings.push((
                    name.clone(),
                    Binding {
                        dim: value.dim,
                        scale: value.scale,
                        range: value.range,
                        slot: len,
                        width: want.map(|w| w.width).unwrap_or(value.width),
                    },
                ));
                if mutating {
                    decls.push((name, want.unwrap()));
                }
                steps.push(LoopStep::Bind(value.expr, mutating));
                len += 1;
                continue;
            }
            let arrowed = self.arrow_write()?;
            let name = self.p.name()?;
            self.p.expect(if arrowed {
                Token::Word("<-")
            } else {
                Token::Punct(b'=')
            })?;
            let want = decls
                .iter()
                .find(|(n, _)| n == &name)
                .map(|(_, w)| *w)
                .ok_or("E_VERIFY_UNSUPPORTED: assignment requires mutable scalar")?;
            let index = self
                .bindings
                .iter()
                .position(|(n, _)| n == &name)
                .ok_or("E_VERIFY_UNSUPPORTED: loop assignment scope")?;
            let value = self.expr(0, 0)?;
            self.p.expect(Token::Punct(b';'))?;
            Self::boundary(want, &value, "E_REFINEMENT_BINDING")?;
            let slot = self.bindings[index].1.slot;
            self.bindings[index].1 = Binding {
                dim: value.dim,
                scale: value.scale,
                range: value.range,
                slot,
                width: want.width,
            };
            steps.push(LoopStep::Set(slot, value.expr));
        }
        for (name, b) in &self.bindings {
            if writes.contains(name) {
                let w = mutable.iter().find(|(n, _)| n == name).unwrap().1;
                if !b.range.contained(w.lo, w.hi) {
                    return Err("E_REFINEMENT_BINDING: loop backedge".into());
                }
            }
        }
        Ok((c, steps, if has_break { header } else { no }))
    }
    fn sequence(
        &mut self,
        mut mutable: MutableTypes,
        depth: usize,
        tail: Option<Tail<'a>>,
    ) -> Result<Typed, String> {
        if depth > 16 {
            return Err("E_UNIT_LIMIT: returning guard depth".into());
        }
        self.bindings(&mut mutable)?;
        if self.strict && self.p.take(Token::Word("while"))? {
            let incoming = self.bindings.clone();
            if incoming.len() > 8 {
                return Err("E_UNIT_LIMIT: scoped loop frame".into());
            }
            let args = incoming
                .iter()
                .map(|(_, b)| Expr::Local(b.slot))
                .collect::<Vec<_>>();
            let writable = incoming
                .iter()
                .enumerate()
                .filter(|(_, (n, _))| mutable.iter().any(|(key, _)| key == n))
                .map(|(i, _)| i)
                .collect::<Vec<_>>();
            for (i, (_, b)) in self.bindings.iter_mut().enumerate() {
                b.slot = i;
            }
            let old_locals =
                std::mem::replace(&mut self.locals, vec![Expr::Literal(0); args.len()]);
            let old_guarded = self.guarded;
            self.guarded = true;
            let (c, steps, exit) = self.loop_plan(&mutable, args.len(), depth + 1)?;
            self.bindings = exit;
            let mut value = self.sequence(mutable, depth + 1, tail)?;
            let tail_locals = std::mem::replace(&mut self.locals, old_locals)
                .into_iter()
                .skip(args.len())
                .collect::<Vec<_>>();
            self.bindings = incoming;
            self.guarded = old_guarded;
            value.expr = self.p.node(Expr::ScalarLoop(
                args,
                writable,
                Box::new(c),
                steps,
                tail_locals,
                Box::new(value.expr),
            ))?;
            validate_ast_depth(&value.expr)?;
            return Ok(value);
        }
        if self.p.current == Token::Punct(b'}')
            && let Some(t) = tail
        {
            let saved = self.cursor();
            self.bindings.retain(|(name, _)| t.scope.contains(name));
            self.seek(t.resume);
            let value = self.sequence(t.mutable.clone(), depth + 1, t.outer.clone())?;
            Self::record_tail(&t, self.cursor())?;
            self.seek(saved);
            return Ok(value);
        }
        if self.strict && self.p.take(Token::Word("if"))? {
            let incoming = self.bindings.clone();
            let old = self.guarded;
            self.guarded = true;
            let (c, yes, no) = self.guard_or(&incoming, 0)?;
            let yes_open = self.cursor();
            let yes_close = self.closing()?;
            self.p.next()?;
            let has_else = self.p.take(Token::Word("else"))?;
            let no_open = self.cursor();
            let no_close = if has_else {
                let v = self.closing()?;
                self.p.next()?;
                Some(v)
            } else {
                None
            };
            let resume = self.cursor();
            let next = std::rc::Rc::new(BranchTail {
                resume,
                scope: incoming.iter().map(|(n, _)| n.clone()).collect(),
                mutable: mutable.clone(),
                outer: tail.clone(),
                end: std::cell::Cell::new(None),
            });
            self.seek(yes_open);
            self.p.expect(Token::Punct(b'{'))?;
            let y = self.scoped_path(yes, mutable.clone(), depth + 1, Some(next.clone()))?;
            if self.cursor() != yes_close {
                return Err("E_VERIFY_UNSUPPORTED: statement after strict return".into());
            }
            let n = if let Some(close) = no_close {
                self.seek(no_open);
                self.p.expect(Token::Punct(b'{'))?;
                let n = self.scoped_path(no, mutable, depth + 1, Some(next.clone()))?;
                if self.cursor() != close {
                    return Err("E_VERIFY_UNSUPPORTED: statement after strict return".into());
                }
                n
            } else {
                self.seek(resume);
                let n = self.scoped_path(no, mutable, depth + 1, tail)?;
                Self::record_tail(&next, self.cursor())?;
                n
            };
            self.seek(next.end.get().unwrap_or(resume));
            self.bindings = incoming;
            self.guarded = old;
            if y.dim != n.dim || y.scale != n.scale {
                return Err("E_UNIT_DIMENSION: incompatible branch return".into());
            }
            return Ok(Typed {
                expr: self.p.node(Expr::Choose(
                    Box::new(c),
                    Box::new(y.expr),
                    Box::new(n.expr),
                ))?,
                dim: y.dim,
                scale: y.scale,
                range: y.range.join(n.range),
                width: if y.width == n.width {
                    y.width
                } else {
                    Width::I64
                },
            });
        }
        if self.strict && matches!(self.p.current, Token::Word("break" | "continue")) {
            return Err("E_VERIFY_UNSUPPORTED: loop exit outside strict while".into());
        }
        self.p.expect(Token::Word("return"))?;
        let value = self.expr(0, 0)?;
        let (checks, signature) = &self.return_proof;
        if !checks.is_empty() {
            // Parameters occupy the immutable prefix of every branch frame.
            // Never propagate a branch constraint back into the signature.
            let mut params = signature.clone();
            for (i, param) in params.iter_mut().enumerate() {
                let binding = self.bindings.get(i).ok_or("missing parameter")?.1;
                if binding.slot != i {
                    return Err("E_VERIFY_UNSUPPORTED: parameter remapping".into());
                }
                param.lo = binding.range.lo;
                param.hi = binding.range.hi;
            }
            self.prove_contracts(checks, &value, &params)?;
        }
        self.p.expect(Token::Punct(b';'))?;
        Ok(value)
    }
    fn expr(&mut self, min_bp: u8, depth: usize) -> Result<Typed, String> {
        if depth > MAX_DEPTH {
            return Err("expression depth budget exceeded".into());
        }
        let mut lhs = self.atom(depth + 1)?;
        loop {
            let (l, r, op) = match self.p.current {
                Token::Punct(b'+') => (1, 2, b'+'),
                Token::Punct(b'-') => (1, 2, b'-'),
                Token::Punct(b'*') => (3, 4, b'*'),
                Token::Punct(b'/') => (3, 4, b'/'),
                _ => break,
            };
            if l < min_bp {
                break;
            }
            self.p.next()?;
            // A later operand can contain an eager helper expansion. Freeze
            // the left operand before parsing it, preserving failure order.
            if !self.guarded && !self.helpers.is_empty() {
                lhs = self.materialize(lhs)?;
            }
            let rhs = self.expr(r, depth + 1)?;
            let mut dim = lhs.dim;
            let mut scale = lhs.scale;
            if op == b'+' || op == b'-' {
                if dim != rhs.dim {
                    return Err("E_UNIT_DIMENSION: incompatible addition/subtraction".into());
                }
                if scale != rhs.scale {
                    return Err("E_UNIT_SCALE: mixed scales".into());
                }
            } else {
                // Do not silently change ordinary scalar division typing.
                // Checked scalar division is part of the canonical IR.
                scale = scale.mul(if op == b'/' {
                    rhs.scale.inv()
                } else {
                    rhs.scale
                })?;
                for (i, d) in dim.iter_mut().enumerate() {
                    let n = if op == b'*' {
                        *d + rhs.dim[i]
                    } else {
                        *d - rhs.dim[i]
                    };
                    if !(-64..=64).contains(&n) {
                        return Err("E_UNIT_LIMIT: exponent".into());
                    }
                    *d = n;
                }
            }
            if self.strict && !lhs.range.proves(rhs.range, op) {
                return Err(
                    "E_VERIFY_UNPROVEN: signed arithmetic may overflow or divide by zero".into(),
                );
            }
            let width = match (lhs.width, rhs.width) {
                (Width::I64, _) | (_, Width::I64) => Width::I64,
                (Width::I32, _) | (_, Width::I32) => Width::I32,
                _ => Width::I64,
            };
            if width == Width::I32
                && ((lhs.width == Width::Literal && !lhs.range.contained(I32_LO, I32_HI))
                    || (rhs.width == Width::Literal && !rhs.range.contained(I32_LO, I32_HI)))
            {
                return Err("E_I32_RANGE: literal operand out of range".into());
            }
            // Quantities with units keep their own division; plain integers of
            // any width do not (atto-spec decisions/2026-12-31-sized-integer-division.md).
            let plain = |t: &Typed| t.dim == SCALAR && t.scale == Scale::ONE;
            if op == b'/' && plain(&lhs) && plain(&rhs) {
                return Err(crate::frontend::INT_DIVISION.into());
            }
            let range = lhs.range.binary(rhs.range, op);
            let left = Box::new(lhs.expr);
            let right = Box::new(rhs.expr);
            let expr = self.p.node(match op {
                b'+' => Expr::Add(left, right),
                b'-' => Expr::Sub(left, right),
                b'*' => Expr::Mul(left, right),
                b'/' => Expr::Div(left, right),
                _ => unreachable!(),
            })?;
            let (expr, range) = self.checked_width(expr, range, width)?;
            lhs = Typed {
                expr,
                dim,
                scale,
                range,
                width,
            };
        }
        // Quantity casts/ascriptions have lower precedence than arithmetic.
        // Parenthesize attachment when used as a subsequent operand.
        while min_bp == 0 && self.p.take(Token::Word("as"))? {
            lhs = self.target(lhs, true)?;
        }
        Ok(lhs)
    }
}
pub(super) fn parse_mode(p: Parser<'_>, strict: bool) -> Result<Program, String> {
    parse_mode_inner(p, strict, false)
}
pub(super) fn parse_plain_helpers(p: Parser<'_>) -> Result<Program, String> {
    parse_mode_inner(p, false, true)
}
fn parse_mode_inner(p: Parser<'_>, strict: bool, plain_helpers: bool) -> Result<Program, String> {
    let mut q = Quantities {
        p,
        dimensions: Vec::new(),
        dimension_vectors: Vec::new(),
        base_dimensions: 0,
        units: Vec::new(),
        refinements: Vec::new(),
        bindings: Vec::new(),
        strict,
        plain_helpers,
        guarded: false,
        return_proof: (Vec::new(), Vec::new()),
        locals: Vec::new(),
        helpers: Vec::new(),
        arrays: Vec::new(),
    };
    if !plain_helpers {
        q.declarations()?;
        q.refinement_declarations()?;
    }
    if strict && q.refinements.is_empty() {
        return Err("E_VERIFY_UNSUPPORTED: strict typed quantity profile required".into());
    }
    loop {
        q.bindings.clear();
        q.locals.clear();
        q.arrays.clear();
        let annotations = q.contract_annotations()?;
        let public = q.p.take(Token::Word("pub"))?;
        q.p.expect(Token::Word("fnc"))?;
        let name = q.p.name()?;
        let main = name == "main";
        if !main {
            if public {
                return Err("E_REFINEMENT_EXPORT: private helpers only".into());
            }
            if q.helpers.len() >= 16 {
                return Err("E_REFINEMENT_CALL: helper limit".into());
            }
            q.binding_name(&name)?;
        }
        q.p.expect(Token::Punct(b'('))?;
        let mut params = Vec::new();
        if !q.p.take(Token::Punct(b')'))? {
            loop {
                if main || params.len() >= 8 {
                    return Err("E_UNIT_LIMIT: parameters".into());
                }
                let ty = q.p.name()?;
                let want = q.annotation(&ty)?;
                let param = q.p.name()?;
                q.binding_name(&param)?;
                let slot = q.push_local(Expr::Literal(0))?;
                q.bindings.push((
                    param,
                    Binding {
                        dim: want.dim,
                        scale: want.scale,
                        range: Range {
                            lo: want.lo,
                            hi: want.hi,
                            holes: 0,
                        },
                        slot,
                        width: want.width,
                    },
                ));
                params.push(want);
                if q.p.take(Token::Punct(b')'))? {
                    break;
                }
                q.p.expect(Token::Punct(b','))?;
            }
        }
        if !q.p.take(Token::Punct(b':'))? {
            q.p.expect(Token::Punct(b'-'))?;
            q.p.expect(Token::Punct(b'>'))?;
        }
        let ty = q.p.name()?;
        if main && ty != "int" {
            return Err("E_UNIT_ERASURE: main requires plain int".into());
        }
        let result = q.annotation(&ty)?;
        let contracted =
            !annotations.is_empty() || matches!(q.p.current, Token::Word("requires" | "ensures"));
        let contracts = q.contracts(&mut params, result, main, &annotations)?;
        let end_delimited = if q.p.take(Token::Punct(b'{'))? {
            false
        } else if q.pair(b':')? {
            true
        } else if q.p.current == Token::Word("begin") {
            if contracted && !q.p.newline_before_current {
                return Err("E_SYNTAX: contracted begin must start on a later line".into());
            }
            q.p.next()?;
            true
        } else {
            return Err("E_SYNTAX: expected verified callable body opener".into());
        };
        if !strict && q.p.current == Token::Word("let") {
            return Err("E_REFINEMENT_BODY: mutable binding not admitted".into());
        }
        q.return_proof = (contracts, params.clone());
        let value = q.sequence(Vec::new(), 0, None)?;
        if main {
            Quantities::scalar(&value)?;
        }
        Quantities::boundary(result, &value, "E_REFINEMENT_RETURN")?;
        q.p.expect(if end_delimited {
            Token::Word("end")
        } else {
            Token::Punct(b'}')
        })?;
        validate_ast_depth(&value.expr)?;
        if main {
            q.p.expect(Token::End)?;
            return Ok(Program {
                parameters: Vec::new(),
                locals: q.locals,
                result: value.expr,
                trace_steps: Vec::new(),
            });
        }
        q.helpers.push((
            name,
            Helper {
                params,
                result,
                locals: std::mem::take(&mut q.locals),
                body: value.expr,
            },
        ));
    }
}
