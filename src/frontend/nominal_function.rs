//! Function values: `fnc(int) => int` as the type of any value (atto-spec
//! callable-owned-closure-abi-v1 and the decisions on function type spellings,
//! on objects in lambdas and on where a function value may be kept).
//!
//! A function value is a record with the captured values. Its record
//! schema names the code, so a call finds its target the way an interface call
//! does, and no address or index that a program could forge exists at run time.
//!
//! A function value has one owner, like an object. A lambda that is only lent to
//! a call borrows the objects it uses. Every other lambda owns them: they move in
//! where the lambda is written. Copyable values are copied then,
//! unless the lambda sets the variable: that moves in too and lives in the record. The
//! body sees an object as a read-only loan, so it can neither change it nor give it
//! away.
use super::*;

/// Record schemas of function values lie between the classes and the sums.
const ENVIRONMENT: usize = 1 << 19;
const MAX_LAMBDAS: usize = 512;
const MAX_CAPTURES: usize = 16;

/// `|int a, b| : int -> a + b`, or a body of statements in braces.
#[derive(Clone, Debug)]
pub(super) struct LambdaSyntax {
    pub(super) suspends: bool,
    /// A `Sendable` function, which several tasks may hold.
    pub(super) worker: bool,
    pub(super) params: Vec<(Option<TypeSyntax>, String)>,
    pub(super) result: Option<TypeSyntax>,
    pub(super) body: Vec<Stmt>,
}
/// The signature of a function type, and the code of each value made for it.
///
/// `susp fnc(int) => int` is another type than `fnc(int) => int`. Its calls are
/// awaited at once, and they go to one suspending function: the code of the only
/// value, or a function that picks the code by the schema of the record.
/// A `Sendable<fnc(int) -> int>` is called like the suspending one.
pub(super) struct FunctionType {
    pub(super) suspends: bool,
    worker: bool,
    params: Vec<Ty>,
    pub(super) result: Ty,
    targets: Targets,
}
/// The class or environment, and the function, behind each possible receiver.
/// A function type learns its targets while the program is checked.
#[derive(Clone, Default)]
pub(crate) struct Targets(Rc<RefCell<Vec<(usize, usize)>>>, Rc<Cell<Option<usize>>>);
impl Targets {
    pub(super) fn of(list: Vec<(usize, usize)>) -> Self {
        Self(Rc::new(RefCell::new(list)), Rc::default())
    }
    /// The suspending function behind every call, once all values are known.
    pub(super) fn suspending(&self) -> Option<usize> {
        self.1.get()
    }
    pub(crate) fn list(&self) -> Vec<(usize, usize)> {
        self.0.borrow().clone()
    }
}
/// An outer binding that a lambda uses, and its value where the lambda is made.
struct Capture {
    name: String,
    ty: Ty,
    value: Value,
    /// The body sets it, so the variable lives in the record from now on.
    set: bool,
    /// How the body may use it.
    access: Access,
    flavor: BindingFlavor,
}
/// The compiled body of one function value. Its first parameter is the record.
pub(super) struct Lambda {
    ty: usize,
    /// The types of the captured values, in the order of the record.
    captures: Vec<Ty>,
    function: Function,
}

