//! Conservative intervals for the same parsed unary i32 program. No unchecked emission.
use super::{Cond, Expr, Program, Result};
use cranelift_codegen::ir::condcodes::IntCC;
use std::collections::BTreeMap;

const MIN: i64 = i32::MIN as i64;
const MAX: i64 = i32::MAX as i64;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Range {
    lo: i64,
    hi: i64,
}
type Env = BTreeMap<String, Range>;
type Path = Option<Env>;
fn denied() -> String {
    "E_CHECKED_I32_UNPROVEN: arithmetic may overflow".into()
}
impl Range {
    fn checked(lo: i64, hi: i64) -> Result<Self> {
        if lo < MIN || hi > MAX || lo > hi {
            Err(denied())
        } else {
            Ok(Self { lo, hi })
        }
    }
    fn singleton(self) -> Option<i64> {
        (self.lo == self.hi).then_some(self.lo)
    }
}
fn range(e: &Expr, env: &Env) -> Result<Range> {
    match e {
        Expr::Const(v) => Range::checked(i64::from(*v), i64::from(*v)),
        Expr::Name(n) => env.get(n).copied().ok_or_else(denied),
        Expr::Neg(e) => {
            let a = range(e, env)?;
            Range::checked(-a.hi, -a.lo)
        }
        Expr::Binary(op, a, b) => {
            let a = range(a, env)?;
            let b = range(b, env)?;
            match op {
                b'+' => Range::checked(a.lo + b.lo, a.hi + b.hi),
                b'-' => Range::checked(a.lo - b.hi, a.hi - b.lo),
                b'*' => {
                    let p = [a.lo * b.lo, a.lo * b.hi, a.hi * b.lo, a.hi * b.hi];
                    Range::checked(*p.iter().min().unwrap(), *p.iter().max().unwrap())
                }
                _ => Err(denied()),
            }
        }
    }
}
fn reverse(cc: IntCC) -> Result<IntCC> {
    Ok(match cc {
        IntCC::SignedLessThan => IntCC::SignedGreaterThan,
        IntCC::SignedLessThanOrEqual => IntCC::SignedGreaterThanOrEqual,
        IntCC::SignedGreaterThan => IntCC::SignedLessThan,
        IntCC::SignedGreaterThanOrEqual => IntCC::SignedLessThanOrEqual,
        IntCC::Equal | IntCC::NotEqual => cc,
        _ => return Err(denied()),
    })
}
fn flip(cc: IntCC) -> Result<IntCC> {
    Ok(match cc {
        IntCC::SignedLessThan => IntCC::SignedGreaterThanOrEqual,
        IntCC::SignedLessThanOrEqual => IntCC::SignedGreaterThan,
        IntCC::SignedGreaterThan => IntCC::SignedLessThanOrEqual,
        IntCC::SignedGreaterThanOrEqual => IntCC::SignedLessThan,
        IntCC::Equal => IntCC::NotEqual,
        IntCC::NotEqual => IntCC::Equal,
        _ => return Err(denied()),
    })
}
fn restrict(mut env: Env, name: &str, cc: IntCC, k: i64) -> Result<Path> {
    let r = env.get_mut(name).ok_or_else(denied)?;
    match cc {
        IntCC::SignedLessThan => r.hi = r.hi.min(k - 1),
        IntCC::SignedLessThanOrEqual => r.hi = r.hi.min(k),
        IntCC::SignedGreaterThan => r.lo = r.lo.max(k + 1),
        IntCC::SignedGreaterThanOrEqual => r.lo = r.lo.max(k),
        IntCC::Equal => {
            r.lo = r.lo.max(k);
            r.hi = r.hi.min(k);
        }
        IntCC::NotEqual => {
            if r.lo == k {
                r.lo += 1;
            } else if r.hi == k {
                r.hi -= 1;
            }
        }
        _ => return Err(denied()),
    }
    Ok((r.lo <= r.hi).then_some(env))
}
fn possible(a: Range, cc: IntCC, b: Range) -> Result<bool> {
    Ok(match cc {
        IntCC::SignedLessThan => a.lo < b.hi,
        IntCC::SignedLessThanOrEqual => a.lo <= b.hi,
        IntCC::SignedGreaterThan => a.hi > b.lo,
        IntCC::SignedGreaterThanOrEqual => a.hi >= b.lo,
        IntCC::Equal => a.lo <= b.hi && b.lo <= a.hi,
        IntCC::NotEqual => !(a.singleton().is_some() && a.singleton() == b.singleton()),
        _ => return Err(denied()),
    })
}
fn atomic(env: &Env, a: &Expr, cc: IntCC, b: &Expr, ar: Range, br: Range) -> Result<Path> {
    if !possible(ar, cc, br)? {
        return Ok(None);
    }
    if let (Expr::Name(n), Some(k)) = (a, br.singleton()) {
        return restrict(env.clone(), n, cc, k);
    }
    if let (Some(k), Expr::Name(n)) = (ar.singleton(), b) {
        return restrict(env.clone(), n, reverse(cc)?, k);
    }
    Ok(Some(env.clone()))
}
fn join(a: Path, b: Path) -> Result<Path> {
    match (a, b) {
        (None, p) | (p, None) => Ok(p),
        (Some(mut a), Some(b)) => {
            if a.len() != b.len() {
                return Err(denied());
            }
            for (n, r) in &mut a {
                let s = b.get(n).ok_or_else(denied)?;
                r.lo = r.lo.min(s.lo);
                r.hi = r.hi.max(s.hi);
            }
            Ok(Some(a))
        }
    }
}
fn paths(c: &Cond, env: Path) -> Result<(Path, Path)> {
    let Some(env) = env else {
        return Ok((None, None));
    };
    match c {
        Cond::Compare(cc, a, b) => {
            let ar = range(a, &env)?;
            let br = range(b, &env)?;
            Ok((
                atomic(&env, a, *cc, b, ar, br)?,
                atomic(&env, a, flip(*cc)?, b, ar, br)?,
            ))
        }
        Cond::And(a, b) => {
            let (at, af) = paths(a, Some(env))?;
            let (bt, bf) = paths(b, at)?;
            Ok((bt, join(af, bf)?))
        }
        Cond::Or(a, b) => {
            let (at, af) = paths(a, Some(env))?;
            let (bt, bf) = paths(b, af)?;
            Ok((join(at, bt)?, bf))
        }
    }
}
pub(super) fn admit(p: &Program) -> Result<()> {
    let mut env = Env::from([(p.param.clone(), Range { lo: MIN, hi: MAX })]);
    for (n, e) in &p.locals {
        let r = range(e, &env)?;
        env.insert(n.clone(), r);
    }
    if let Some((c, e)) = &p.guard {
        let (yes, no) = paths(c, Some(env))?;
        if let Some(env) = yes {
            range(e, &env)?;
        }
        if let Some(env) = no {
            range(&p.tail, &env)?;
        }
    } else {
        range(&p.tail, &env)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concrete_guard_paths_are_contained() {
        let ops = [
            IntCC::SignedLessThan,
            IntCC::SignedLessThanOrEqual,
            IntCC::SignedGreaterThan,
            IntCC::SignedGreaterThanOrEqual,
            IntCC::Equal,
            IntCC::NotEqual,
        ];
        let concrete = |a, op, b| match op {
            IntCC::SignedLessThan => a < b,
            IntCC::SignedLessThanOrEqual => a <= b,
            IntCC::SignedGreaterThan => a > b,
            IntCC::SignedGreaterThanOrEqual => a >= b,
            IntCC::Equal => a == b,
            IntCC::NotEqual => a != b,
            _ => unreachable!(),
        };
        let mut comparisons = 0;
        for start in [MIN, -2, MAX - 4] {
            for lo in start..=start + 4 {
                for hi in lo..=start + 4 {
                    for k in [MIN, MIN + 1, -1, 0, 1, MAX - 1, MAX] {
                        for op in ops {
                            for reversed in [false, true] {
                                let env = Env::from([("x".into(), Range { lo, hi })]);
                                let x = Expr::Name("x".into());
                                let k_expr = Expr::Const(k as i32);
                                let c = if reversed {
                                    Cond::Compare(op, k_expr, x)
                                } else {
                                    Cond::Compare(op, x, k_expr)
                                };
                                let (yes, no) = paths(&c, Some(env)).unwrap();
                                for x in lo..=hi {
                                    let truth = if reversed {
                                        concrete(k, op, x)
                                    } else {
                                        concrete(x, op, k)
                                    };
                                    let selected = if truth { &yes } else { &no };
                                    let r = selected.as_ref().unwrap()["x"];
                                    assert!(r.lo <= x && x <= r.hi);
                                    comparisons += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(comparisons, 8820);
    }
}
