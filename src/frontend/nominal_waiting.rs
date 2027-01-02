//! Interface methods that wait: `susp read(): int;` in an interface.
//!
//! Waiting is part of the contract, so a class declares the method with `susp`
//! exactly when the interface does. A call is awaited where it is made. With
//! one class it is a call of that class's method. With several, the schema of
//! the object chooses, as it does for a call that was kept (`nominal_held`).
use super::*;

pub(super) const CHANGING_LOAN: &str =
    "E_LOAN_SUSPEND: exclusive call loan cannot cross suspension";

pub(super) fn differs(class: &str, method: &str, interface_waits: bool) -> String {
    if interface_waits {
        format!("E_INTERFACE: {class}.{method} has to be declared with susp, as in its interface")
    } else {
        format!("E_INTERFACE: {class}.{method} suspends, but its interface does not say so")
    }
}

fn suspends(value: &Value) -> bool {
    match value {
        Value::Await(..)
        | Value::TrapAwait(..)
        | Value::CliStaticSelect(..)
        | Value::CliMixedSelect(..) => true,
        Value::TrapCall(_, _, value) | Value::TrapFlat(_, value) => suspends(value),
        _ => false,
    }
}

/// Whether `callee` comes back without waiting, although it is declared with `susp`.
/// Then nobody else runs during the call, and it may change what it is lent. This
/// knows only simple statements and calls of ordinary functions. All else may wait.
pub(super) fn never_waits(declarations: &Declarations, callee: &Signature) -> bool {
    let all = |values: &[Expr]| {
        values
            .iter()
            .all(|value| gives_at_once(declarations, callee, value))
    };
    runs_at_once(&callee.body, &|value| all(std::slice::from_ref(value)))
}
fn runs_at_once(body: &[Stmt], value: &dyn Fn(&Expr) -> bool) -> bool {
    body.iter().all(|statement| match statement {
        Stmt::Let(_, _, from, _)
        | Stmt::TupleLet(_, from, _)
        | Stmt::Panic(from)
        | Stmt::Throw(from)
        | Stmt::Raise(from)
        | Stmt::Return(Some(from))
        | Stmt::Eval(from) => value(from),
        Stmt::Set(place, from) => value(place) && value(from),
        Stmt::If(condition, yes, no) => {
            value(condition) && runs_at_once(yes, value) && runs_at_once(no, value)
        }
        Stmt::Return(None) => true,
        _ => false,
    })
}
fn gives_at_once(declarations: &Declarations, caller: &Signature, value: &Expr) -> bool {
    let at_once = |value: &Expr| gives_at_once(declarations, caller, value);
    let ordinary = |index: Option<&usize>| {
        index.is_some_and(|index| {
            let called = &declarations.functions[*index];
            !called.suspends && !called.routine
        })
    };
    match value {
        Expr::Int(_) | Expr::Double(_) | Expr::Bool(_) | Expr::Text(_) | Expr::Name(_) => true,
        Expr::Member(of, _) => at_once(of),
        Expr::Prefix(word, of) => {
            matches!(word.as_str(), "!" | "-" | "take!" | "borrow!" | "copy!") && at_once(of)
        }
        Expr::Binary(_, left, right) | Expr::Index(left, right) => at_once(left) && at_once(right),
        Expr::New(_, arguments) => arguments.iter().all(at_once),
        Expr::Call(callee, arguments) => {
            let count = arguments.len();
            let known = match callee.as_ref() {
                Expr::Name(name) => {
                    let key = (caller.unit, name.clone(), count);
                    ordinary(declarations.function_names.get(&key))
                }
                Expr::Member(of, name) if matches!(of.as_ref(), Expr::Name(of) if of == "self") => {
                    caller.owner.is_some_and(|class| {
                        let key = (class, name.clone(), count);
                        ordinary(declarations.method_names.get(&key))
                    })
                }
                _ => false,
            };
            known && arguments.iter().all(at_once)
        }
        _ => false,
    }
}

