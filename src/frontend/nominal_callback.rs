//! Callbacks with their parameters inside the braces, and the outcome callbacks of
//! `do readch` and `do writech` (atto-spec decisions/2027-01-02-brace-callback-results.md
//! and decisions/2027-01-02-channel-words.md).
//!
//! `{ |err|: void -> … }` is `|err|: void -> { … }` with its head inside the braces.
//!
//! `do readch ch, { err -> … } { val -> … }` starts the read at once, like `nb readch`.
//! A task of its own then waits for the end and runs one of the two blocks, so the
//! code after the statement goes on first.
use super::*;
use function::LambdaSyntax;

/// Built-in types that can stand before `::` without angle brackets. No
/// expression starts with one, so `{ n -> int :: n + 1 }` has one reading.
const WORDS: &[&str] = &[
    "void", "int", "bool", "string", "double", "float", "i8", "i16", "i32", "i64", "int64", "u8",
    "u16", "u32", "u64", "f32", "f64",
];
/// Names that a program cannot write, for what a callback gets.
const GIVEN: &str = "$given";
const IGNORED: &str = "$ignored";

fn head(what: &str) -> String {
    error(format!("E_LAMBDA_HEAD: {what}"))
}
/// The value that a body ends in becomes what it returns, in every branch.
fn return_the_value(body: &mut [Stmt]) {
    match body.last_mut() {
        Some(last @ Stmt::Give(_)) => {
            let Stmt::Give(value) = std::mem::replace(last, Stmt::Break) else {
                unreachable!("a given value")
            };
            *last = Stmt::Return(Some(value));
        }
        Some(Stmt::If(_, yes, no) | Stmt::Try(yes, _, no)) => {
            return_the_value(yes);
            return_the_value(no);
        }
        Some(Stmt::Protect(body, _)) => return_the_value(body),
        _ => {}
    }
}
/// Puts a type in an open slot. One that is there already has to be the same.
fn agree(slot: &mut Option<TypeSyntax>, ty: TypeSyntax, what: &str) -> Result<(), String> {
    if let Some(written) = slot
        && format!("{written:?}") != format!("{ty:?}")
    {
        return Err(error(format!(
            "E_LAMBDA_RESULT: type mismatch: {what} is written as two different types"
        )));
    }
    *slot = Some(ty);
    Ok(())
}
fn is_void(ty: &TypeSyntax) -> bool {
    ty.name.as_slice() == ["void"] && ty.args.is_empty()
}

