//! `try … end` gives a value and `do try … end` is the statement (atto-spec
//! try-value-form-v1). `try { … }` stays a statement.
//!
//! A `try` value is the `try` statement whose bodies end in `Stmt::Give`. Each
//! of those writes the same hidden local, which is read once the statement,
//! with its `finally`, is done.
use super::*;

/// How a `try` is written, which decides what its bodies look like.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Form {
    /// `try { … } catch (e) { … }`
    Braces,
    /// `do try … catch (e) … end`
    Keywords,
    /// `try … catch (e) … end`, where every body ends in a value or a failure.
    Value,
}
fn refuse(what: &str) -> String {
    error(format!("E_TRY_VALUE: {what}"))
}
const LEAVES: &str =
    "'return' may only stand at the end of a try value; write 'do try … end' to leave the function";

/// Whether a `break` or `continue` in `body` acts on a loop around it.
fn jumps(body: &[Stmt]) -> bool {
    body.iter().any(|statement| match statement {
        Stmt::Break | Stmt::Continue => true,
        Stmt::If(_, yes, no) | Stmt::Try(yes, _, no) => jumps(yes) || jumps(no),
        Stmt::Protect(body, cleanup) => jumps(body) || jumps(&cleanup.body),
        Stmt::TaskScope(body) | Stmt::Callback(_, body) => jumps(body),
        Stmt::ActorMatch(_, arms) => arms.iter().any(|arm| jumps(&arm.2)),
        Stmt::TryWriteMatch(_, arms) => arms.iter().any(|arm| jumps(&arm.2)),
        Stmt::EnumMatch(_, arms) => arms.iter().any(|arm| jumps(&arm.1)),
        _ => false,
    })
}
/// Every expression that gives the value of the `try` in `body`.
fn results(body: &mut [Stmt], change: &mut impl FnMut(&mut Expr)) {
    match body.last_mut() {
        Some(Stmt::Give(value)) => change(value),
        Some(Stmt::If(_, yes, no) | Stmt::Try(yes, _, no)) => {
            results(yes, change);
            results(no, change);
        }
        Some(Stmt::Protect(body, _)) => results(body, change),
        _ => {}
    }
}
/// `return try … end`: each value is returned from where it is computed.
pub(super) fn returned(attempt: &[Stmt]) -> Expr {
    let mut attempt = attempt.to_vec();
    results(&mut attempt, &mut |value| {
        *value = Expr::Prefix("return".into(), Box::new(value.clone()));
    });
    Expr::Try(attempt)
}

/// A start hook sets each state field that has no declared value. It does not
/// look for that inside a `try` value.
pub(super) fn refuse_first_values(
    statement: &mut Stmt,
    state: &str,
    open: &HashMap<String, bool>,
) -> Result<(), String> {
    let stored = |place: &Expr| match place {
        Expr::Member(receiver, field)
            if open.contains_key(field)
                && matches!(receiver.as_ref(), Expr::Name(name) if name == state) =>
        {
            Err(refuse(&format!(
                "set {field} outside the try value; write 'set {state}.{field} <- try … end;'"
            )))
        }
        _ => Ok(()),
    };
    generics::walk_body(std::slice::from_mut(statement), &mut |node| match node {
        generics::Node::Expr(Expr::Try(attempt)) => {
            generics::walk_body(attempt, &mut |node| match node {
                generics::Node::Store(place, _) => stored(place),
                _ => Ok(()),
            })
        }
        _ => Ok(()),
    })
}
/// The `try` that `value` is, without the marks that the compiler puts on it.
fn whole_try(value: &mut Expr) -> Option<&mut Expr> {
    let marked = match value {
        Expr::Try(_) => false,
        Expr::Prefix(op, _) if matches!(op.as_str(), "return" | "lend") => true,
        _ => return None,
    };
    if !marked {
        return Some(value);
    }
    let Expr::Prefix(op, inner) = value else {
        unreachable!("a marked value")
    };
    if op == "return"
        && let Expr::Try(attempt) = inner.as_ref()
    {
        **inner = returned(attempt);
    }
    whole_try(inner)
}