impl Checker<'_> {
    /// Whether `method` may be called here with `args`.
    pub(super) fn may_wait(
        &self,
        method: &str,
        contract: &InterfaceMethod,
        args: &[Expr],
        immediately_awaited: bool,
    ) -> Result<(), String> {
        if !immediately_awaited {
            return Err(error(format!(
                "E_HELD_CALL: {method} suspends and is called through an interface; \
                 write `await` before the call"
            )));
        }
        if self.state_guard.is_some() {
            return Err(error("suspending helper in state guard"));
        }
        if !self.can_suspend() {
            return Err(error("suspending call requires suspendable owner"));
        }
        let changes = |(formal, arg): (&Formal, &Expr)| {
            formal.ty.owner() && formal.loan_for(arg) == Loan::BorrowMut
        };
        if contract.receiver_mut || contract.params.iter().zip(args).any(changes) {
            return Err(error(CHANGING_LOAN));
        }
        if args.iter().any(|arg| matches!(arg, Expr::NamedArg(..))) {
            return Err(error(
                "named arguments require an ordinary synchronous call",
            ));
        }
        function::stays_here(contract.result)
    }
    /// The call of an interface method that waits, for the `await` around it.
    pub(super) fn waiting_call(
        &mut self,
        result: Ty,
        receiver: TypedValue,
        (params, arguments): (&[Formal], Vec<Value>),
        targets: &[(usize, usize)],
    ) -> Result<TypedValue, String> {
        let Ty::Future(id) = self.declarations.future_type(result) else {
            unreachable!()
        };
        self.uses_cli = true;
        if let [(_, function)] = targets {
            let all = std::iter::once(receiver.value).chain(arguments).collect();
            let call = Value::SuspCall(*function, all);
            return Ok(TypedValue::owned(Ty::CallFuture(id), call));
        }
        self.uses_dispatch = true;
        if arguments.iter().any(suspends) {
            return Err(error(
                "E_CLI_ARGUMENT_CONTINUATION: bind the suspending argument to a local first",
            ));
        }
        // Each class has its own frame, so the values wait in locals until the
        // class is known.
        let mut keep = |ty: Ty| {
            if self.locals >= MAX_LOCALS {
                return Err(error("interface call local limit"));
            }
            self.locals += 1;
            self.local_types.push(ty);
            Ok(self.locals - 1)
        };
        let object = keep(receiver.ty)?;
        let found = keep(receiver.ty)?;
        let mut code = vec![Instruction::Let(object, receiver.value)];
        let mut all = vec![Value::Local(found)];
        for (formal, argument) in params.iter().zip(arguments) {
            let local = keep(formal.ty)?;
            code.push(Instruction::Let(local, argument));
            all.push(Value::Local(local));
        }
        let calls = targets
            .iter()
            .map(|(class, function)| (*class as i64 + 1, *function, all.clone()))
            .collect();
        let from = Value::Block(code, Box::new(Value::Local(object)));
        let call = Value::HeldAwait(Box::new(from), found, calls);
        Ok(TypedValue::owned(Ty::CallFuture(id), call))
    }

    pub(super) fn declares_function(&self, name: &str, arguments: usize) -> bool {
        let key = (self.signature.unit, name.to_owned(), arguments);
        self.declarations.function_names.contains_key(&key)
            || self.declarations.generic_borrows.contains_key(&key)
    }

    /// `sleep(...)` outside an actor, which is `process.sleep_async(milliseconds)`.
    pub(super) fn plain_sleep(
        &mut self,
        scope: &mut Scope,
        milliseconds: Expr,
    ) -> Result<TypedValue, String> {
        if !self.can_suspend() || self.state_guard.is_some() {
            return Err(error(
                "sleep requires a function that can suspend, outside critical state",
            ));
        }
        let sleep = Expr::Member(Box::new(Expr::Name("process".into())), "sleep_async".into());
        self.expression(scope, &Expr::Call(Box::new(sleep), vec![milliseconds]))
    }
}