impl Parser {
    /// Whether the braces at `at` start with the parameters of a callback.
    pub(super) fn brace_head_at(&self, at: usize) -> bool {
        let token = |at: usize| self.tokens.get(at).map_or("<eof>", String::as_str);
        if token(at) != "{" {
            return false;
        }
        match token(at + 1) {
            "->" | "||" => true,
            // `{|name = 1|}` is a record, so look behind the second bar.
            "|" => {
                let close = (at + 2..self.tokens.len()).find(|&at| token(at) == "|");
                close.is_some_and(|at| matches!(token(at + 1), "->" | ":"))
            }
            _ => token(at + 2) == "->",
        }
    }
    /// The parameters after the opening brace, without the arrow.
    pub(super) fn brace_params(&mut self) -> Result<Vec<(Option<TypeSyntax>, String)>, String> {
        if self.peek() == "->" {
            return Ok(Vec::new());
        }
        if self.eat("|") {
            return self.pipe_params();
        }
        if self.peek() == "||" {
            return Err(head("without parameters, write { -> … }"));
        }
        let at = self.at;
        let name = self.parameter_name()?;
        self.names_parameter(at, &name);
        Ok(vec![(None, name)])
    }
    /// The name of a lambda parameter. `val` is one here, as in `{ val -> … }`.
    pub(super) fn parameter_name(&mut self) -> Result<String, String> {
        if self.eat("val") {
            return Ok("val".into());
        }
        self.name()
    }
    /// Whether `val` is the parameter with that name, and not the start of a binding.
    pub(super) fn at_val_parameter(&self) -> bool {
        let next = self.peek_at(self.at + 1);
        self.val_parameters > 0
            && self.peek() == "val"
            && !next.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
    }
    /// Whether a statement starts with a use of that parameter, as in `val.close();`.
    /// `val .(int, int) pair = …` is a binding.
    pub(super) fn val_parameter_statement(&self) -> bool {
        self.at_val_parameter()
            && self.peek_at(self.at + 1) == "."
            && self.peek_at(self.at + 2) != "("
    }
    /// `void ::`, `int ::` or `<User> ::` after the arrow of a brace callback. Tells
    /// whether it is there.
    pub(super) fn body_result(&mut self, result: &mut Option<TypeSyntax>) -> Result<bool, String> {
        let bare = WORDS.contains(&self.peek()) && self.at_tokens_after(1, &[":", ":"]);
        if !bare && self.peek() != "<" {
            return Ok(false);
        }
        let angled = self.eat("<");
        let ty = self.ty(0)?;
        if angled {
            self.need(">")?;
        }
        self.need(":")?;
        self.need(":")?;
        agree(result, ty, "the result")?;
        Ok(true)
    }
    /// The statements of a callback up to its closing brace. After `::` the last
    /// expression is the result, as in every `::` body.
    pub(super) fn callback_body(
        &mut self,
        result: Option<&TypeSyntax>,
        implicit: bool,
        depth: usize,
    ) -> Result<Vec<Stmt>, String> {
        // A last `^ v;` is as good as the value alone.
        let value = implicit && !result.is_some_and(is_void);
        self.gives_value = value;
        let mut body = self.statements(&["}"], depth + 1)?;
        self.need("}")?;
        if value {
            return_the_value(&mut body);
        }
        Ok(body)
    }
    /// `as Fnc<(void)>` gives only the result, and the parameters keep the types
    /// they get from the context. Any other function type gives both.
    pub(super) fn callback_cast(&mut self, lambda: &mut LambdaSyntax) -> Result<(), String> {
        let refuse = |what: &str| Err(error(format!("E_LAMBDA_CAST: {what}")));
        self.need("as")?;
        let start = self.at;
        let mut only = None;
        if self.eat("Fnc") && self.eat("<") && self.eat("(") {
            only = self.ty(0).ok().filter(|_| self.eat(")") && self.eat(">"));
        }
        let (result, params) = if let Some(result) = only {
            (result, None)
        } else {
            self.at = start;
            let ty = self.ty(0)?;
            let Some((suspends, result, params)) = function::function_parts(ty) else {
                return refuse("'as' after a callback needs a function type, such as Fnc<(void)>");
            };
            if suspends != lambda.suspends {
                return refuse(if suspends {
                    "the type says susp, so write susp before the callback too"
                } else {
                    "'as' does not remove susp; write 'as susp …' or 'as Fnc<(T)>'"
                });
            }
            (result, Some(params))
        };
        agree(&mut lambda.result, result, "the result")?;
        let Some(params) = params else {
            return Ok(());
        };
        if params.is_empty() && !lambda.params.is_empty() {
            return refuse("this type has no parameters; to give only the result, write Fnc<(T)>");
        }
        if params.len() != lambda.params.len() {
            return refuse("arity mismatch: the type has another number of parameters");
        }
        for (slot, ty) in lambda.params.iter_mut().zip(params) {
            agree(&mut slot.0, ty, "a parameter")?;
        }
        Ok(())
    }