impl Parser {
    /// Whether `try` here is one attempt at a channel, which opens no block.
    pub(super) fn at_attempt(&self) -> bool {
        self.peek() == "try"
            && self
                .tokens
                .get(self.at + 1)
                .is_some_and(|next| matches!(next.as_str(), "readch" | "writech" | "select"))
    }
    /// A statement that starts with `try` and is not `try { … }`.
    pub(super) fn bare_try(&self) -> bool {
        self.peek() == "try" && self.tokens.get(self.at + 1).is_none_or(|next| next != "{")
    }
    /// After the `do` of `do try … end`.
    pub(super) fn do_try(&mut self, head: usize, depth: usize) -> Result<Stmt, String> {
        if self.at_attempt() {
            return Err(refuse(
                "'try' before a channel word is one attempt that does not wait; start the body with 'do readch ch;' or 'do writech ch, v;'",
            ));
        }
        self.one_channel_word()?;
        self.need("try")?;
        if self.peek() == "{" {
            return Err(refuse("'do try' takes no braces; write 'do try … end'"));
        }
        let attempt = self.attempt(Form::Keywords, head, depth)?;
        self.eat(";");
        Ok(attempt)
    }
    /// After the `try` of a value.
    pub(super) fn try_value(&mut self, depth: usize) -> Result<Expr, String> {
        if self.peek() == "{" {
            return Err(refuse(
                "'try { … }' is a statement and gives no value; write 'try … end'",
            ));
        }
        let head = self.at - 1;
        let attempt = vec![self.attempt(Form::Value, head, depth)?];
        if mail::contains_return(&attempt) {
            return Err(refuse(LEAVES));
        }
        if jumps(&attempt) {
            return Err(refuse(
                "break and continue cannot leave a try value; write 'do try … end'",
            ));
        }
        Ok(Expr::Try(attempt))
    }
    /// After the word `try`. Coverage reports it at `head`.
    pub(super) fn attempt(
        &mut self,
        form: Form,
        head: usize,
        depth: usize,
    ) -> Result<Stmt, String> {
        let guarded = self.try_body(form, &["catch", "finally", "end"], depth)?;
        let mut protected = None;
        if self.peek() != "finally" {
            protected = Some(self.catches(guarded.clone(), form, head, depth)?);
        }
        let attempt = if self.eat("finally") {
            // A cleanup gives no value, whatever form the `try` has.
            let form = if form == Form::Value {
                Form::Keywords
            } else {
                form
            };
            let mut body = self.try_body(form, &["catch", "finally", "end"], depth)?;
            self.cover_block("cleanup", head, &mut body);
            Stmt::Protect(
                protected.map_or(guarded, |statement| vec![statement]),
                Cleanup {
                    captures: Vec::new(),
                    body,
                    suspends: true,
                    finally: true,
                },
            )
        } else {
            protected.expect("a try without finally has a catch")
        };
        if form != Form::Braces {
            self.need("end")?;
        }
        Ok(attempt)
    }
    /// The body of a `try`, a `catch` or a `finally`.
    pub(super) fn try_body(
        &mut self,
        form: Form,
        ends: &[&str],
        depth: usize,
    ) -> Result<Vec<Stmt>, String> {
        if form == Form::Braces {
            self.need("{")?;
            let body = self.statements(&["}"], depth + 1)?;
            self.need("}")?;
            return Ok(body);
        }
        if self.peek() == "{" {
            return Err(refuse("a try that closes with 'end' has no braces"));
        }
        self.gives_value = form == Form::Value;
        self.statements(ends, depth + 1)
    }
    /// The last statement of a body of a `try` value becomes its value.
    pub(super) fn end_in_value(body: &mut [Stmt]) -> Result<(), String> {
        let value = match body.last_mut() {
            // A `defer` protects the rest of the body, which ends in the value.
            Some(Stmt::Protect(rest, _)) if matches!(rest.last(), Some(Stmt::Give(_))) => {
                return Ok(());
            }
            Some(Stmt::Throw(_) | Stmt::Raise(_) | Stmt::Panic(_)) => return Ok(()),
            Some(Stmt::Eval(value)) => value.clone(),
            // `return p` gives up what the local owns, wherever the value goes.
            Some(Stmt::Return(Some(value))) => {
                Expr::Prefix("return".into(), Box::new(value.clone()))
            }
            _ => {
                return Err(refuse(
                    "this body of a try value ends without an expression; add one, or write 'do try … end' for the statement",
                ));
            }
        };
        *body.last_mut().expect("last statement") = Stmt::Give(value);
        if mail::contains_return(body) {
            return Err(refuse(LEAVES));
        }
        Ok(())
    }
    /// `match … end`, `if … fi` or `try … end` as the last expression of a body
    /// that gives a value. Anything else is read as a statement.
    pub(super) fn closing_value(
        &mut self,
        terminators: &[&str],
        depth: usize,
    ) -> Result<Option<Stmt>, String> {
        if self.bare_try() {
            let value = self.expr(0, depth + 1)?;
            self.eat(";");
            if !terminators.contains(&self.peek()) && matches!(value, Expr::Try(_)) {
                return Err(refuse(
                    "nothing uses the value of this try; write 'do try … end' for the statement",
                ));
            }
            return Ok(Some(Stmt::Eval(value)));
        }
        if !matches!(self.peek(), "match" | "if" | "ifnot" | "unless") {
            return Ok(None);
        }
        let start = self.at;
        let mark = self.cover_mark();
        if let Ok(value) = self.expr(0, depth + 1) {
            self.eat(";");
            if terminators.contains(&self.peek()) {
                return Ok(Some(Stmt::Eval(value)));
            }
        }
        self.at = start;
        self.cover_rewind(mark);
        Ok(None)
    }
}