impl Parser {
    /// The type after a result `:`. There `(A, B) -> body` is a tuple result and
    /// its body, so a function type needs `fnc`, `=>` or a dot.
    pub(super) fn result_ty(&mut self) -> Result<TypeSyntax, String> {
        let outer = std::mem::replace(&mut self.result_position, true);
        let ty = self.ty(0);
        self.result_position = outer;
        ty
    }
    /// The arrow of a function type and its result, if there is an arrow.
    fn function_type(
        &mut self,
        params: Vec<TypeSyntax>,
        thin: bool,
        depth: usize,
    ) -> Result<Option<TypeSyntax>, String> {
        if !self.eat("=>") && !(thin && self.eat("->")) {
            return Ok(None);
        }
        let result = self.ty(depth + 1)?;
        Ok(Some(function_syntax(result, params)))
    }
    /// Types up to `end`, which may come at once.
    fn type_list(&mut self, end: &str, depth: usize) -> Result<Vec<TypeSyntax>, String> {
        let mut types = Vec::new();
        if self.eat(end) {
            return Ok(types);
        }
        loop {
            // A `|` closes a `|int, int|` list, so there it makes no union.
            types.push(if end == "|" {
                self.single_ty(depth + 1)?
            } else {
                self.ty(depth + 1)?
            });
            if types.len() > MAX_FIELDS {
                return Err(error("function or tuple type arity limit"));
            }
            if !self.eat(",") {
                break;
            }
        }
        self.need(end)?;
        Ok(types)
    }
    /// A type that starts with `fnc`, `|`, `||` or `(`: a function type, a tuple
    /// type, or a function type in parentheses. `None` for any other type.
    pub(super) fn function_or_tuple_type(
        &mut self,
        depth: usize,
    ) -> Result<Option<TypeSyntax>, String> {
        let arrow = || error("E_FUNCTION_TYPE: expected => and a result type");
        if self.eat_suspends() {
            let ty = self.function_or_tuple_type(depth)?;
            let Some(mut ty) = ty.filter(|ty| ty.name.as_slice() == [ORDINARY]) else {
                return Err(error(
                    "E_FUNCTION_TYPE: in a type, susp belongs before a function type",
                ));
            };
            ty.name = vec![SUSPENDING.into()];
            return Ok(Some(ty));
        }
        if self.eat("fnc") {
            self.need("(")?;
            let params = self.type_list(")", depth)?;
            return self
                .function_type(params, true, depth)?
                .ok_or_else(arrow)
                .map(Some);
        }
        if matches!(self.peek(), "|" | "||") {
            let params = if self.eat("||") {
                Vec::new()
            } else {
                self.need("|")?;
                self.type_list("|", depth)?
            };
            self.need(".")?;
            return self
                .function_type(params, true, depth)?
                .ok_or_else(arrow)
                .map(Some);
        }
        if self.peek() == "Fnc"
            && self
                .tokens
                .get(self.at + 1)
                .is_some_and(|token| token == "<")
        {
            self.at += 2;
            return self.named_function_type(depth).map(Some);
        }
        if !self.eat("(") {
            return Ok(None);
        }
        let mut types = self.type_list(")", depth)?;
        if self.eat(".") {
            return self
                .function_type(types, true, depth)?
                .ok_or_else(arrow)
                .map(Some);
        }
        let thin = depth > 0 || !self.result_position;
        if let Some(function) = {
            let params = types.clone();
            self.function_type(params, thin, depth)?
        } {
            return Ok(Some(function));
        }
        if types.len() == 1 && is_function(&types[0]) {
            return Ok(types.pop());
        }
        if types.len() < 2 {
            return Err(error(
                "tuple type needs at least two elements in this profile",
            ));
        }
        Ok(Some(TypeSyntax {
            name: vec!["$product".into()],
            args: types,
            lifetime: None,
        }))
    }
    /// `Fnc<R, (A, B)>` has the result first. `Fnc<A, B, R>` without a list in
    /// parentheses is the older spelling with the result last.
    fn named_function_type(&mut self, depth: usize) -> Result<TypeSyntax, String> {
        let first = self.ty(depth + 1)?;
        let mut types = vec![first];
        while self.eat(",") {
            let at = self.at;
            if types.len() == 1
                && let Some(params) = self.parameter_list(depth)
            {
                return Ok(function_syntax(types.remove(0), params));
            }
            self.at = at;
            types.push(self.ty(depth + 1)?);
            if types.len() > MAX_FIELDS {
                return Err(error("function or tuple type arity limit"));
            }
        }
        self.need(">")?;
        let result = types.pop().expect("at least one type");
        Ok(function_syntax(result, types))
    }
    /// `(A, B)`, `.(A, B)` or `(|A, B|)` directly before the closing `>`.
    fn parameter_list(&mut self, depth: usize) -> Option<Vec<TypeSyntax>> {
        self.eat(".");
        if !self.eat("(") {
            return None;
        }
        let bars = self.peek() == "|" || self.peek() == "||";
        let params = if self.eat("||") {
            Vec::new()
        } else if bars {
            self.at += 1;
            self.type_list("|", depth).ok()?
        } else {
            self.type_list(")", depth).ok()?
        };
        (!bars || self.eat(")")).then_some(())?;
        self.eat(">").then_some(params)
    }
    fn eat_suspends(&mut self) -> bool {
        self.eat("susp") || self.eat("suspends")
    }
    /// Whether a lambda starts here.
    pub(super) fn at_lambda(&self) -> bool {
        let bar = |token: &str| matches!(token, "|" | "||");
        bar(self.peek())
            || self.brace_head_at(self.at)
            || (matches!(self.peek(), "susp" | "suspends")
                && (self.tokens.get(self.at + 1).is_some_and(|next| bar(next))
                    || self.brace_head_at(self.at + 1)))
    }
    /// What stands between two bars, after the first one.
    pub(super) fn pipe_params(&mut self) -> Result<Vec<(Option<TypeSyntax>, String)>, String> {
        let mut params = Vec::new();
        loop {
            let at = self.at;
            let next = self.tokens.get(at + 1).map(String::as_str);
            params.push(match next {
                Some("," | "|") => (None, self.parameter_name()?),
                Some(":") => {
                    let name = self.parameter_name()?;
                    self.need(":")?;
                    (Some(self.single_ty(0)?), name)
                }
                _ => {
                    let ty = self.single_ty(0)?;
                    (Some(ty), self.parameter_name()?)
                }
            });
            if let Some((_, name)) = params.last() {
                self.names_parameter(at, name);
            }
            if params.len() > MAX_FIELDS {
                return Err(error("lambda parameter limit"));
            }
            if !self.eat(",") {
                break;
            }
        }
        self.need("|")?;
        Ok(params)
    }
    pub(super) fn lambda_syntax(&mut self, depth: usize) -> Result<LambdaSyntax, String> {
        let (names, start) = (self.names_begin(), self.at);
        self.names_lambda();
        let suspends = self.eat_suspends();
        let inside = self.eat("{");
        let params = if inside {
            self.brace_params()?
        } else if self.eat("||") {
            Vec::new()
        } else {
            self.need("|")?;
            self.pipe_params()?
        };
        let mut result = if self.eat(":") {
            Some(self.result_ty()?)
        } else {
            None
        };
        self.need("->")?;
        let named = usize::from(params.iter().any(|(_, name)| name == "val"));
        self.val_parameters += named;
        let braced = inside || self.peek() == "{";
        let body = if inside {
            let implicit = self.body_result(&mut result)?;
            self.callback_body(result.as_ref(), implicit, depth)?
        } else if self.eat("{") {
            let body = Parser::statements(self, &["}"], depth + 1)?;
            self.need("}")?;
            body
        } else {
            // The value counts as a statement of the function around it.
            let value = self.cover_value(self.at, true, |parser| parser.expr(0, depth + 1))?;
            vec![Stmt::Return(Some(value))]
        };
        self.val_parameters -= named;
        self.names_lambda_end(names, start);
        let mut lambda = LambdaSyntax {
            suspends,
            worker: false,
            params,
            result,
            body,
        };
        if braced && self.peek() == "as" {
            self.callback_cast(&mut lambda)?;
        }
        Ok(lambda)
    }
    pub(super) fn lambda(&mut self, depth: usize) -> Result<Expr, String> {
        let LambdaSyntax {
            suspends,
            params,
            result,
            mut body,
            ..
        } = self.lambda_syntax(depth)?;
        // The stages of a stream take this form and read its type off the stream.
        if let ([(None, name)], None, [Stmt::Return(Some(_))]) =
            (params.as_slice(), &result, body.as_slice())
            && let Some(Stmt::Return(Some(value))) = body.pop()
        {
            return Ok(Expr::Lambda(name.clone(), suspends, Box::new(value)));
        }
        if let [Stmt::Return(Some(Expr::Cover(site, value)))] = body.as_slice() {
            body = counted(*site, value);
        }
        Ok(Expr::Function(Box::new(LambdaSyntax {
            suspends,
            worker: false,
            params,
            result,
            body,
        })))
    }
}
/// The body of `|| -> value` with the counter in its place.
fn counted(site: u32, value: &Expr) -> Vec<Stmt> {
    vec![Stmt::Cover(site), Stmt::Return(Some(value.clone()))]
}
/// `|name| -> body` in the general form.
fn short_lambda(name: &str, suspends: bool, body: &Expr) -> LambdaSyntax {
    LambdaSyntax {
        suspends,
        worker: false,
        params: vec![(None, name.to_owned())],
        result: None,
        body: match body {
            Expr::Cover(site, value) => counted(*site, value),
            value => vec![Stmt::Return(Some(value.clone()))],
        },
    }
}
/// The names of `fnc(A) => R` and `susp fnc(A) => R` in the syntax of a type,
/// with the result and then the parameters as arguments.
const ORDINARY: &str = "$fnc";
const SUSPENDING: &str = "$susp-fnc";
const SENDABLE: &str = "$sendable-fnc";