    /// After the `do` of `do readch ch` and `do writech ch, v`, with or without
    /// callbacks.
    pub(super) fn do_channel(&mut self, depth: usize) -> Result<Vec<Stmt>, String> {
        let write = self.peek() == "writech";
        let (plain, started) = if write {
            self.at += 1;
            let start = self.at;
            let channel = self.expr(0, 0)?;
            self.need(",")?;
            let middle = self.at;
            let value = self.expr(0, 0)?;
            self.names_written(start, middle);
            if self.peek() != "," {
                (Stmt::WriteChannel(channel, value), None)
            } else {
                let started = Expr::StartChannelWrite(Box::new(channel), Box::new(value));
                (Stmt::Cooperate, Some(started))
            }
        } else {
            let message = self.expr(0, depth + 1)?;
            match message {
                Expr::Prefix(op, channel) if op == "readch" && self.peek() == "," => (
                    Stmt::Cooperate,
                    Some(Expr::Prefix("nb readch".into(), channel)),
                ),
                message => (Stmt::Eval(message), None),
            }
        };
        let Some(started) = started else {
            self.need(";")?;
            return Ok(vec![plain]);
        };
        self.need(",")?;
        let pipes = self.peek_at(self.at + usize::from(self.peek() == "susp")) == "|";
        let failed = self.outcome(depth)?;
        let done = if self.eat(",") || (!pipes && self.peek() != ";" && self.at_lambda()) {
            if pipes != (self.peek_at(self.at + usize::from(self.peek() == "susp")) == "|") {
                return Err(head(
                    "write both callbacks of one 'do' with braces, or both with pipes",
                ));
            }
            Some(self.outcome(depth)?)
        } else {
            None
        };
        // A closing brace ends the statement. The type after `as` does not.
        if !self.eat(";") && self.peek_at(self.at - 1) != "}" {
            self.need(";")?;
        }
        let name = format!("$do{}", self.at);
        let done = match done {
            Some(done) => {
                if write {
                    done.takes_nothing()?;
                }
                done.arm("Ok")?
            }
            None => (enums::Pattern::single("Ok", Some("_".into())), Vec::new()),
        };
        let arms = vec![done, failed.arm("Err")?];
        let end = Expr::Prefix("await".into(), Box::new(Expr::Name(name.clone())));
        let end = Expr::Prefix("trap".into(), Box::new(end));
        let task = vec![Stmt::EnumMatch(end, arms)];
        Ok(vec![
            Stmt::Let(name, None, started, BindingFlavor::Read),
            Stmt::Eval(Expr::Task(Some(mail::void_type()), task)),
        ])
    }
    /// One callback of a `do` channel word.
    fn outcome(&mut self, depth: usize) -> Result<Outcome, String> {
        let brace = self.at + usize::from(self.peek() == "susp");
        if self.peek_at(brace) == "{" && !self.brace_head_at(brace) {
            return Err(head(if self.peek_at(brace + 2) == ":" {
                "'name: T' gives the parameter a type; for the result write { |name|: T -> … }"
            } else {
                "a callback starts with its parameter, as in { err -> … } or { |int val| -> … }"
            }));
        }
        if !self.at_lambda() {
            return Err(head("expected a callback, as in { err -> … }"));
        }
        let lambda = self.lambda_syntax(depth + 1)?;
        if lambda.params.len() != 1 {
            return Err(error(
                "E_CALLBACK_ARITY: arity mismatch: a callback of 'do' takes one parameter; write _ to ignore it",
            ));
        }
        if lambda.result.as_ref().is_some_and(|ty| !is_void(ty)) {
            return Err(error(
                "E_CALLBACK_RESULT: type mismatch: a callback of 'do' returns void",
            ));
        }
        Ok(Outcome(lambda))
    }
}

/// A checked callback of a `do` channel word.
struct Outcome(LambdaSyntax);
impl Outcome {
    /// A write has no value for its second block.
    fn takes_nothing(&self) -> Result<(), String> {
        if matches!(self.0.params.as_slice(), [(None, name)] if name == "_") {
            return Ok(());
        }
        Err(error(
            "E_CALLBACK_VALUE: a write gives no value; write { _ -> … }",
        ))
    }
    /// The arm that runs the block. What it gets moves into its parameter, so the
    /// block may keep an object while it waits.
    fn arm(self, variant: &str) -> Result<(enums::Pattern, Vec<Stmt>), String> {
        let LambdaSyntax {
            suspends,
            mut params,
            body,
            ..
        } = self.0;
        let (ty, name) = params.pop().expect("one parameter");
        // `|val| -> f(val)` gives the value of `f(val)`, and nobody takes it.
        if matches!(body.as_slice(), [Stmt::Return(Some(_))]) {
            return Err(error(
                "E_CALLBACK_RESULT: type mismatch: a callback of 'do' returns void; write its body in braces, without a value",
            ));
        }
        let ignored = name == "_" && ty.is_none();
        let given = if ignored { "_" } else { GIVEN };
        let mut run = Vec::new();
        if !ignored {
            let name = if name == "_" { IGNORED.into() } else { name };
            let owned = Expr::Prefix("take!".into(), Box::new(Expr::Name(given.into())));
            run.push(Stmt::Let(name, ty, owned, BindingFlavor::Read));
        }
        // What the block starts, such as another `do readch`, would be cancelled with
        // this task. The scope keeps the task until that has ended too.
        run.push(Stmt::TaskScope(vec![Stmt::Callback(suspends, body)]));
        Ok((enums::Pattern::single(variant, Some(given.into())), run))
    }
}

impl Checker<'_> {
    /// The body of a callback, which waits only if it is marked `susp`.
    pub(super) fn callback(
        &mut self,
        scope: &mut Scope,
        suspends: bool,
        body: &[Stmt],
    ) -> Result<(Vec<Instruction>, bool), String> {
        let outer = std::mem::replace(&mut self.callback_waits, suspends);
        let checked = self.statements(scope, body);
        self.callback_waits = outer;
        checked
    }
    pub(super) fn require_waiting_callback(&self) -> Result<(), String> {
        if self.callback_waits {
            return Ok(());
        }
        Err(error(
            "E_CALLBACK_SUSPENDS: this callback waits, so mark it: susp { … -> … }",
        ))
    }
}