/// The value of the `try` that is being checked.
pub(super) struct Given {
    /// From the context, or from the first body.
    ty: Option<Ty>,
    /// The hidden local, once a body has given a value.
    local: Option<Binding>,
}
impl Checker<'_> {
    /// `value` is the last expression of a body.
    pub(super) fn give(&mut self, scope: &mut Scope, value: &Expr) -> Result<Instruction, String> {
        let expected = self.given.last().expect("a try value").ty;
        let value = self.expression_expected(scope, value, expected)?;
        let ty = expected.unwrap_or(value.ty);
        if value.ty == Ty::Void {
            return Err(error("E_TYPE: a body of a try value gives void"));
        }
        if value.ty != ty {
            return Err(error(
                "E_TYPE: the bodies of a try value have different types",
            ));
        }
        let value = self.share_copy_sum(value).expect(ty, ty.owner())?;
        let known = self.given.last().and_then(|given| given.local.clone());
        let local = match known {
            Some(local) => local,
            None => {
                // The graph learns about it where the bodies have joined.
                let audit = self.audit.take();
                let (mut hidden, name) = (Scope::new(), format!("$try{}", self.locals));
                let access = if ty.owner() {
                    Access::Own
                } else {
                    Access::Copy
                };
                let bound = self.bind(
                    &mut hidden,
                    name.clone(),
                    ty,
                    access,
                    BindingFlavor::Read,
                    None,
                );
                self.audit = audit;
                bound?;
                hidden.remove(&name).expect("hidden local")
            }
        };
        let index = local.index;
        let given = self.given.last_mut().expect("a try value");
        (given.ty, given.local) = (Some(ty), Some(local));
        Ok(Instruction::Let(index, value))
    }
    /// Runs `attempt`. The local that it returns then holds the value.
    fn run_try(
        &mut self,
        scope: &mut Scope,
        attempt: &[Stmt],
        expected: Option<Ty>,
    ) -> Result<(Vec<Instruction>, Binding), String> {
        if self.state_guard.is_some() {
            return Err(refuse(
                "a try value cannot stand inside critical state code; compute it before",
            ));
        }
        if let Some(audit) = &mut self.audit
            && audit.pending() > 0
        {
            audit.unsupported("statements inside an argument outside ownership graph profile");
        }
        self.given.push(Given {
            ty: expected,
            local: None,
        });
        let checked = self.nested_statements(scope, attempt);
        let given = self.given.pop().expect("a try value");
        let (code, _) = checked?;
        let local = given
            .local
            .ok_or_else(|| refuse("no body of this try gives a value"))?;
        if let Some(audit) = &mut self.audit {
            audit.bind(local.index, local.ty, local.access, None, false);
        }
        Ok((code, local))
    }
    pub(super) fn try_expression(
        &mut self,
        scope: &mut Scope,
        attempt: &[Stmt],
        expected: Option<Ty>,
    ) -> Result<TypedValue, String> {
        let (code, local) = self.run_try(scope, attempt, expected)?;
        let value = Value::Block(code, Box::new(Value::Local(local.index)));
        if !local.ty.owner() {
            return Ok(TypedValue::plain(local.ty, value));
        }
        if let Some(audit) = &mut self.audit {
            audit.hand_over(local.index);
        }
        Ok(TypedValue::owned(local.ty, value))
    }
    /// When the whole value of `statement` is a `try`, runs that before the
    /// statement, where its bodies may also wait.
    pub(super) fn try_statement(
        &mut self,
        scope: &mut Scope,
        statement: &mut Stmt,
        code: &mut Vec<Instruction>,
    ) -> Result<bool, String> {
        let (value, expected) = match statement {
            Stmt::Let(_, annotation, value, _) => {
                let annotation = annotation
                    .as_ref()
                    .map(|ty| self.declarations.resolve_type(self.signature.unit, ty))
                    .transpose()?;
                (value, annotation)
            }
            Stmt::Set(Expr::Name(name), value) => {
                let target = scope.get(name).map(|binding| binding.ty);
                (value, target)
            }
            Stmt::Eval(value) => (value, None),
            Stmt::Give(value) => (value, self.given.last().and_then(|given| given.ty)),
            Stmt::Return(Some(value)) if self.signature.named_lifetime.is_none() => {
                if let Expr::Try(attempt) = value {
                    *value = returned(attempt);
                }
                (value, Some(self.signature.result))
            }
            _ => return Ok(false),
        };
        self.try_first(scope, value, expected, code)
    }
    /// `value` then names the result.
    fn try_first(
        &mut self,
        scope: &mut Scope,
        value: &mut Expr,
        expected: Option<Ty>,
        code: &mut Vec<Instruction>,
    ) -> Result<bool, String> {
        let Some(place) = whole_try(value) else {
            return Ok(false);
        };
        let Expr::Try(attempt) = &*place else {
            unreachable!("a try value")
        };
        let (before, local) = self.run_try(scope, attempt, expected)?;
        code.extend(before);
        let name = format!("$try{}", local.index);
        let owner = local.ty.owner();
        scope.insert(name.clone(), local);
        *place = Expr::Name(name);
        if owner {
            *place = Expr::Prefix("take!".into(), Box::new(place.clone()));
        }
        Ok(true)
    }
}