/// `Sendable<fnc(A) -> R>`, where `name` and `args` spell that.
pub(super) fn sendable(name: &[String], args: &[TypeSyntax]) -> Option<TypeSyntax> {
    let ([name], [function]) = (name, args) else {
        return None;
    };
    (name == "Sendable" && is_function(function)).then(|| TypeSyntax {
        name: vec![SENDABLE.into()],
        ..function.clone()
    })
}
pub(super) fn is_sendable(ty: &TypeSyntax) -> bool {
    ty.name.as_slice() == [SENDABLE]
}
/// Whether the function type `pattern` has a `Future` as its result.
pub(super) fn gives_future(pattern: &TypeSyntax) -> bool {
    pattern.args[0].name == ["Future"]
}
/// Whether `ty` is that of a lambda, or of a named function, and `pattern` a
/// `Sendable` function type.
pub(super) fn takes_literal(pattern: &TypeSyntax, ty: Ty) -> bool {
    is_sendable(pattern) && matches!(ty, Ty::Function(_))
}
/// How a message writes the function type `name`, if it is one.
pub(super) fn shown(name: &str, args: &[String], comma: &str, arrow: &str) -> Option<String> {
    let effect = match name {
        ORDINARY => "",
        SUSPENDING => "susp ",
        SENDABLE => "Sendable<",
        _ => return None,
    };
    let params = args[1..].join(comma);
    let end = if name == SENDABLE { ">" } else { "" };
    Some(format!("{effect}fnc({params}){arrow}{}{end}", args[0]))
}
fn same_effect(expected: bool, found: bool) -> Result<(), String> {
    match (expected, found) {
        (false, true) => Err(error(
            "E_EFFECT: this function may wait, and the function type has no susp",
        )),
        (true, false) => Err(error(
            "E_EFFECT: the function type is susp fnc, and this function is not; write susp before the lambda",
        )),
        _ => Ok(()),
    }
}

pub(super) const ONLY_LENT: &str =
    "is only lent here, so a function value that is kept cannot own it";
const STAYS_HERE: &str = "E_FUNCTION_TYPE: a function value cannot be a member of a union, actor state, or something that a message, channel, task or Future carries";

/// Refuses a function where a value leaves its actor or waits for another task.
pub(super) fn stays_here(ty: Ty) -> Result<(), String> {
    match ty {
        Ty::Function(_) => Err(error(STAYS_HERE)),
        _ => Ok(()),
    }
}
pub(super) fn is_function(ty: &TypeSyntax) -> bool {
    matches!(ty.name.as_slice(), [name] if name == ORDINARY || name == SUSPENDING || name == SENDABLE)
}
/// Whether a written function type says `susp`, its result and its parameters.
pub(super) fn function_parts(ty: TypeSyntax) -> Option<(bool, TypeSyntax, Vec<TypeSyntax>)> {
    let suspends = match ty.name.as_slice() {
        [name] if name == ORDINARY => false,
        [name] if name == SUSPENDING => true,
        _ => return None,
    };
    let mut types = ty.args.into_iter();
    Some((suspends, types.next()?, types.collect()))
}
fn function_syntax(result: TypeSyntax, params: Vec<TypeSyntax>) -> TypeSyntax {
    let mut args = vec![result];
    args.extend(params);
    TypeSyntax {
        name: vec![ORDINARY.into()],
        args,
        lifetime: None,
    }
}

