//! `Future.all(fs)`, `Future.settle(f)`, `f.map(g)` and `f.flat_map(g)`. Their bodies
//! are shared Atto functions in `std/future_with`; this has the three operations
//! that those need from the runtime, and `Err(#cancelled)`.
use super::*;

/// The code of the error that `#cancelled` stands for. No program can give an error a
/// code, so only `std/future_with` makes one.
pub(super) const CANCELLED: i64 = 0x7fff_0001;
const SYMBOL: &str = "cancelled";
/// The functions that `Future.` has besides the methods.
const STATIC: [&str; 2] = ["all", "settle"];
pub(super) const NAME: &str = "Future";

/// What one side of a comparison with a `Result` is written as.
enum Written<'a> {
    Cancelled,
    /// `Ok(7)`: a value that is there without work, so that it does not matter
    /// whether it is looked at.
    Ok(&'a Expr),
}
fn written(expr: &Expr) -> Option<Written<'_>> {
    let Expr::Call(callee, args) = expr else {
        return None;
    };
    let (Expr::Name(name), [value]) = (callee.as_ref(), args.as_slice()) else {
        return None;
    };
    match (name.as_str(), value) {
        ("Err", Expr::Symbol(symbol)) if symbol == SYMBOL => Some(Written::Cancelled),
        ("Ok", Expr::Int(_) | Expr::Text(_) | Expr::Bool(_) | Expr::Double(_) | Expr::Name(_)) => {
            Some(Written::Ok(value))
        }
        _ => None,
    }
}
/// `outcome == Err(#cancelled)`, `outcome == Ok(7)` and the same with `!=`.
pub(super) fn compared(op: &str, left: Expr, right: Expr) -> Expr {
    let test = match op {
        "==" | "eq" => "==",
        "!=" | "neq" => "!=",
        _ => return Expr::Binary(op.into(), Box::new(left), Box::new(right)),
    };
    let inside = Expr::Name("$inside".into());
    let (case, other, found, wanted) = match written(&right) {
        Some(Written::Cancelled) => {
            let code = Expr::Member(Box::new(inside), "code".into());
            ("Err", "Ok", code, Expr::Int(CANCELLED))
        }
        Some(Written::Ok(value)) => ("Ok", "Err", inside, value.clone()),
        None => return Expr::Binary(op.into(), Box::new(left), Box::new(right)),
    };
    let same = Expr::Binary(test.into(), Box::new(found), Box::new(wanted));
    let arms = vec![
        (enums::Pattern::single(case, Some("$inside".into())), same),
        (
            enums::Pattern::single(other, Some("$other".into())),
            Expr::Bool(test == "!="),
        ),
    ];
    Expr::Match(None, Box::new(left), arms)
}
/// The Futures that `Future.all(fs)` and `Future.settle(f)` get are used up.
pub(super) fn takes_argument(callee: &Expr, arguments: &mut [Expr]) {
    if let (Expr::Member(receiver, name), [argument]) = (callee, arguments)
        && matches!(receiver.as_ref(), Expr::Name(future) if future == NAME)
        && STATIC.contains(&name.as_str())
        && matches!(argument, Expr::Name(_) | Expr::Member(..))
    {
        let value = std::mem::replace(argument, Expr::Int(0));
        *argument = Expr::Prefix("take!".into(), Box::new(value));
    }
}

impl Parser {
    /// Whether the file has `Future.all(` or `Future.settle(`.
    pub(super) fn calls_futures(&self) -> bool {
        self.tokens
            .windows(3)
            .any(|next| next[0] == NAME && next[1] == "." && STATIC.contains(&next[2].as_str()))
    }
}

impl Checker<'_> {
    /// `ch.is_closed()`: also true while values are left in it.
    pub(super) fn channel_is_closed(
        &mut self,
        channel: TypedValue,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        if self.state_guard.is_some() || !args.is_empty() {
            return Err(error(
                "Channel.is_closed requires no arguments outside critical guard",
            ));
        }
        self.uses_futures = true;
        Ok(self.cli_value(Ty::Bool, CliOp::ChannelIsClosed, vec![channel.value]))
    }
    /// `#cancelled` where an error is expected.
    pub(super) fn cancelled_error(&self, expr: &Expr, expected: Option<Ty>) -> Option<TypedValue> {
        if expected != Some(Ty::Error) || !matches!(expr, Expr::Symbol(name) if name == SYMBOL) {
            return None;
        }
        let message = Value::Text("the Future was cancelled".into());
        let error = Value::Product(ERROR_SCHEMA, vec![Value::Int(CANCELLED), message]);
        Some(TypedValue::owned(Ty::Error, error))
    }
    /// `runtime.watch(fs)`, `runtime.state(f)` and `runtime.end_cancelled()` in `std/future_with`.
    pub(super) fn future_operation(
        &mut self,
        scope: &mut Scope,
        callee: &Expr,
        args: &[Expr],
    ) -> Result<Option<TypedValue>, String> {
        let Expr::Member(receiver, name) = callee else {
            return Ok(None);
        };
        let unit = &self.declarations.units[self.signature.unit];
        if !unit.built_in || !matches!(receiver.as_ref(), Expr::Name(name) if name == "runtime") {
            return Ok(None);
        }
        self.uses_futures = true;
        self.uses_arrays = true;
        Ok(Some(match (name.as_str(), args) {
            ("watch", [futures]) => {
                let futures = self.expression(scope, futures)?;
                let many = matches!(futures.ty, Ty::Array(_));
                let Ty::Future(number) = self.declarations.future_type(Ty::Int) else {
                    unreachable!()
                };
                let op = CliOp::FutureWatch(many);
                self.cli_value(Ty::TaskFuture(number), op, vec![futures.value])
            }
            ("state", [future]) => {
                let future = self.expression(scope, future)?;
                self.cli_value(Ty::Int, CliOp::FutureState, vec![future.value])
            }
            ("end_cancelled", []) => self.cli_value(Ty::Void, CliOp::EndCancelled, vec![]),
            _ => return Err(error("unknown runtime operation")),
        }))
    }
}