impl Declarations {
    /// The type of something that `stays_here` applies to. A function deeper in
    /// it is found when the layout of the message or the state is made.
    pub(super) fn resolve_sent(&self, unit: usize, ty: &TypeSyntax) -> Result<Ty, String> {
        let ty = self.resolve_type(unit, ty)?;
        stays_here(ty)?;
        Ok(ty)
    }
    /// `self.f(x)` has one meaning: the method f, or the function in the field f.
    pub(super) fn check_function_fields(&self, class: &RawClass, id: usize) -> Result<(), String> {
        for field in &self.classes[id].fields {
            if matches!(field.ty, Ty::Function(_))
                && class.methods.iter().any(|method| method.name == field.name)
            {
                return Err(error(format!(
                    "E_FUNCTION_TYPE: {} has both a method and a function field named {}",
                    class.name, field.name
                )));
            }
        }
        Ok(())
    }
    pub(super) fn resolve_function(&self, unit: usize, ty: &TypeSyntax) -> Result<Ty, String> {
        let mut types = ty
            .args
            .iter()
            .map(|ty| self.resolve_type(unit, ty))
            .collect::<Result<Vec<_>, _>>()?;
        let result = types.remove(0);
        if types.contains(&Ty::Void) {
            return Err(error("E_FUNCTION_TYPE: a parameter cannot be void"));
        }
        let worker = is_sendable(ty);
        let suspends = worker || ty.name.as_slice() == [SUSPENDING];
        Ok(self.function_type_of(worker, suspends, types, result))
    }
    /// Whether a lambda can keep a value of this type. Handles with an end of
    /// their own, such as sockets, threads and protocol handles, stay
    /// outside.
    pub(super) fn captured(&self, ty: Ty) -> bool {
        let part = |ty: Ty| ty == Ty::Void || self.captured(ty);
        if self.must_use(ty).is_some() {
            return false;
        }
        match ty {
            Ty::Int
            | Ty::Double
            | Ty::Bool
            | Ty::Text
            | Ty::Enum(_)
            | Ty::Data(_)
            | Ty::Owning(_)
            | Ty::Class(_)
            | Ty::Shared(_)
            | Ty::Interface(_)
            | Ty::Product(_)
            | Ty::ActorRef(_)
            | Ty::Channel(_)
            | Ty::Error
            | Ty::ErrorClass(_)
            | Ty::Future(_)
            | Ty::TaskFuture(_)
            | Ty::Worker(_)
            | Ty::Function(_) => true,
            Ty::Array(id) => part(self.array_element(id)),
            Ty::OwningProduct(id) => {
                let parts = self.product_types.borrow()[id].clone();
                parts.into_iter().all(part)
            }
            Ty::Option(id) => part(self.option_types.borrow()[id]),
            Ty::Result(id) => {
                let (ok, err) = self.result_types.borrow()[id];
                part(ok) && part(err)
            }
            _ => false,
        }
    }
    /// The name, and the result and then the parameters, as in `function_syntax`.
    pub(super) fn function_parts(&self, ty: usize) -> (&'static str, Vec<Ty>) {
        let ty = &self.function_types.borrow()[ty];
        let parts = std::iter::once(ty.result).chain(ty.params.iter().copied());
        let name = match (ty.worker, ty.suspends) {
            (true, _) => SENDABLE,
            (_, true) => SUSPENDING,
            _ => ORDINARY,
        };
        (name, parts.collect())
    }
    /// What `await` makes of a `Future`, and any other type as it is.
    pub(super) fn awaited(&self, ty: Ty) -> Ty {
        match ty {
            Ty::Future(at) | Ty::TaskFuture(at) | Ty::CallFuture(at) => {
                self.future_types.borrow()[at]
            }
            ty => ty,
        }
    }
    pub(super) fn has_workers(&self) -> bool {
        self.function_types.borrow().iter().any(|ty| ty.worker)
    }
    fn function_type(&self, suspends: bool, params: Vec<Ty>, result: Ty) -> Ty {
        self.function_type_of(false, suspends, params, result)
    }
    fn function_type_of(&self, worker: bool, suspends: bool, params: Vec<Ty>, result: Ty) -> Ty {
        let mut types = self.function_types.borrow_mut();
        let known = types.iter().position(|ty| {
            ty.worker == worker
                && ty.suspends == suspends
                && ty.result == result
                && ty.params == params
        });
        let index = known.unwrap_or_else(|| {
            types.push(FunctionType {
                suspends,
                worker,
                params,
                result,
                targets: Targets::default(),
            });
            types.len() - 1
        });
        if worker {
            Ty::Worker(index)
        } else {
            Ty::Function(index)
        }
    }
    /// How a message names the compiled function at `index`. Function values come
    /// after the declared functions and their row variants.
    pub(super) fn callable_name(&self, index: usize) -> &str {
        if index < self.functions.len() || self.variant(index).is_some() {
            &self.callable(index).name
        } else {
            "a function value"
        }
    }
    /// Adds the bodies of function values behind the declared functions and makes
    /// them the targets of their types. True when a call has to choose.
    pub(super) fn link_lambdas(&self, lambdas: Vec<Lambda>, functions: &mut Vec<Function>) -> bool {
        let types = self.function_types.borrow();
        for (index, lambda) in lambdas.into_iter().enumerate() {
            let ty = &types[lambda.ty];
            let own = if ty.worker { Ty::Worker } else { Ty::Function };
            let targets = &ty.targets;
            targets
                .0
                .borrow_mut()
                .push((ENVIRONMENT + index, functions.len()));
            self.records.borrow_mut().push(Record {
                of: own(lambda.ty),
                class: ENVIRONMENT + index,
                fields: lambda.captures,
            });
            functions.push(lambda.function);
        }
        let mut choose = false;
        for (index, ty) in types.iter().enumerate() {
            let targets = ty.targets.list();
            choose |= targets.len() > 1;
            if !ty.suspends {
                continue;
            }
            ty.targets.1.set(Some(match targets.as_slice() {
                [(_, function)] => *function,
                // Without any value the call cannot be reached.
                _ => {
                    choose = true;
                    let own = if ty.worker { Ty::Worker } else { Ty::Function };
                    functions.push(ty.chooser(own(index), &targets));
                    functions.len() - 1
                }
            }));
        }
        choose
    }
}
impl FunctionType {
    /// A function with the parameters of a value that runs the code of that value.
    fn chooser(&self, own: Ty, targets: &[(usize, usize)]) -> Function {
        let mut local_types = vec![own];
        local_types.extend(&self.params);
        let arguments = || (0..local_types.len()).map(Value::Local).collect();
        let calls = targets
            .iter()
            .map(|(class, function)| (*class as i64 + 1, *function, arguments()))
            .collect();
        let record = Box::new(Value::Local(RECEIVER));
        let call = Box::new(Value::HeldAwait(record, RECEIVER, calls));
        let value = Value::Await(self.result, call);
        let body = if self.result == Ty::Void {
            vec![Instruction::Eval(value), Instruction::Return(None)]
        } else {
            vec![Instruction::Return(Some(value))]
        };
        Function {
            routine: false,
            suspends: true,
            spawns_tasks: false,
            gives_task: false,
            actor: None,
            result: self.result,
            parameters: local_types.len(),
            locals: local_types.len(),
            local_types,
            body,
        }
    }
}
/// The names in `body` that it does not bind itself.
pub(super) fn free_names<'a>(
    params: impl Iterator<Item = &'a String>,
    body: &[Stmt],
) -> Result<BTreeSet<String>, String> {
    let mut names = BTreeSet::new();
    // The names that are bound now. `None` starts a block.
    let mut bound: Vec<Option<String>> = params.cloned().map(Some).collect();
    generics::walk_body(&mut body.to_vec(), &mut |node| {
        match node {
            generics::Node::Open => bound.push(None),
            generics::Node::Bind(name) => bound.push(Some(name.to_owned())),
            generics::Node::Close => while let Some(Some(_)) = bound.pop() {},
            generics::Node::Place(Expr::Name(name)) | generics::Node::Expr(Expr::Name(name))
                if !bound.iter().flatten().any(|inner| inner == name) =>
            {
                names.insert(name.clone());
            }
            _ => {}
        }
        Ok(())
    })?;
    Ok(names)
}
/// `return f(x);` becomes `return await f(x);`, in every branch.
fn await_results(body: &mut [Stmt]) {
    for statement in body {
        match statement {
            Stmt::Return(Some(value)) => {
                let call = std::mem::replace(value, Expr::Int(0));
                *value = Expr::Prefix("await".into(), Box::new(call));
            }
            Stmt::For(_, _, _, body)
            | Stmt::ForEach(_, _, _, body)
            | Stmt::Loop(body)
            | Stmt::TaskScope(body)
            | Stmt::Callback(_, body)
            | Stmt::Protect(body, _) => await_results(body),
            Stmt::If(_, yes, no) | Stmt::Try(yes, _, no) => {
                await_results(yes);
                await_results(no);
            }
            Stmt::ActorMatch(_, arms) => arms.iter_mut().for_each(|arm| await_results(&mut arm.2)),
            Stmt::TryWriteMatch(_, arms) => {
                arms.iter_mut().for_each(|arm| await_results(&mut arm.2));
            }
            Stmt::EnumMatch(_, arms) => arms.iter_mut().for_each(|arm| await_results(&mut arm.1)),
            _ => {}
        }
    }
}
/// A call lends an owned argument, as a plain parameter does.
fn formal(ty: Ty) -> Formal {
    let loan = if ty.owner() {
        Loan::Borrow
    } else {
        Loan::Default
    };
    Formal {
        name: String::new(),
        ty,
        loan,
        declared: loan,
        transfer: false,
        rebind: false,
    }
}

impl Checker<'_> {
    /// A lambda or the name of a declared function where `ty` is expected. `None`
    /// for every other expression.
    pub(super) fn function_value(
        &mut self,
        scope: &mut Scope,
        expr: &Expr,
        ty: Ty,
    ) -> Result<Option<TypedValue>, String> {
        let index = match ty {
            Ty::Function(index) => index,
            Ty::Worker(index) => return self.worker_value(scope, expr, index),
            _ => return Ok(None),
        };
        match expr {
            Expr::Lambda(name, suspends, body) => self
                .lambda(scope, &short_lambda(name, *suspends, body), Some(index))
                .map(Some),
            Expr::Function(syntax) => self.lambda(scope, syntax, Some(index)).map(Some),
            Expr::Name(name) if !scope.contains_key(name) => {
                self.named_function(scope, expr, self.signature.unit, name, index)
            }
            Expr::Member(module, name) => {
                let Expr::Name(alias) = module.as_ref() else {
                    return Ok(None);
                };
                let owner = self.declarations.units[self.signature.unit]
                    .imports
                    .get(alias)
                    .copied();
                match owner {
                    Some(owner) if !scope.contains_key(alias) => {
                        self.named_function(scope, expr, owner, name, index)
                    }
                    _ => Ok(None),
                }
            }
            _ => Ok(None),
        }
    }
    /// Whether `expr` is a lambda or the name of a declared function.
    pub(super) fn function_literal(&self, scope: &Scope, expr: &Expr) -> bool {
        matches!(expr, Expr::Lambda(..) | Expr::Function(_))
            || self.named_unit(scope, expr).is_some_and(|(owner, name)| {
                let names = &self.declarations.function_names;
                names.keys().any(|key| key.0 == owner && key.1 == name)
            })
    }
    /// The unit and the name in `name` or `module.name`, unless a local has it.
    fn named_unit<'e>(&self, scope: &Scope, expr: &'e Expr) -> Option<(usize, &'e str)> {
        let unit = self.signature.unit;
        match expr {
            Expr::Name(name) if !scope.contains_key(name) => Some((unit, name)),
            Expr::Member(module, name) => match module.as_ref() {
                Expr::Name(alias) if !scope.contains_key(alias) => {
                    let owner = self.declarations.units[unit].imports.get(alias)?;
                    Some((*owner, name))
                }
                _ => None,
            },
            _ => None,
        }
    }
    /// The type of a `function_literal` where only some parts of the expected
    /// function type are known. `worker` is set for a `Sendable` function, and
    /// then says whether the expected type writes its result as a Future.
    pub(super) fn literal_type(
        &mut self,
        scope: &mut Scope,
        expr: &Expr,
        arity: usize,
        params: Option<Vec<Ty>>,
        result: Option<Ty>,
        worker: Option<bool>,
    ) -> Result<Option<Ty>, String> {
        let syntax = match expr {
            Expr::Lambda(name, suspends, body) => short_lambda(name, *suspends, body),
            Expr::Function(syntax) => syntax.as_ref().clone(),
            _ => {
                let names = &self.declarations.function_names;
                let index = self
                    .named_unit(scope, expr)
                    .and_then(|(owner, name)| names.get(&(owner, name.to_owned(), arity)));
                return Ok(index.map(|index| {
                    let target = &self.declarations.functions[*index];
                    let params = target.params.iter().map(|formal| formal.ty).collect();
                    self.declarations
                        .function_type(target.suspends, params, target.result)
                }));
            }
        };
        // Only the type is wanted, so nothing may move yet.
        let loans = self.temporary_loans.clone();
        self.lends_lambda = worker.is_none();
        let value = if let Some(gives_future) = worker {
            self.worker_lambda(scope, &syntax, params, result, gives_future)
        } else {
            self.lambda_of(scope, &syntax, params, result)
        };
        self.temporary_loans = loans;
        value.map(|value| Some(value.ty))
    }
    /// `add_one` is `|x| -> add_one(x)`.
    fn named_function(
        &mut self,
        scope: &mut Scope,
        callee: &Expr,
        owner: usize,
        name: &str,
        ty: usize,
    ) -> Result<Option<TypedValue>, String> {
        let names = &self.declarations.function_names;
        let (suspends, params, result) = {
            let ty = &self.declarations.function_types.borrow()[ty];
            (ty.suspends, ty.params.clone(), ty.result)
        };
        let Some(index) = names.get(&(owner, name.to_owned(), params.len())) else {
            return if names.keys().any(|key| key.0 == owner && key.1 == name) {
                Err(error(format!(
                    "E_FUNCTION_TYPE: {name} does not take {} parameters",
                    params.len()
                )))
            } else {
                Ok(None)
            };
        };
        let target = &self.declarations.functions[*index];
        let key = (owner, name, Some(params.len()));
        if !self
            .declarations
            .admits(key, self.signature.unit, target.public)
        {
            return Err(error("private imported function"));
        }
        if target.routine {
            return Err(error(format!(
                "E_FUNCTION_TYPE: {name} is a routine, and a function value cannot be one yet"
            )));
        }
        let index = *index;
        same_effect(suspends, target.suspends)?;
        let matches = target.named_lifetime.is_none()
            && target.result == result
            && target
                .params
                .iter()
                .zip(&params)
                .all(|(actual, ty)| actual.ty == *ty && actual.loan == formal(*ty).loan);
        if !matches {
            return Err(error(format!(
                "E_FUNCTION_TYPE: the parameters or the result of {name} do not match the function type"
            )));
        }
        self.note_function_value(callee, index);
        let names: Vec<_> = (0..params.len()).map(|n| format!("${n}")).collect();
        let mut call = Expr::Call(
            Box::new(callee.clone()),
            names.iter().cloned().map(Expr::Name).collect(),
        );
        if suspends {
            call = Expr::Prefix("await".into(), Box::new(call));
        }
        let syntax = LambdaSyntax {
            suspends,
            worker: false,
            params: names.into_iter().map(|name| (None, name)).collect(),
            result: None,
            body: vec![Stmt::Return(Some(call))],
        };
        self.lambda(scope, &syntax, Some(ty)).map(Some)
    }
    /// A lambda or the name of a declared function where a `Sendable` function is
    /// expected. It may wait, and a `Future` that it gives is awaited.
    fn worker_value(
        &mut self,
        scope: &mut Scope,
        expr: &Expr,
        ty: usize,
    ) -> Result<Option<TypedValue>, String> {
        let (params, result) = {
            let ty = &self.declarations.function_types.borrow()[ty];
            (ty.params.clone(), ty.result)
        };
        let syntax = match expr {
            Expr::Lambda(name, suspends, body) => short_lambda(name, *suspends, body),
            Expr::Function(syntax) => syntax.as_ref().clone(),
            _ if self.function_literal(scope, expr) => {
                let names: Vec<_> = (0..params.len()).map(|n| format!("${n}")).collect();
                let call = Expr::Call(
                    Box::new(expr.clone()),
                    names.iter().cloned().map(Expr::Name).collect(),
                );
                LambdaSyntax {
                    suspends: true,
                    worker: true,
                    params: names.into_iter().map(|name| (None, name)).collect(),
                    result: None,
                    body: vec![Stmt::Return(Some(call))],
                }
            }
            _ => {
                if let Expr::Name(name) = expr
                    && let Some(Ty::Function(_)) = scope.get(name).map(|binding| binding.ty)
                {
                    return Err(error(
                        "E_TASK_CAPTURE: this function value may keep something that tasks cannot share; write the lambda here, or declare it as a Sendable function",
                    ));
                }
                return Ok(None);
            }
        };
        let future = matches!(result, Ty::Future(_));
        self.worker_lambda(scope, &syntax, Some(params), Some(result), future)
            .map(Some)
    }
    /// Checks the body as it is, and then with an `await` at each result, unless
    /// the function is expected to give a `future`.
    fn worker_lambda(
        &mut self,
        scope: &mut Scope,
        syntax: &LambdaSyntax,
        known: Option<Vec<Ty>>,
        result: Option<Ty>,
        future: bool,
    ) -> Result<TypedValue, String> {
        let mut syntax = LambdaSyntax {
            suspends: true,
            worker: true,
            ..syntax.clone()
        };
        let (before, loans) = (scope.clone(), self.temporary_loans.clone());
        let counts = (self.tasks.len(), self.lambdas.len());
        let first = self.lambda_of(scope, &syntax, known.clone(), result);
        let waits = |checker: &Self, ty: Ty| match ty {
            Ty::Worker(at) => {
                let result = checker.declarations.function_types.borrow()[at].result;
                checker.declarations.awaited(result) != result
            }
            _ => false,
        };
        if future || matches!(&first, Ok(value) if !waits(self, value.ty)) {
            return first;
        }
        *scope = before;
        self.temporary_loans = loans;
        self.tasks.truncate(counts.0);
        self.lambdas.truncate(counts.1);
        await_results(&mut syntax.body);
        match (self.lambda_of(scope, &syntax, known, result), first) {
            (Ok(value), _) => Ok(value),
            (Err(_), Err(first)) => Err(first),
            (Err(second), Ok(_)) => Err(second),
        }
    }
    /// What a `Sendable` function keeps is copied for each task that holds it.
    fn copied_captures(&self, scope: &Scope, syntax: &LambdaSyntax) -> Result<(), String> {
        for name in free_names(syntax.params.iter().map(|(_, name)| name), &syntax.body)? {
            let Some(binding) = scope.get(&name) else {
                continue;
            };
            let ty = binding.ty;
            if ty.owner() && !self.declarations.copy_sum(ty)
                || self.declarations.task_value_layout(ty).is_err()
            {
                return Err(error(format!(
                    "E_TASK_CAPTURE: a Sendable function cannot keep {name}, because several tasks may hold the function; \
                     it can keep numbers, strings, channels and other values that are copied"
                )));
            }
        }
        Ok(())
    }
    /// Calls a `Sendable` function. The call may wait, and needs no `await`.
    pub(super) fn worker_call(
        &mut self,
        scope: &mut Scope,
        callee: &Expr,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        if !self.can_suspend() {
            return Err(error(
                "E_SUSP_REQUIRED: a call of a Sendable function may wait, so it needs a susp function or a task",
            ));
        }
        let call = Expr::Call(Box::new(callee.clone()), args.to_vec());
        self.expression(scope, &Expr::Prefix("await".into(), Box::new(call)))
    }
    /// Writes `await` at each call of a `Sendable` function that has a name, so
    /// that the rules for a wait inside an expression apply to it.
    pub(super) fn await_workers(&self, scope: &Scope, value: &mut Expr) -> Result<(), String> {
        if !self.can_suspend() || !self.declarations.has_workers() {
            return Ok(());
        }
        let (mut depth, mut awaited) = (0usize, false);
        generics::walk_expr(value, &mut |node| {
            match node {
                generics::Node::Open => depth += 1,
                generics::Node::Close => depth -= 1,
                generics::Node::Expr(expr) => {
                    let inside = std::mem::replace(&mut awaited, false);
                    if matches!(expr, Expr::Prefix(op, _) if op == "await") {
                        awaited = true;
                    } else if depth == 0
                        && !inside
                        && let Expr::Call(callee, _) = &*expr
                        && let Expr::Name(name) = callee.as_ref()
                        && let Some(Ty::Worker(_)) = scope.get(name).map(|binding| binding.ty)
                    {
                        let call = std::mem::replace(expr, Expr::Int(0));
                        *expr = Expr::Prefix("await".into(), Box::new(call));
                        awaited = true;
                    }
                }
                _ => {}
            }
            Ok(())
        })
    }
    /// Checks the body as a function of its own and returns the record that holds
    /// its captures. Without an expected type the parameters have to be typed.
    pub(super) fn lambda(
        &mut self,
        scope: &mut Scope,
        syntax: &LambdaSyntax,
        expected: Option<usize>,
    ) -> Result<TypedValue, String> {
        let (known, result) = match expected {
            None => (None, None),
            Some(index) => {
                let ty = &self.declarations.function_types.borrow()[index];
                same_effect(ty.suspends, syntax.suspends)?;
                (Some(ty.params.clone()), Some(ty.result))
            }
        };
        self.lambda_of(scope, syntax, known, result)
    }
    fn lambda_of(
        &mut self,
        scope: &mut Scope,
        syntax: &LambdaSyntax,
        known: Option<Vec<Ty>>,
        mut result: Option<Ty>,
    ) -> Result<TypedValue, String> {
        let lent = std::mem::take(&mut self.lends_lambda) && !syntax.worker;
        let unit = self.signature.unit;
        if let Some(known) = &known
            && known.len() != syntax.params.len()
        {
            return Err(error(format!(
                "E_FUNCTION_TYPE: expected a function of {} parameters, found {}",
                known.len(),
                syntax.params.len()
            )));
        }
        let mut params = Vec::new();
        for (position, (written, name)) in syntax.params.iter().enumerate() {
            let known = known.as_ref().map(|types| types[position]);
            let written = written
                .as_ref()
                .map(|ty| self.declarations.resolve_type(unit, ty))
                .transpose()?;
            let ty = match (written, known) {
                (Some(written), Some(known)) if written != known => {
                    return Err(error(format!(
                        "E_FUNCTION_TYPE: parameter {name} has another type than the function type"
                    )));
                }
                (Some(ty), _) | (None, Some(ty)) => ty,
                (None, None) => {
                    return Err(error(format!(
                        "E_FUNCTION_TYPE: write the type of parameter {name}, or of the function value"
                    )));
                }
            };
            if ty == Ty::Void {
                return Err(error("E_FUNCTION_TYPE: a parameter cannot be void"));
            }
            params.push(ty);
        }
        if let Some(written) = &syntax.result {
            let written = self.declarations.resolve_type(unit, written)?;
            if result.is_some_and(|known| known != written) {
                return Err(error(
                    "E_FUNCTION_TYPE: the result has another type than the function type",
                ));
            }
            result = Some(written);
        }
        if syntax.worker {
            self.copied_captures(scope, syntax)?;
        }
        let captures = self.captures(scope, syntax, lent)?;
        let signature = Signature {
            checked_on_call: false,
            copy: self.signature.copy,
            name: format!("a function value in {}", self.signature.name),
            unit,
            owner: self.signature.owner,
            constructor: None,
            public: Visibility::Private,
            routine: false,
            suspends: syntax.suspends,
            actor: None,
            instance_receiver: false,
            implicit_receiver: false,
            params: vec![],
            result: result.unwrap_or(Ty::Void),
            named_lifetime: None,
            body: vec![],
        };
        let mut inner = Checker::new(self.declarations, &signature);
        inner.task_base = self.task_base + self.tasks.len();
        inner.lambda_base = self.lambda_base + self.lambdas.len();
        let mut inside = Scope::new();
        let read = BindingFlavor::Read;
        inner.bind(
            &mut inside,
            "$environment".into(),
            Ty::Int,
            Access::Copy,
            read,
            None,
        )?;
        // For the index, a parameter is a local of the statement around the lambda.
        inner.site = self.site;
        for ((_, name), ty) in syntax.params.iter().zip(&params) {
            let access = if ty.owner() {
                Access::Read
            } else {
                Access::Copy
            };
            inner.bind(&mut inside, name.clone(), *ty, access, read, None)?;
        }
        inner.site = None;
        let environment = ENVIRONMENT + inner.lambda_base;
        let mut locals = Vec::new();
        let mut variables = BTreeMap::new();
        for (field, capture) in captures.iter().enumerate() {
            let (name, ty) = (capture.name.clone(), capture.ty);
            let (access, flavor) = (capture.access, capture.flavor);
            let local = inner.bind(&mut inside, name, ty, access, flavor, None)?;
            if capture.set {
                variables.insert(local, (field, ty));
            }
            if capture.set || access == Access::Own {
                inner.kept_variables.insert(local);
            }
            locals.push((local, ty));
        }
        let (mut code, result) = inner.lambda_body(&mut inside, syntax, result)?;
        let tasks = !inner.tasks.is_empty() || inner.starts_channels;
        if inner.uses_http || !inner.serve_callbacks.is_empty() || (tasks && !syntax.suspends) {
            return Err(error(
                "E_FUNCTION_TYPE: a function value cannot start tasks or serve requests yet",
            ));
        }
        // Values inside this one come first, so its own number is known only now.
        let environment = environment + inner.lambdas.len();
        held::keep_in_record(&mut code, &|local| {
            let (field, ty) = variables.get(&local)?;
            Some((environment, *field, *ty))
        });
        let mut body: Vec<_> = locals
            .into_iter()
            .enumerate()
            .map(|(field, (local, ty))| {
                Instruction::Let(local, held::record_field(environment, field, ty))
            })
            .collect();
        body.extend(code);
        let own =
            self.declarations
                .function_type_of(syntax.worker, syntax.suspends, params, result);
        let (Ty::Function(ty) | Ty::Worker(ty)) = own else {
            unreachable!()
        };
        inner.local_types[RECEIVER] = own;
        self.adopt_uses(&inner);
        let function = Function {
            routine: false,
            suspends: syntax.suspends,
            spawns_tasks: tasks,
            gives_task: false,
            actor: None,
            result,
            parameters: 1 + syntax.params.len(),
            locals: inner.locals,
            local_types: inner.local_types,
            body,
        };
        self.tasks.extend(inner.tasks);
        self.lambdas.extend(inner.lambdas);
        self.lambdas.push(Lambda {
            ty,
            captures: captures.iter().map(|capture| capture.ty).collect(),
            function,
        });
        if self.lambda_base + self.lambdas.len() > MAX_LAMBDAS {
            return Err(error("function value limit"));
        }
        if let Some(audit) = &mut self.audit {
            audit.unsupported("function value outside bounded ownership observation");
        }
        let writable = captures
            .iter()
            .enumerate()
            .filter(|(_, capture)| capture.set)
            .fold(0, |mask, (field, _)| mask | 1 << field);
        let values = captures.into_iter().map(|capture| capture.value).collect();
        let record = Value::New(environment, writable, values);
        Ok(if syntax.worker {
            TypedValue::plain(own, record)
        } else {
            TypedValue::owned(own, record)
        })
    }
    /// The body of a value, and its result type when none was given.
    fn lambda_body(
        &mut self,
        scope: &mut Scope,
        syntax: &LambdaSyntax,
        result: Option<Ty>,
    ) -> Result<(Vec<Instruction>, Ty), String> {
        // A wait may stand anywhere in a statement, so a body that waits is one.
        let whole = result.is_some() && syntax.suspends;
        let (counter, body) = match syntax.body.as_slice() {
            [Stmt::Cover(site), body @ ..] => (Some(*site), body),
            body => (None, body),
        };
        if let ([Stmt::Return(Some(value))], false) = (body, whole) {
            self.site = counter.or(self.site);
            let value = self.expression_expected(scope, value, result)?;
            let result = result.unwrap_or(value.ty);
            let value = self.expect_value(value, result, result.owner())?;
            let mut code: Vec<_> = counter.map(Instruction::Cover).into_iter().collect();
            let value = self.hoist_numeric_continuations(value, &mut code)?;
            if result == Ty::Void {
                code.extend([Instruction::Eval(value), Instruction::Return(None)]);
            } else {
                code.push(Instruction::Return(Some(value)));
            }
            return Ok((code, result));
        }
        let Some(result) = result else {
            return Err(error(
                "E_FUNCTION_TYPE: write the result type of a function value with statements",
            ));
        };
        let (mut code, returned) = Checker::statements(self, scope, &syntax.body)?;
        if !returned {
            if result != Ty::Void {
                return Err(error("missing return on a control-flow path"));
            }
            code.push(Instruction::Return(None));
        }
        Ok((code, result))
    }
    /// A function value may be called again, so it keeps the objects it owns.
    pub(super) fn stays_kept(&self, name: &str, binding: &Binding) -> Result<(), String> {
        if binding.ty.owner() && self.kept_variables.contains(&binding.index) {
            return Err(error(format!(
                "E_CAPTURE: {name} belongs to the function value, which may be called again, so it cannot be moved out"
            )));
        }
        Ok(())
    }
    /// The outer bindings that the body uses, read where the value is made. A
    /// `lent` lambda ends with the call that it is an argument of, so it borrows.
    fn captures(
        &mut self,
        scope: &mut Scope,
        syntax: &LambdaSyntax,
        lent: bool,
    ) -> Result<Vec<Capture>, String> {
        self.declarations.makes_lambda.set(true);
        let params = syntax.params.iter().map(|(_, name)| Some(name.clone()));
        let mut names = BTreeSet::new();
        let mut sets = BTreeSet::new();
        // The names that are bound now. `None` starts a block.
        let mut bound: Vec<Option<String>> = params.collect();
        let mut body = syntax.body.clone();
        generics::walk_body(&mut body, &mut |node| {
            let outer = |name: &String| !bound.iter().flatten().any(|inner| inner == name);
            match node {
                generics::Node::Open => bound.push(None),
                generics::Node::Bind(name) => bound.push(Some(name.to_owned())),
                generics::Node::Close => while let Some(Some(_)) = bound.pop() {},
                generics::Node::Place(Expr::Name(name))
                    if outer(name) && scope.contains_key(name.as_str()) =>
                {
                    names.insert(name.clone());
                    sets.insert(name.clone());
                }
                generics::Node::Expr(Expr::Name(name)) if outer(name) => {
                    names.insert(name.clone());
                }
                _ => {}
            }
            Ok(())
        })?;
        let mut captures = Vec::new();
        for name in names {
            let Some(binding) = scope.get(&name) else {
                continue;
            };
            let ty = binding.ty;
            let changed = match binding.flavor.writable() {
                true => BindingFlavor::RebindMut,
                false => BindingFlavor::Rebind,
            };
            // A variable that moves in stays the value's own, so it can change it.
            let (access, flavor) = match (sets.contains(&name), ty.owner()) {
                (true, true) => (Access::Own, changed),
                (true, false) => (Access::Copy, BindingFlavor::Rebind),
                (false, true) if !lent && binding.flavor.writable() => {
                    (Access::Own, BindingFlavor::MutableValue)
                }
                (false, true) => (Access::Read, BindingFlavor::Read),
                (false, false) => (Access::Copy, BindingFlavor::Read),
            };
            if !self.declarations.captured(ty) {
                return Err(error(format!(
                    "E_CAPTURE: a function value cannot keep {name}, because of its type"
                )));
            }
            let set = sets.contains(&name);
            let value = if set {
                let refused = if syntax.worker {
                    "because several tasks may hold the function"
                } else if lent {
                    "which is declared outside it, because it is only lent to the call"
                } else if self.kept_variables.contains(&binding.index) {
                    "which the function value around it keeps"
                } else if ty.owner() && !self.replaceable(ty) {
                    "because a value of its type cannot be replaced"
                } else if !binding.flavor.rebinds() {
                    "which is not declared with `let`"
                } else {
                    ""
                };
                if !refused.is_empty() {
                    return Err(error(format!(
                        "E_CAPTURE: a function value cannot set {name}, {refused}"
                    )));
                }
                // The variable moves in, so that there is only one of it.
                self.consume(scope, &name)?.expect(ty, ty.owner())?
            } else if !ty.owner() || lent {
                self.expression(scope, &Expr::Name(name.clone()))?
                    .expect(ty, false)?
            } else if binding.access == Access::Own {
                self.consume(scope, &name)?.expect(ty, true)?
            } else {
                return Err(error(format!(
                    "E_CAPTURE: {name} {ONLY_LENT}; take it as a rebind parameter"
                )));
            };
            captures.push(Capture {
                name,
                ty,
                value,
                set,
                access,
                flavor,
            });
        }
        if captures.len() > MAX_CAPTURES {
            return Err(error("E_CAPTURE: a function value can keep 16 values"));
        }
        Ok(captures)
    }
    /// Calls `receiver`, which has a function type. The call only borrows it. When
    /// the call may wait, that loan and those of the arguments last until it ends,
    /// so it has to be awaited `at_once`.
    pub(super) fn function_call(
        &mut self,
        scope: &mut Scope,
        receiver: TypedValue,
        args: &[Expr],
        at_once: bool,
    ) -> Result<TypedValue, String> {
        let (Ty::Function(index) | Ty::Worker(index)) = receiver.ty else {
            return Err(error("unsupported callable expression"));
        };
        let (suspends, formals, result, targets) = {
            let ty = &self.declarations.function_types.borrow()[index];
            let formals: Vec<_> = ty.params.iter().copied().map(formal).collect();
            (ty.suspends, formals, ty.result, ty.targets.clone())
        };
        if suspends {
            if self.state_guard.is_some() {
                return Err(error("suspending helper in state guard"));
            }
            if !at_once {
                return Err(error(
                    "E_BORROW_SUSP_CALL_REQUIRES_IMMEDIATE_AWAIT: a call of a susp fnc value borrows the value until it ends, so write `await` directly before it",
                ));
            }
            if !self.can_suspend() {
                return Err(error("suspending call requires suspendable owner"));
            }
            stays_here(result)?;
        }
        if args.iter().any(|arg| matches!(arg, Expr::NamedArg(..))) {
            return Err(error("a function type has no parameter names"));
        }
        let arguments = self.call_arguments(scope, args, &formals, true, None, !suspends)?;
        Self::no_rows(&arguments)?;
        let value = Value::InterfaceCall(targets, Box::new(receiver.value), arguments);
        if suspends {
            let Ty::Future(id) = self.declarations.future_type(result) else {
                unreachable!()
            };
            self.uses_cli = true;
            return Ok(TypedValue::owned(Ty::CallFuture(id), value));
        }
        Ok(if result.owner() {
            TypedValue::owned(result, value)
        } else {
            TypedValue::plain(result, value)
        })
    }
    /// Runtime parts that code checked by `inner` needs.
    pub(super) fn adopt_uses(&mut self, inner: &Checker<'_>) {
        self.uses_text |= inner.uses_text;
        self.uses_arrays |= inner.uses_arrays;
        self.uses_channel_probe |= inner.uses_channel_probe;
        self.starts_channels |= inner.starts_channels;
        self.uses_futures |= inner.uses_futures;
        self.uses_cleanup |= inner.uses_cleanup;
        self.uses_nio |= inner.uses_nio;
        self.uses_files |= inner.uses_files;
        self.uses_http_get |= inner.uses_http_get;
        self.uses_durable_calls |= inner.uses_durable_calls;
        self.uses_env |= inner.uses_env;
        self.uses_stdout |= inner.uses_stdout;
        self.uses_process |= inner.uses_process;
        self.uses_cli |= inner.uses_cli;
        self.awaits_future |= inner.awaits_future;
        self.uses_pop |= inner.uses_pop;
        self.uses_codepoints |= inner.uses_codepoints;
        self.uses_double_text |= inner.uses_double_text;
        self.uses_split |= inner.uses_split;
        self.uses_dispatch |= inner.uses_dispatch;
        self.uses_array_set |= inner.uses_array_set;
    }
}
