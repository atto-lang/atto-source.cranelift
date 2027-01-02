//! Generic classes, interfaces, enums and functions, compiled as one concrete copy per use
//! (atto-spec generic-callables-v1). The pass runs after linking and before any
//! declaration is resolved, so the checker only ever sees concrete types.
//!
//! A type argument is resolved where it is written. Inside a copy it is kept as
//! `$unit.<index>.<name>`, which names the same declaration from every file.
//! A call may leave its type arguments out; `inference` then finds them.
use super::*;
use inference::{Answer, Answers, MethodKey, Site, Target, Templates};

const MAX_COPIES: usize = 256;
/// `f<T>` calling `f<Pair<T, T>>` doubles the name of each copy.
const MAX_COPY_NAME: usize = 1024;
pub(super) const UNIT: &str = "$unit";

/// What a type argument has to be.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Limit {
    /// `eq` can compare its values.
    Eq,
    /// Its values can go to a task and come back as the result of one.
    Sendable,
}
/// `T`, or `T: Eq` with a limit. `T = int` is used where nothing else says what
/// `T` is.
#[derive(Clone)]
pub(super) struct TypeParameter {
    pub(super) name: String,
    pub(super) limit: Option<Limit>,
    pub(super) default: Option<TypeSyntax>,
}
impl TypeParameter {
    /// Whether the receiver of a method names the parameters of its class. It
    /// may leave out a limit, but not add one.
    pub(super) fn repeats(receiver: &[Self], class: &[Self]) -> bool {
        receiver.len() == class.len()
            && receiver.iter().zip(class).all(|(own, of)| {
                own.name == of.name
                    && own.default.is_none()
                    && (own.limit.is_none() || own.limit == of.limit)
            })
    }
}

/// Types that `resolve_type` handles before any declaration.
const RESERVED: &[&str] = &[
    "ActorMail",
    "ActorRef",
    "ActorSlot",
    "ActorTargets",
    "ActorTargetsBuilder",
    "Array",
    "Borrow",
    "Channel",
    "Future",
    "InvertedArray",
    "Option",
    "Result",
    "Shared",
    "TaskFuture",
    "TryWriteResult",
];

/// Whether `name` already means a type everywhere.
pub(super) fn is_type_word(name: &str) -> bool {
    RESERVED.contains(&name)
        || primitive_type(name).is_some()
        || crate::frontend::primitive_spelling::is_type_name(name)
}

impl Parser {
    /// `<T, U: Eq>` after a declared name.
    pub(super) fn type_parameters(&mut self) -> Result<Vec<TypeParameter>, String> {
        let mut names: Vec<TypeParameter> = Vec::new();
        if !self.eat("<") {
            return Ok(names);
        }
        loop {
            let name = self.name()?;
            if is_type_word(&name) {
                return Err(error(format!("E_GENERIC: {name} is already a type")));
            }
            if names.iter().any(|known| known.name == name) {
                return Err(error(format!("E_GENERIC: duplicate type parameter {name}")));
            }
            let limit = if !self.eat(":") {
                None
            } else if self.eat("Eq") {
                Some(Limit::Eq)
            } else if self.eat("Sendable") {
                Some(Limit::Sendable)
            } else {
                return Err(error(format!(
                    "E_GENERIC: Eq and Sendable are the only limits of a type parameter, found {}",
                    self.peek()
                )));
            };
            if limit.is_some() && matches!(self.peek(), "+" | "&") {
                return Err(error(
                    "E_GENERIC: a type parameter has at most one limit yet",
                ));
            }
            let default = if self.eat("=") {
                Some(self.ty(0)?)
            } else {
                None
            };
            names.push(TypeParameter {
                name,
                limit,
                default,
            });
            if names.len() > 4 {
                return Err(error("type parameter limit"));
            }
            if !self.eat(",") {
                break;
            }
        }
        self.need(">")?;
        for (at, parameter) in names.iter().enumerate() {
            let later = |name: &str| names[at..].iter().any(|known| known.name == name);
            if parameter
                .default
                .as_ref()
                .is_some_and(|ty| mentions(ty, &later))
            {
                return Err(error(format!(
                    "E_GENERIC: the default of {} may use only the type parameters before it",
                    parameter.name
                )));
            }
        }
        Ok(names)
    }
    /// Builders are made per written `ActorTargets<T>`, before copies exist.
    pub(super) fn no_targets_since(&self, count: usize) -> Result<(), String> {
        if self.targets.len() == count {
            return Ok(());
        }
        Err(error(
            "E_GENERIC: ActorTargets is not supported in a generic declaration yet",
        ))
    }
    /// One type argument: a type, or `T = type` for the parameter `T`.
    pub(super) fn type_argument(&mut self, depth: usize) -> Result<TypeSyntax, String> {
        if self.tokens.get(self.at + 1).is_none_or(|next| next != "=") {
            return self.ty(depth);
        }
        let label = self.name()?;
        self.need("=")?;
        Ok(labeled(&label, self.ty(depth)?))
    }
    /// The type arguments of `name<int>(...)`. Without a closing `>` directly
    /// before `(`, the `<` is a comparison and nothing is read.
    pub(super) fn call_type_arguments(&mut self, callee: &Expr) -> Option<Vec<TypeSyntax>> {
        if !matches!(callee, Expr::Name(_) | Expr::Member(..)) {
            return None;
        }
        self.type_arguments_before(|parser| parser.peek() == "(")
    }
    /// `Poll<int>` directly before the `.` of a variant or the fields of a
    /// struct. A comparison never has a `.` or `{ name:` there.
    pub(super) fn variant_owner(&mut self, owner: &Expr) -> Option<Expr> {
        let name = owner_path(owner)?;
        let args = self.type_arguments_before(|parser| {
            parser.peek() == "."
                || parser.peek() == "{"
                    && parser.tokens.get(parser.at + 2).is_some_and(|v| v == ":")
        })?;
        Some(owner_type(name, args))
    }
    /// `Poll.Pending with <T=int>`, which means `Poll<T=int>.Pending`.
    pub(super) fn variant_clause(&mut self, value: &mut Expr) -> Result<bool, String> {
        if self.peek() != "with" || self.tokens.get(self.at + 1).is_none_or(|next| next != "<") {
            return Ok(false);
        }
        let variant = match value {
            Expr::Call(callee, _) | Expr::Variant(callee, _) => callee.as_mut(),
            value => value,
        };
        let (path, owner, name) = match variant {
            Expr::Member(owner, name) if matches!(owner.as_ref(), Expr::Type(_)) => {
                return Err(error(format!(
                    "E_GENERIC: the type arguments of {name} are given twice"
                )));
            }
            Expr::Member(owner, name) => (owner_path(owner), owner, name),
            _ => return Err(error(CLAUSE)),
        };
        let path = path.ok_or_else(|| error(CLAUSE))?;
        self.at += 2;
        let mut args = Vec::new();
        loop {
            if args.len() == 4 {
                return Err(error(format!(
                    "E_GENERIC: {name} has more than 4 type arguments"
                )));
            }
            args.push(self.type_argument(0)?);
            if !self.eat(",") {
                break;
            }
        }
        self.need(">")?;
        **owner = owner_type(path, args);
        Ok(true)
    }
    /// `<int, E=String>`, if what comes after it fits. Otherwise the `<` is a
    /// comparison and nothing is read.
    fn type_arguments_before(&mut self, fits: impl Fn(&Self) -> bool) -> Option<Vec<TypeSyntax>> {
        if self.peek() != "<" {
            return None;
        }
        let (at, targets) = (self.at, self.targets.len());
        self.at += 1;
        let mut args = Vec::new();
        while let Ok(ty) = self.type_argument(0) {
            args.push(ty);
            if args.len() < 4 && self.eat(",") {
                continue;
            }
            if self.eat(">") && fits(self) {
                return Some(args);
            }
            break;
        }
        self.at = at;
        self.targets.truncate(targets);
        None
    }
}

const CLAUSE: &str = "E_GENERIC: `with <T=int>` gives type arguments to a variant of an enum";
/// `Poll` or `module.Poll`.
fn owner_path(owner: &Expr) -> Option<Vec<String>> {
    match owner {
        Expr::Name(name) => Some(vec![name.clone()]),
        Expr::Member(module, name) => match module.as_ref() {
            Expr::Name(module) => Some(vec![module.clone(), name.clone()]),
            _ => None,
        },
        _ => None,
    }
}
fn path_expr(path: &[String]) -> Expr {
    let mut names = path.iter().cloned();
    let first = Expr::Name(names.next().expect("a name"));
    names.fold(first, |owner, name| Expr::Member(Box::new(owner), name))
}
fn owner_type(name: Vec<String>, args: Vec<TypeSyntax>) -> Expr {
    Expr::Type(TypeSyntax {
        name,
        args,
        lifetime: None,
    })
}

const LABEL: &str = "$named";
/// The type argument `label = ty`.
pub(super) fn labeled(label: &str, ty: TypeSyntax) -> TypeSyntax {
    TypeSyntax {
        name: vec![LABEL.into(), label.to_owned()],
        args: vec![ty],
        lifetime: None,
    }
}
fn mentions(ty: &TypeSyntax, names: &dyn Fn(&str) -> bool) -> bool {
    matches!(ty.name.as_slice(), [name] if names(name))
        || ty.args.iter().any(|ty| mentions(ty, names))
}
/// A suspending function or lambda may go on in another thread, so a type
/// parameter in its signature needs `T: Sendable` (atto-spec,
/// `language/generic-callables-v1.md`). Classes and methods cannot say that: a
/// call of a suspending method checks its type arguments.
pub(super) fn waits_with_sendable(function: &mut RawFunction) -> Result<(), String> {
    let open: Vec<_> = (function.type_parameters.iter())
        .filter(|parameter| parameter.limit != Some(Limit::Sendable))
        .map(|parameter| parameter.name.clone())
        .collect();
    let refuse = |what: &str, types: &[&TypeSyntax]| {
        let used = |name: &&String| {
            let is = |written: &str| written == name.as_str();
            types.iter().any(|ty| mentions(ty, &is))
        };
        open.iter().find(used).map_or(Ok(()), |name| {
            Err(error(format!(
                "E_GENERIC_BOUND: a suspending {what} takes or returns a value of type {name}, and may go on in another thread; declare <{name}: Sendable>"
            )))
        })
    };
    if open.is_empty() {
        return Ok(());
    }
    if function.suspends {
        let params = function.params.iter().map(|param| &param.ty);
        let types: Vec<_> = params.chain([&function.result]).collect();
        refuse("function", &types)?;
    }
    walk_function(function, &mut |node| match node {
        Node::Expr(Expr::Function(lambda)) if lambda.suspends => {
            let params = lambda.params.iter().filter_map(|(ty, _)| ty.as_ref());
            let types: Vec<_> = params.chain(&lambda.result).collect();
            refuse("lambda", &types)
        }
        _ => Ok(()),
    })
}
/// Type arguments in the order of the parameters, as far as they are given:
/// first by position, then by name (atto-spec 02-types-and-patterns).
pub(super) fn arrange(
    name: &str,
    parameters: &[TypeParameter],
    arguments: &[TypeSyntax],
) -> Result<Vec<Option<TypeSyntax>>, String> {
    if arguments.len() > parameters.len() {
        return Err(error(format!(
            "E_GENERIC: {name} takes {} type arguments, found {}",
            parameters.len(),
            arguments.len()
        )));
    }
    let mut found = vec![None; parameters.len()];
    let mut by_name = false;
    for (position, argument) in arguments.iter().enumerate() {
        let (at, ty) = match (argument.name.as_slice(), argument.args.as_slice()) {
            ([marker, label], [ty]) if marker == LABEL => {
                by_name = true;
                let mut names = parameters.iter().map(|parameter| &parameter.name);
                let at = names.position(|name| name == label).ok_or_else(|| {
                    error(format!("E_GENERIC: {name} has no type parameter {label}"))
                })?;
                (at, ty)
            }
            _ if by_name => {
                return Err(error(
                    "E_GENERIC: a type argument without a name follows a named one",
                ));
            }
            _ => (position, argument),
        };
        if found[at].replace(ty.clone()).is_some() {
            return Err(error(format!(
                "E_GENERIC: {} of {name} is given twice",
                parameters[at].name
            )));
        }
    }
    Ok(found)
}

/// A type or call reached by `walk`. The outermost type is given; an expression
/// is given before its parts.
pub(super) enum Node<'a> {
    Type(&'a mut TypeSyntax),
    Expr(&'a mut Expr),
    /// The target of an assignment, before its parts.
    Place(&'a mut Expr),
    /// An assignment, before its target.
    Store(&'a Expr, &'a Expr),
    /// A block starts, a local gets its name, and the block ends.
    Open,
    Bind(&'a str),
    Close,
}
pub(super) type Visit<'a> = dyn FnMut(Node<'_>) -> Result<(), String> + 'a;

pub(super) fn walk_parameters(
    parameters: &mut [Parameter],
    visit: &mut Visit<'_>,
) -> Result<(), String> {
    parameters
        .iter_mut()
        .try_for_each(|parameter| visit(Node::Type(&mut parameter.ty)))
}
fn walk_defaults(parameters: &mut [TypeParameter], visit: &mut Visit<'_>) -> Result<(), String> {
    let mut defaults = parameters.iter_mut().flat_map(|known| &mut known.default);
    defaults.try_for_each(|ty| visit(Node::Type(ty)))
}
fn walk_function(function: &mut RawFunction, visit: &mut Visit<'_>) -> Result<(), String> {
    walk_defaults(&mut function.type_parameters, visit)?;
    walk_parameters(&mut function.params, visit)?;
    visit(Node::Type(&mut function.result))?;
    walk_scope(names(&function.params), &mut function.body, visit)
}
pub(super) fn walk_fields(fields: &mut [RawField], visit: &mut Visit<'_>) -> Result<(), String> {
    for field in fields {
        visit(Node::Type(&mut field.ty))?;
        if let Some(init) = &mut field.init {
            walk_expr(init, visit)?;
        }
    }
    Ok(())
}
pub(super) fn walk_class(class: &mut RawClass, visit: &mut Visit<'_>) -> Result<(), String> {
    walk_defaults(&mut class.type_parameters, visit)?;
    walk_fields(&mut class.fields, visit)?;
    for method in &mut class.methods {
        walk_function(method, visit)?;
    }
    if let Some(constructor) = &mut class.constructor {
        walk_parameters(&mut constructor.params, visit)?;
        walk_scope(names(&constructor.params), &mut constructor.body, visit)?;
    }
    class
        .implements
        .iter_mut()
        .try_for_each(|ty| visit(Node::Type(ty)))
}
fn walk_interface(interface: &mut RawInterface, visit: &mut Visit<'_>) -> Result<(), String> {
    walk_defaults(&mut interface.type_parameters, visit)?;
    for method in &mut interface.methods {
        walk_parameters(&mut method.params, visit)?;
        visit(Node::Type(&mut method.result))?;
    }
    interface
        .parents
        .iter_mut()
        .try_for_each(|ty| visit(Node::Type(ty)))
}
fn walk_actor(actor: &mut RawActor, visit: &mut Visit<'_>) -> Result<(), String> {
    for (input, output) in actor.contract.iter_mut().chain(&mut actor.pipe_contract) {
        visit(Node::Type(input))?;
        visit(Node::Type(output))?;
    }
    walk_fields(&mut actor.fields, visit)?;
    walk_function(&mut actor.receive, visit)?;
    let hooks = actor
        .init
        .iter_mut()
        .chain(&mut actor.on_start)
        .chain(&mut actor.retire)
        .chain(&mut actor.members);
    for (hook, _) in hooks {
        walk_function(hook, visit)?;
    }
    for block in &mut actor.migrations {
        block.walk(visit)?;
    }
    Ok(())
}
pub(super) fn walk_unit(unit: &mut RawUnit, visit: &mut Visit<'_>) -> Result<(), String> {
    for class in &mut unit.classes {
        walk_class(class, visit)?;
    }
    for class in &mut unit.errors {
        class.walk(visit)?;
    }
    for interface in &mut unit.interfaces {
        walk_interface(interface, visit)?;
    }
    for actor in &mut unit.actors {
        walk_actor(actor, visit)?;
    }
    for function in &mut unit.functions {
        walk_function(function, visit)?;
    }
    for item in &mut unit.enums {
        walk_defaults(&mut item.type_parameters, visit)?;
        item.types_mut().try_for_each(|ty| visit(Node::Type(ty)))?;
    }
    for item in &mut unit.consts {
        if let Some(ty) = &mut item.ty {
            visit(Node::Type(ty))?;
        }
    }
    unit.targets
        .iter_mut()
        .try_for_each(|ty| visit(Node::Type(ty)))
}
fn names(parameters: &[Parameter]) -> impl Iterator<Item = &String> {
    parameters.iter().map(|parameter| &parameter.name)
}
/// A block in which `names` are bound.
fn walk_scope<'n>(
    names: impl IntoIterator<Item = &'n String>,
    body: &mut [Stmt],
    visit: &mut Visit<'_>,
) -> Result<(), String> {
    visit(Node::Open)?;
    names
        .into_iter()
        .try_for_each(|name| visit(Node::Bind(name)))?;
    walk_statements(body, visit)?;
    visit(Node::Close)
}
pub(super) fn walk_body(body: &mut [Stmt], visit: &mut Visit<'_>) -> Result<(), String> {
    walk_scope([], body, visit)
}
fn walk_statements(body: &mut [Stmt], visit: &mut Visit<'_>) -> Result<(), String> {
    body.iter_mut()
        .try_for_each(|statement| walk_statement(statement, visit))
}
fn walk_statement(statement: &mut Stmt, visit: &mut Visit<'_>) -> Result<(), String> {
    match statement {
        Stmt::Let(name, ty, value, _) => {
            if let Some(ty) = ty {
                visit(Node::Type(ty))?;
            }
            walk_expr(value, visit)?;
            visit(Node::Bind(name))
        }
        Stmt::TupleLet(names, value, _) => {
            walk_expr(value, visit)?;
            names.iter().try_for_each(|name| visit(Node::Bind(name)))
        }
        Stmt::InitField(_, value)
        | Stmt::Panic(value)
        | Stmt::Throw(value)
        | Stmt::Raise(value)
        | Stmt::Give(value)
        | Stmt::Eval(value) => walk_expr(value, visit),
        Stmt::Set(place, value) => {
            visit(Node::Store(place, value))?;
            visit(Node::Place(place))?;
            walk_expr(place, visit)?;
            walk_expr(value, visit)
        }
        Stmt::WriteChannel(place, value) => {
            walk_expr(place, visit)?;
            walk_expr(value, visit)
        }
        Stmt::For(init, condition, step, body) => {
            visit(Node::Open)?;
            walk_statement(init, visit)?;
            walk_expr(condition, visit)?;
            walk_body(step, visit)?;
            walk_body(body, visit)?;
            visit(Node::Close)
        }
        Stmt::ForEach(name, _, values, body) => {
            walk_expr(values, visit)?;
            walk_scope([&*name], body, visit)
        }
        Stmt::Loop(body) => walk_body(body, visit),
        Stmt::Break | Stmt::Continue | Stmt::Cooperate | Stmt::Cover(_) => Ok(()),
        Stmt::ActorMatch(value, arms) => {
            walk_expr(value, visit)?;
            for (ty, name, body) in arms {
                visit(Node::Type(ty))?;
                walk_scope([&*name], body, visit)?;
            }
            Ok(())
        }
        Stmt::TryWriteMatch(value, arms) => {
            walk_expr(value, visit)?;
            arms.iter_mut()
                .try_for_each(|(_, name, body)| walk_scope(&*name, body, visit))
        }
        Stmt::EnumMatch(value, arms) => {
            walk_expr(value, visit)?;
            for (pattern, body) in arms {
                walk_pattern(pattern, visit)?;
                walk_body(body, visit)?;
                visit(Node::Close)?;
            }
            Ok(())
        }
        Stmt::Try(body, name, catch) => {
            walk_body(body, visit)?;
            walk_scope([&*name], catch, visit)
        }
        Stmt::TaskScope(body) | Stmt::Callback(_, body) => walk_body(body, visit),
        Stmt::Protect(body, cleanup) => {
            walk_body(body, visit)?;
            for (_, ty, value) in &mut cleanup.captures {
                visit(Node::Type(ty))?;
                walk_expr(value, visit)?;
            }
            let names = cleanup.captures.iter().map(|(name, _, _)| name);
            walk_scope(names, &mut cleanup.body, visit)
        }
        Stmt::Return(value) => value
            .iter_mut()
            .try_for_each(|value| walk_expr(value, visit)),
        Stmt::If(condition, yes, no) => {
            walk_expr(condition, visit)?;
            walk_body(yes, visit)?;
            walk_body(no, visit)
        }
    }
}
/// Opens the block of a match arm.
fn walk_pattern(pattern: &mut enums::Pattern, visit: &mut Visit<'_>) -> Result<(), String> {
    visit(Node::Open)?;
    pattern
        .names()
        .try_for_each(|name| visit(Node::Bind(name)))?;
    match pattern.guard_mut() {
        Some(guard) => walk_expr(guard, visit),
        None => Ok(()),
    }
}
pub(super) fn walk_expr(expr: &mut Expr, visit: &mut Visit<'_>) -> Result<(), String> {
    visit(Node::Expr(expr))?;
    match expr {
        Expr::Int(_)
        | Expr::Double(_)
        | Expr::Bool(_)
        | Expr::Text(_)
        | Expr::Name(_)
        | Expr::Sleep(_)
        | Expr::Symbol(_)
        | Expr::Caught(_, None) => Ok(()),
        Expr::IsError(_, ty) | Expr::Caught(_, Some(ty)) => visit(Node::Type(ty)),
        Expr::Member(value, _)
        | Expr::Prefix(_, value)
        | Expr::NamedArg(_, value)
        | Expr::Cover(_, value)
        | Expr::SelectPlan(value)
        | Expr::Early(value) => walk_expr(value, visit),
        Expr::Lambda(name, _, value) => {
            visit(Node::Open)?;
            visit(Node::Bind(name))?;
            walk_expr(value, visit)?;
            visit(Node::Close)
        }
        Expr::Function(lambda) => {
            for (ty, _) in &mut lambda.params {
                if let Some(ty) = ty {
                    visit(Node::Type(ty))?;
                }
            }
            if let Some(ty) = &mut lambda.result {
                visit(Node::Type(ty))?;
            }
            let names = lambda.params.iter().map(|(_, name)| name);
            walk_scope(names, &mut lambda.body, visit)
        }
        Expr::Index(left, right)
        | Expr::Binary(_, left, right)
        | Expr::TryChannelWrite(left, right)
        | Expr::StartChannelWrite(left, right) => {
            walk_expr(left, visit)?;
            walk_expr(right, visit)
        }
        Expr::Call(callee, arguments) => {
            walk_expr(callee, visit)?;
            arguments
                .iter_mut()
                .try_for_each(|value| walk_expr(value, visit))
        }
        Expr::Generic(callee, arguments) => {
            for ty in arguments {
                visit(Node::Type(ty))?;
            }
            walk_expr(callee, visit)
        }
        Expr::New(ty, arguments) | Expr::Spawn(ty, arguments, _, _) => {
            visit(Node::Type(ty))?;
            arguments
                .iter_mut()
                .try_for_each(|value| walk_expr(value, visit))
        }
        Expr::Choose(test, yes, no) => {
            walk_expr(test, visit)?;
            walk_expr(yes, visit)?;
            walk_expr(no, visit)
        }
        Expr::Try(attempt) => walk_statements(attempt, visit),
        Expr::Arm(before, value) => {
            // The value sees what the arm binds.
            visit(Node::Open)?;
            walk_statements(before, visit)?;
            walk_expr(value, visit)?;
            visit(Node::Close)
        }
        Expr::StateGuard(_, name, body, result) => {
            // The result sees what the body binds.
            visit(Node::Open)?;
            visit(Node::Bind(name))?;
            walk_statements(body, visit)?;
            result
                .iter_mut()
                .try_for_each(|value| walk_expr(value, visit))?;
            visit(Node::Close)
        }
        Expr::PipeBuffer(ty, value) | Expr::ChannelNew(ty, value) => {
            visit(Node::Type(ty))?;
            walk_expr(value, visit)
        }
        Expr::Task(ty, body) => {
            if let Some(ty) = ty {
                visit(Node::Type(ty))?;
            }
            walk_body(body, visit)
        }
        Expr::List(values) => values
            .iter_mut()
            .try_for_each(|value| walk_expr(value, visit)),
        Expr::SelectStatic(ty, arms) => {
            visit(Node::Type(ty))?;
            for arm in arms {
                walk_expr(&mut arm.endpoint, visit)?;
                if let Some(ty) = &mut arm.annotation {
                    visit(Node::Type(ty))?;
                }
                visit(Node::Open)?;
                visit(Node::Bind(&arm.binding))?;
                walk_expr(&mut arm.arm, visit)?;
                visit(Node::Close)?;
            }
            Ok(())
        }
        Expr::Variant(value, fields) => {
            walk_expr(value, visit)?;
            fields
                .iter_mut()
                .try_for_each(|(_, value)| walk_expr(value, visit))
        }
        Expr::Type(ty) => visit(Node::Type(ty)),
        Expr::Match(ty, value, arms) => {
            if let Some(ty) = ty {
                visit(Node::Type(ty))?;
            }
            walk_expr(value, visit)?;
            for (pattern, value) in arms {
                walk_pattern(pattern, visit)?;
                walk_expr(value, visit)?;
                visit(Node::Close)?;
            }
            Ok(())
        }
    }
}

enum Copy {
    Class(RawClass),
    Interface(RawInterface),
    Enum(enums::RawEnum),
    Function(RawFunction),
}
#[derive(Default)]
struct Expander {
    /// Imports of each unit, by local name.
    imports: Vec<HashMap<String, usize>>,
    named: Vec<namespace::Named>,
    /// The units that are imported namespaces.
    facades: HashSet<usize>,
    /// Copies of functions of other files, by the unit that calls each: the name
    /// used there, and the unit and name of the copy.
    called: Vec<(usize, String, (usize, String))>,
    reach: Vec<Reach>,
    /// Classes, interfaces and enums that are not generic, and whether each is
    /// public.
    types: HashMap<(usize, String), Visibility>,
    actors: HashSet<(usize, String)>,
    classes: HashMap<(usize, String), RawClass>,
    interfaces: HashMap<(usize, String), RawInterface>,
    enums: HashMap<(usize, String), enums::RawEnum>,
    /// By unit, name and parameter count, like every other function.
    functions: HashMap<(usize, String, usize), RawFunction>,
    /// Generic methods of the classes that exist, with the types of their class
    /// in place.
    methods: HashMap<MethodKey, RawFunction>,
    /// The names and parameter counts of all generic methods.
    method_names: HashSet<(String, usize)>,
    /// The units that hold the shared methods of `Option` and `Result`.
    members: HashMap<members::Of, usize>,
    /// The functions that are not generic.
    plain: HashSet<(usize, String, usize)>,
    made: HashSet<(usize, String, Option<usize>)>,
    templates: Templates,
    /// What the checker found for calls without type arguments.
    answers: Answers,
    /// The next call of this kind in the declaration that is read now.
    site: Site,
    /// Copies whose own types and calls are still to be expanded.
    queue: VecDeque<(usize, Copy)>,
    /// `T` of each `InvertedArray<T>` whose `T` is a copy, by the unit that writes it.
    stores: Vec<(usize, TypeSyntax)>,
    /// Copies of methods, made once their class is there.
    method_queue: VecDeque<(MethodKey, String, Vec<TypeSyntax>)>,
}

/// Replaces every generic use in `units` by a concrete copy. A call without
/// type arguments that has no answer yet stays an open site.
pub(super) fn expand(units: &mut [RawUnit], answers: &Answers) -> Result<Templates, String> {
    let mut expander = Expander {
        answers: answers.clone(),
        ..Expander::default()
    };
    for (index, unit) in units.iter_mut().enumerate() {
        expander.declare(index, unit)?;
    }
    for (index, unit) in units.iter_mut().enumerate() {
        expander.site = (index, String::new(), 0);
        walk_unit(unit, &mut |node| expander.node(index, node))?;
    }
    let mut waited = 0;
    loop {
        let Some((index, copy)) = expander.queue.pop_front() else {
            let Some((key, name, arguments)) = expander.method_queue.pop_front() else {
                break;
            };
            // A method of a class that only another method's copy will name.
            if !expander.methods.contains_key(&key) && waited < expander.method_queue.len() {
                waited += 1;
                expander.method_queue.push_back((key, name, arguments));
                continue;
            }
            waited = 0;
            let method = expander.method_copy(&key, name, &arguments)?;
            let (unit, class, ..) = &key;
            units[*unit]
                .classes
                .iter_mut()
                .find(|known| known.name == *class)
                .ok_or_else(|| error(format!("E_GENERIC: no class {class}")))?
                .methods
                .push(method);
            continue;
        };
        match copy {
            Copy::Class(mut class) => {
                expander.site = (index, class.name.clone(), 0);
                walk_class(&mut class, &mut |node| expander.node(index, node))?;
                units[index].classes.push(class);
            }
            Copy::Interface(mut interface) => {
                walk_interface(&mut interface, &mut |node| expander.node(index, node))?;
                units[index].interfaces.push(interface);
            }
            Copy::Enum(mut item) => {
                item.types_mut().try_for_each(|ty| expander.ty(index, ty))?;
                units[index].enums.push(item);
            }
            Copy::Function(mut function) => {
                let arity = function.params.len();
                expander.site = (index, format!("{}/{arity}", function.name), 0);
                walk_function(&mut function, &mut |node| expander.node(index, node))?;
                units[index].functions.push(function);
            }
        }
    }
    for (unit, local, copy) in std::mem::take(&mut expander.called) {
        units[unit].named.functions.insert(local, copy);
    }
    expander.remember_signatures()?;
    expander.remember_enums();
    for (unit, row) in expander.stores {
        units[unit].stores.push(row);
    }
    let mut templates = expander.templates;
    templates.functions = expander.functions;
    templates.enums = expander.enums;
    templates.methods = expander.methods;
    templates.members = expander.members;
    Ok(templates)
}

impl Expander {
    /// Moves the generic declarations out of `unit` and records its types.
    fn declare(&mut self, index: usize, unit: &mut RawUnit) -> Result<(), String> {
        self.imports.push(unit.imports.clone());
        self.named.push(unit.named.clone());
        self.reach.push(unit.reach.clone());
        if unit.facade {
            self.facades.insert(index);
        }
        if let Some(of) = unit.members_of {
            self.members.insert(of, index);
        }
        let key = |name: &str| (index, name.to_owned());
        let (generic_interfaces, plain): (Vec<_>, Vec<_>) = std::mem::take(&mut unit.interfaces)
            .into_iter()
            .partition(|interface| !interface.type_parameters.is_empty());
        for interface in &plain {
            self.types.insert(key(&interface.name), interface.public);
        }
        unit.interfaces = plain;
        let (generic_enums, plain): (Vec<_>, Vec<_>) = std::mem::take(&mut unit.enums)
            .into_iter()
            .partition(|item| !item.type_parameters.is_empty());
        for item in &plain {
            self.types.insert(key(&item.name), item.public);
        }
        unit.enums = plain;
        for actor in &unit.actors {
            self.actors.insert(key(&actor.name));
        }
        let (generic, plain): (Vec<_>, Vec<_>) = std::mem::take(&mut unit.classes)
            .into_iter()
            .partition(|class| !class.type_parameters.is_empty());
        for class in &plain {
            self.types.insert(key(&class.name), class.public);
        }
        let mut parameters = Vec::new();
        for class in plain.iter().chain(&generic) {
            parameters.extend(self.declare_methods(class)?);
        }
        unit.classes = plain;
        for class in &mut unit.classes {
            self.take_methods(index, class);
        }
        for class in generic {
            let key = key(&class.name);
            if RESERVED.contains(&class.name.as_str())
                || self.types.contains_key(&key)
                || self.actors.contains(&key)
                || self.classes.contains_key(&key)
            {
                return Err(error(format!("E_DUPLICATE: generic class {}", class.name)));
            }
            parameters.extend(class.type_parameters.iter().cloned());
            let mut class = class;
            arrow::check_generic_stores(&mut class)?;
            self.classes.insert(key, class);
        }
        for interface in generic_interfaces {
            let key = key(&interface.name);
            if RESERVED.contains(&interface.name.as_str())
                || self.types.contains_key(&key)
                || self.actors.contains(&key)
                || self.classes.contains_key(&key)
                || self.interfaces.contains_key(&key)
            {
                return Err(error(format!(
                    "E_DUPLICATE: generic interface {}",
                    interface.name
                )));
            }
            parameters.extend(interface.type_parameters.iter().cloned());
            self.interfaces.insert(key, interface);
        }
        for item in generic_enums {
            let key = key(&item.name);
            if RESERVED.contains(&item.name.as_str())
                || self.types.contains_key(&key)
                || self.actors.contains(&key)
                || self.classes.contains_key(&key)
                || self.interfaces.contains_key(&key)
                || self.enums.contains_key(&key)
            {
                return Err(error(format!("E_DUPLICATE: generic enum {}", item.name)));
            }
            parameters.extend(item.type_parameters.iter().cloned());
            self.enums.insert(key, item);
        }
        let (generic, plain): (Vec<_>, Vec<_>) = std::mem::take(&mut unit.functions)
            .into_iter()
            .partition(|function| !function.type_parameters.is_empty());
        for function in generic {
            let key = (index, function.name.clone(), function.params.len());
            if plain
                .iter()
                .any(|other| other.name == function.name && other.params.len() == key.2)
                || self.functions.contains_key(&key)
            {
                return Err(error(format!(
                    "E_DUPLICATE: generic function {}",
                    function.name
                )));
            }
            parameters.extend(function.type_parameters.iter().cloned());
            self.functions.insert(key, function);
        }
        for function in &plain {
            self.plain
                .insert((index, function.name.clone(), function.params.len()));
        }
        unit.functions = plain;
        for TypeParameter { name, .. } in parameters {
            let key = key(&name);
            if self.types.contains_key(&key)
                || self.actors.contains(&key)
                || self.classes.contains_key(&key)
                || self.interfaces.contains_key(&key)
                || self.enums.contains_key(&key)
            {
                return Err(error(format!(
                    "E_GENERIC: type parameter {name} is also a declared type"
                )));
            }
        }
        Ok(())
    }
    /// Records the names of the generic methods of `class`, and returns their
    /// type parameters.
    fn declare_methods(&mut self, class: &RawClass) -> Result<Vec<TypeParameter>, String> {
        let mut parameters = Vec::new();
        for method in &class.methods {
            if method.type_parameters.is_empty() {
                continue;
            }
            let arity = method.params.len();
            let same =
                |other: &&RawFunction| other.name == method.name && other.params.len() == arity;
            if class.methods.iter().filter(same).count() > 1 {
                return Err(error(format!(
                    "E_DUPLICATE: generic method {} of class {}",
                    method.name, class.name
                )));
            }
            for parameter in &method.type_parameters {
                let mut of_class = class.type_parameters.iter();
                if of_class.any(|known| known.name == parameter.name) {
                    return Err(error(format!(
                        "E_GENERIC: method {} uses {}, which is a type parameter of its class {}",
                        method.name, parameter.name, class.name
                    )));
                }
            }
            self.method_names.insert((method.name.clone(), arity));
            parameters.extend(method.type_parameters.iter().cloned());
        }
        Ok(parameters)
    }
    /// Moves the generic methods out of a class that is about to be read.
    fn take_methods(&mut self, unit: usize, class: &mut RawClass) {
        let (generic, plain): (Vec<_>, Vec<_>) = std::mem::take(&mut class.methods)
            .into_iter()
            .partition(|method| !method.type_parameters.is_empty());
        class.methods = plain;
        for method in generic {
            let key = (
                unit,
                class.name.clone(),
                method.name.clone(),
                method.params.len(),
            );
            self.methods.insert(key, method);
        }
    }
    /// The concrete copy `copy` of a generic method, with its own uses expanded.
    fn method_copy(
        &mut self,
        key: &MethodKey,
        copy: String,
        arguments: &[TypeSyntax],
    ) -> Result<RawFunction, String> {
        let (unit, class, name, arity) = key;
        let mut method = self
            .methods
            .get(key)
            .cloned()
            .ok_or_else(|| error(format!("E_GENERIC: no generic method {name}")))?;
        let places = (*unit, *unit);
        let (_, arguments) = self.bind(places, name, &method.type_parameters, arguments)?;
        if method.suspends {
            // The method cannot state the limit, so each of its copies proves it.
            for ty in arguments.values() {
                let limit = (Limit::Sendable, name.clone(), ty.clone());
                self.templates.limits.push(limit);
            }
        }
        self.site = (*unit, format!("{class}.{copy}/{arity}"), 0);
        method.name = copy;
        method.type_parameters.clear();
        method.copy = true;
        walk_function(&mut method, &mut |node| {
            if let Node::Type(ty) = node {
                substitute(ty, &arguments);
            }
            Ok(())
        })?;
        walk_function(&mut method, &mut |node| self.node(*unit, node))?;
        Ok(method)
    }
    /// Type arguments in a form that means the same in every unit.
    fn settle(&mut self, unit: usize, arguments: &mut [TypeSyntax]) -> Result<(), String> {
        for argument in arguments {
            self.ty(unit, argument)?;
            let ty = match (argument.name.first(), argument.args.as_mut_slice()) {
                (Some(marker), [ty]) if marker == LABEL => ty,
                _ => argument,
            };
            *ty = self.resolved(unit, ty)?;
        }
        Ok(())
    }
    /// `value.name(...)`, where some class has a generic method of that name.
    /// Only the checker knows the class of `value`, also when the type arguments
    /// are written.
    fn method(
        &mut self,
        unit: usize,
        callee: &mut Expr,
        written: Option<Vec<TypeSyntax>>,
        arity: usize,
    ) -> Result<(), String> {
        let name = match callee {
            Expr::Member(_, name)
                if self.method_names.contains(&(name.clone(), arity))
                    || self.shares_member(name, arity) =>
            {
                name
            }
            Expr::Name(name) | Expr::Member(_, name) if written.is_some() => {
                return Err(error(format!(
                    "E_GENERIC: no generic function {name} with {arity} parameters"
                )));
            }
            _ => return Ok(()),
        };
        let site = self.site.clone();
        self.site.2 += 1;
        match self.answers.get(&site).cloned() {
            Some(Answer::Method((owner, class), mut arguments)) => {
                self.settle(unit, &mut arguments)?;
                let copy = copy_name(name, &arguments);
                if self.is_new((owner, format!("{class}.{copy}"), Some(arity)))? {
                    let key = (owner, class, name.clone(), arity);
                    self.method_queue.push_back((key, copy.clone(), arguments));
                }
                *name = copy;
            }
            Some(Answer::Member(of, receiver, mut arguments)) => {
                let owner = self.members[&of];
                self.settle(unit, &mut arguments)?;
                let function = members::function_name(name).to_owned();
                let function = self.functions[&(owner, function, arity + 1)].clone();
                let copy = self.function_copy(unit, owner, function, &arguments)?;
                let local = members::local(of, receiver, &copy);
                self.called.push((unit, local.clone(), (owner, copy)));
                *name = local;
            }
            Some(_) => {}
            None => {
                let mut written = written;
                if let Some(written) = &mut written {
                    self.settle(unit, written)?;
                }
                self.templates.sites.push((site, Target::Method(written)));
                let call = std::mem::replace(callee, Expr::Int(0));
                *callee = inference::open_callee(call, self.templates.sites.len() - 1);
            }
        }
        Ok(())
    }
    fn node(&mut self, unit: usize, node: Node<'_>) -> Result<(), String> {
        match node {
            Node::Type(ty) => self.ty(unit, ty),
            Node::Expr(Expr::Call(callee, arguments)) => {
                self.callee(unit, callee, arguments.len())?;
                members::pass_receiver(callee, arguments);
                Ok(())
            }
            Node::Expr(Expr::Member(owner, _)) => self.variant(unit, owner),
            Node::Expr(Expr::Variant(built, _)) => self.complete_struct(unit, built),
            _ => Ok(()),
        }
    }
    /// `Pair { a: 1 }` names its type arguments, as `new Pair<int>(1)` does.
    fn complete_struct(&self, unit: usize, built: &Expr) -> Result<(), String> {
        let path = owner_path(built).and_then(|path| self.place(unit, &path));
        match path.filter(|key| self.classes.contains_key(key)) {
            Some((_, name)) => Err(error(format!(
                "E_GENERIC: write the type arguments, as in {name}<...> {{ field: value }}"
            ))),
            None => Ok(()),
        }
    }
    /// `Poll.Ready` where `Poll` is generic. The type arguments that are not
    /// written follow from the type that is expected there, or from the fields.
    fn variant(&mut self, unit: usize, owner: &mut Expr) -> Result<(), String> {
        let (path, written) = match owner {
            Expr::Type(ty) => (ty.name.clone(), ty.args.clone()),
            _ => match owner_path(owner) {
                Some(path) => (path, Vec::new()),
                None => return Ok(()),
            },
        };
        let Some(key) = self.place(unit, &path) else {
            return Ok(());
        };
        let Some(item) = self.enums.get(&key) else {
            return Ok(());
        };
        let given = arrange(&key.1, &item.type_parameters, &written)?;
        if given.iter().all(Option::is_some) {
            return Ok(());
        }
        let site = self.site.clone();
        self.site.2 += 1;
        if let Some(Answer::Types(arguments)) = self.answers.get(&site) {
            let mut ty = TypeSyntax {
                name: path,
                args: arguments.clone(),
                lifetime: None,
            };
            self.ty(unit, &mut ty)?;
            *owner = Expr::Type(ty);
            return Ok(());
        }
        let mut written = written;
        self.settle(unit, &mut written)?;
        self.templates
            .sites
            .push((site, Target::Enum(key, written)));
        let name = path_expr(&path);
        *owner = inference::open_callee(name, self.templates.sites.len() - 1);
        Ok(())
    }
    /// The unit and name of `module.name`, as written in `unit`.
    fn member(
        &self,
        unit: usize,
        module: &str,
        name: &str,
        function: bool,
    ) -> Option<(usize, String)> {
        let owner = *self.imports[unit].get(module)?;
        if !self.facades.contains(&owner) {
            return Some((owner, name.to_owned()));
        }
        let named = &self.named[owner];
        let names = if function {
            &named.functions
        } else {
            &named.types
        };
        names.get(name).cloned()
    }
    /// The unit and name of `name` or `import.name`, as written in `unit`.
    fn place(&self, unit: usize, path: &[String]) -> Option<(usize, String)> {
        match path {
            [name] => {
                let named = self.named[unit].types.get(name);
                Some(self.home(unit, name, named, |unit| {
                    let key = (unit, name.clone());
                    self.types.contains_key(&key)
                        || self.actors.contains(&key)
                        || self.classes.contains_key(&key)
                        || self.interfaces.contains_key(&key)
                        || self.enums.contains_key(&key)
                }))
            }
            [module, name] => self.member(unit, module, name, false),
            path => placed_name(path).ok()?,
        }
    }
    /// The unit and name of the declaration that `name` means in `unit`, where
    /// `named` is an import of that one declaration.
    fn home(
        &self,
        unit: usize,
        name: &str,
        named: Option<&(usize, String)>,
        declares: impl Fn(usize) -> bool,
    ) -> (usize, String) {
        let own = declares(unit);
        if let (false, Some(target)) = (own, named) {
            return target.clone();
        }
        let mut owner = unit;
        if !own && !self.imports[unit].contains_key(name) {
            owner = (0..self.reach.len())
                .find(|owner| {
                    declares(*owner) && self.reaches(*owner, name, unit, Visibility::Private)
                })
                .unwrap_or(unit);
        }
        (owner, name.to_owned())
    }
    fn reaches(&self, owner: usize, name: &str, unit: usize, public: Visibility) -> bool {
        owner == unit || self.reach[owner].admits(name, public, &self.reach[unit])
    }
    /// Replaces the generic classes and interfaces named in `ty` by their copies.
    fn ty(&mut self, unit: usize, ty: &mut TypeSyntax) -> Result<(), String> {
        let marked = ty.name.first().is_some_and(|name| name == UNIT);
        if marked && ty.args.is_empty() {
            return Ok(());
        }
        for argument in &mut ty.args {
            self.ty(unit, argument)?;
        }
        if let ([name], [row]) = (ty.name.as_slice(), ty.args.as_slice())
            && name == "InvertedArray"
            && row.name.first().is_some_and(|name| name == UNIT)
            && !self.stores.iter().any(|(_, known)| known.name == row.name)
        {
            self.stores.push((unit, row.clone()));
        }
        let Some(key) = self.place(unit, &ty.name) else {
            return Ok(());
        };
        let generic = self.classes.contains_key(&key)
            || self.interfaces.contains_key(&key)
            || self.enums.contains_key(&key);
        let is_labeled = |ty: &TypeSyntax| ty.name.first().is_some_and(|name| name == LABEL);
        if !generic && ty.args.iter().any(is_labeled) {
            return Err(error(format!(
                "E_GENERIC: {} has no type parameters with names",
                ty.name.join(".")
            )));
        }
        // Like in `resolve_type`, this name was checked where it was written.
        let unit = if marked { key.0 } else { unit };
        if let Some(interface) = self.interfaces.get(&key) {
            if !self.reaches(key.0, &key.1, unit, interface.public) {
                return Err(error(format!("private interface {}", interface.name)));
            }
            let mut interface = interface.clone();
            let (name, arguments) =
                self.bind((unit, key.0), &key.1, &interface.type_parameters, &ty.args)?;
            if self.is_new((key.0, name.clone(), None))? {
                self.remember(&key, &name, &interface.type_parameters, &arguments);
                interface.name.clone_from(&name);
                interface.type_parameters.clear();
                walk_interface(&mut interface, &mut |node| {
                    if let Node::Type(ty) = node {
                        substitute(ty, &arguments);
                    }
                    Ok(())
                })?;
                self.queue.push_back((key.0, Copy::Interface(interface)));
            }
            *ty = placed(key.0, name);
            return Ok(());
        }
        if let Some(item) = self.enums.get(&key) {
            if !self.reaches(key.0, &key.1, unit, item.public) {
                return Err(error(format!("private enum {}", item.name)));
            }
            let mut item = item.clone();
            let (name, arguments) =
                self.bind((unit, key.0), &key.1, &item.type_parameters, &ty.args)?;
            if self.is_new((key.0, name.clone(), None))? {
                self.remember(&key, &name, &item.type_parameters, &arguments);
                item.name.clone_from(&name);
                item.type_parameters.clear();
                item.types_mut().for_each(|ty| substitute(ty, &arguments));
                self.queue.push_back((key.0, Copy::Enum(item)));
            }
            *ty = placed(key.0, name);
            return Ok(());
        }
        let Some(class) = self.classes.get(&key) else {
            return Ok(());
        };
        if !self.reaches(key.0, &key.1, unit, class.public) {
            return Err(error(format!("private class {}", class.name)));
        }
        let mut class = class.clone();
        let (name, arguments) =
            self.bind((unit, key.0), &key.1, &class.type_parameters, &ty.args)?;
        if self.is_new((key.0, name.clone(), None))? {
            self.remember(&key, &name, &class.type_parameters, &arguments);
            class.name.clone_from(&name);
            class.type_parameters.clear();
            class.copy = true;
            for method in &mut class.methods {
                method.copy = true;
            }
            walk_class(&mut class, &mut |node| {
                if let Node::Type(ty) = node {
                    substitute(ty, &arguments);
                }
                Ok(())
            })?;
            self.take_methods(key.0, &mut class);
            self.queue.push_back((key.0, Copy::Class(class)));
        }
        *ty = placed(key.0, name);
        Ok(())
    }
    /// Turns `f<int>(...)` into a call of the copy of `f`.
    fn callee(&mut self, unit: usize, callee: &mut Expr, arity: usize) -> Result<(), String> {
        let mut written = None;
        if let Expr::Generic(target, arguments) = callee {
            written = Some(std::mem::take(arguments));
            let target = target.as_ref().clone();
            *callee = target;
        }
        let path = match callee {
            Expr::Name(name) => vec![name.clone()],
            Expr::Member(module, name) => match module.as_ref() {
                Expr::Name(module) => vec![module.clone(), name.clone()],
                _ => return self.method(unit, callee, written, arity),
            },
            _ => return Ok(()),
        };
        let name = path.last().expect("a name");
        let place = match path.as_slice() {
            [name] => {
                let named = self.named[unit].functions.get(name);
                Some(self.home(unit, name, named, |unit| {
                    let key = (unit, name.clone(), arity);
                    self.functions.contains_key(&key) || self.plain.contains(&key)
                }))
            }
            [module, name] => self.member(unit, module, name, true),
            path => self.place(unit, path),
        };
        let function = place
            .and_then(|(owner, name)| Some((owner, self.functions.get(&(owner, name, arity))?)));
        let Some((owner, function)) = function else {
            return self.method(unit, callee, written, arity);
        };
        if !self.reaches(owner, &function.name, unit, function.public) {
            return Err(error("private imported function"));
        }
        // What is left out follows from the arguments of the call.
        let complete = function.type_parameters.len();
        let found = if written
            .as_ref()
            .is_none_or(|written| written.len() < complete)
        {
            let site = self.site.clone();
            self.site.2 += 1;
            let key = (owner, function.name.clone(), arity);
            let Some(Answer::Types(found)) = self.answers.get(&site) else {
                let mut written = written;
                if let Some(written) = &mut written {
                    self.settle(unit, written)?;
                }
                self.templates
                    .sites
                    .push((site, Target::Function(key, written)));
                let call = std::mem::replace(callee, Expr::Int(0));
                *callee = inference::open_callee(call, self.templates.sites.len() - 1);
                return Ok(());
            };
            Some(found.clone())
        } else {
            written
        };
        let mut arguments = found.unwrap_or_default();
        let function = function.clone();
        for ty in &mut arguments {
            self.ty(unit, ty)?;
        }
        let bare = function.name.len();
        let copy = self.function_copy(unit, owner, function, &arguments)?;
        // `f<int>` of another file, under the name it has here.
        let local = format!("{name}{}", &copy[bare..]);
        let caller = match path.as_slice() {
            [_] => Some(unit),
            [module, _] => {
                let holder = self.imports[unit].get(module).copied();
                holder.filter(|holder| self.facades.contains(holder))
            }
            _ => None,
        };
        if let Some(caller) = caller.filter(|caller| *caller != owner) {
            self.called.push((caller, local.clone(), (owner, copy)));
        }
        if let Expr::Name(name) | Expr::Member(_, name) = callee {
            *name = local;
        }
        Ok(())
    }
    /// The name of the copy of `function`, a function of `owner`, for a call in
    /// `unit` with these type arguments.
    fn function_copy(
        &mut self,
        unit: usize,
        owner: usize,
        mut function: RawFunction,
        arguments: &[TypeSyntax],
    ) -> Result<String, String> {
        let (copy, arguments) = self.bind(
            (unit, owner),
            &function.name,
            &function.type_parameters,
            arguments,
        )?;
        if self.is_new((owner, copy.clone(), Some(function.params.len())))? {
            function.name.clone_from(&copy);
            function.type_parameters.clear();
            function.copy = true;
            walk_function(&mut function, &mut |node| {
                if let Node::Type(ty) = node {
                    substitute(ty, &arguments);
                }
                Ok(())
            })?;
            self.queue.push_back((owner, Copy::Function(function)));
        }
        Ok(copy)
    }
    /// Whether `Option` or `Result` has a shared method with this many arguments.
    fn shares_member(&self, name: &str, arity: usize) -> bool {
        let mut units = self.members.values();
        units.any(|unit| {
            self.functions.contains_key(&(
                *unit,
                members::function_name(name).to_owned(),
                arity + 1,
            ))
        })
    }
    /// Inference reads the signatures of generic functions and methods and the
    /// fields of generic enums once the generics are gone from the units.
    fn remember_signatures(&mut self) -> Result<(), String> {
        let mut types = Vec::new();
        let functions = self.functions.iter_mut().map(|(key, item)| (key.0, item));
        let methods = self.methods.iter_mut().map(|(key, item)| (key.0, item));
        for (unit, function) in functions.chain(methods) {
            walk_function(function, &mut |node| {
                if let Node::Type(ty) = node {
                    types.push((unit, ty.clone()));
                }
                Ok(())
            })?;
        }
        for (key, item) in &mut self.enums {
            types.extend(item.types_mut().map(|ty| (key.0, ty.clone())));
        }
        for (unit, ty) in types {
            self.remember_heads(unit, &ty);
        }
        Ok(())
    }
    /// A pattern may name a generic enum without type arguments, in every way
    /// that its file can name it.
    fn remember_enums(&mut self) {
        for unit in 0..self.imports.len() {
            let own = self.enums.keys().map(|(_, name)| vec![name.clone()]);
            let named = self.named[unit].types.keys().map(|name| vec![name.clone()]);
            let modules = self.imports[unit].iter().flat_map(|(module, owner)| {
                let names = self.enums.keys().filter(move |(unit, _)| unit == owner);
                let names = names.map(|(_, name)| name);
                let facade = self.facades.contains(owner).then(|| &self.named[*owner]);
                let others = facade.into_iter().flat_map(|named| named.types.keys());
                names
                    .chain(others)
                    .map(move |name| vec![module.clone(), name.clone()])
            });
            for path in own.chain(named).chain(modules).collect::<Vec<_>>() {
                if let Some(key) = self.place(unit, &path)
                    && self.enums.contains_key(&key)
                {
                    self.templates.heads.insert((unit, path), key);
                }
            }
        }
    }
    /// Records what a generic type names in `unit`.
    fn remember_heads(&mut self, unit: usize, ty: &TypeSyntax) {
        if !ty.args.is_empty()
            && let Some(key) = self.place(unit, &ty.name)
            && (self.classes.contains_key(&key)
                || self.interfaces.contains_key(&key)
                || self.enums.contains_key(&key))
        {
            self.templates.heads.insert((unit, ty.name.clone()), key);
        }
        for argument in &ty.args {
            self.remember_heads(unit, argument);
        }
    }
    fn remember(
        &mut self,
        generic: &(usize, String),
        copy: &str,
        parameters: &[TypeParameter],
        arguments: &HashMap<String, TypeSyntax>,
    ) {
        let given = parameters
            .iter()
            .map(|parameter| arguments[&parameter.name].clone())
            .collect();
        self.templates
            .origins
            .insert((generic.0, copy.to_owned()), (generic.clone(), given));
    }
    fn is_new(&mut self, key: (usize, String, Option<usize>)) -> Result<bool, String> {
        if self.made.contains(&key) {
            return Ok(false);
        }
        if self.made.len() == MAX_COPIES || key.1.len() > MAX_COPY_NAME {
            return Err(error(format!(
                "E_GENERIC_LIMIT: a program may use at most {MAX_COPIES} generic copies, each with a bounded name"
            )));
        }
        Ok(self.made.insert(key))
    }
    /// Resolves type arguments written in `unit` for a declaration in `owner`,
    /// whose defaults are read there. Returns the name of the copy.
    fn bind(
        &mut self,
        (unit, owner): (usize, usize),
        name: &str,
        parameters: &[TypeParameter],
        arguments: &[TypeSyntax],
    ) -> Result<(String, HashMap<String, TypeSyntax>), String> {
        let given = arrange(name, parameters, arguments)?;
        let mut known = HashMap::new();
        let mut arguments = Vec::new();
        for (parameter, given) in parameters.iter().zip(given) {
            let ty = match (given, &parameter.default) {
                (Some(ty), _) => self.resolved(unit, &ty)?,
                (None, Some(default)) => {
                    let mut ty = default.clone();
                    substitute(&mut ty, &known);
                    self.ty(owner, &mut ty)?;
                    self.resolved(owner, &ty)?
                }
                (None, None) => {
                    return Err(error(format!(
                        "E_GENERIC: {name} needs a type argument for {}",
                        parameter.name
                    )));
                }
            };
            known.insert(parameter.name.clone(), ty.clone());
            arguments.push(ty);
        }
        for (parameter, argument) in parameters.iter().zip(&arguments) {
            if let Some(limit) = parameter.limit {
                self.templates
                    .limits
                    .push((limit, name.to_owned(), argument.clone()));
            }
        }
        let name = copy_name(name, &arguments);
        Ok((name, known))
    }
    /// `ty` in a form that means the same in every unit.
    fn resolved(&self, unit: usize, ty: &TypeSyntax) -> Result<TypeSyntax, String> {
        if ty.lifetime.is_some() {
            return Err(error("E_LIFETIME: a type argument cannot be a loan"));
        }
        if ty.name.first().is_some_and(|name| name == UNIT) {
            return Ok(ty.clone());
        }
        if let [name] = ty.name.as_slice() {
            // Two spellings of one type must not make two copies.
            let name = match name.as_str() {
                "string" => "String",
                "boolean" => "bool",
                "f64" => "double",
                name => name,
            };
            if RESERVED.contains(&name) || name.starts_with('$') || primitive_type(name).is_some() {
                let args = ty.args.iter().map(|ty| self.resolved(unit, ty));
                return Ok(TypeSyntax {
                    name: vec![name.to_owned()],
                    args: args.collect::<Result<_, _>>()?,
                    lifetime: None,
                });
            }
        }
        let written = ty.name.join(".");
        let place = self.place(unit, &ty.name);
        // A program may have a class of its own with this name.
        if written == "List"
            && !place
                .as_ref()
                .is_some_and(|key| self.types.contains_key(key))
        {
            let args = ty.args.iter().map(|ty| self.resolved(unit, ty));
            return Ok(TypeSyntax {
                name: ty.name.clone(),
                args: args.collect::<Result<_, _>>()?,
                lifetime: None,
            });
        }
        let key = place.ok_or_else(|| error(format!("unknown type {written}")))?;
        if self.actors.contains(&key) {
            return Err(error("E_GENERIC: an actor cannot be a type argument yet"));
        }
        match self.types.get(&key) {
            Some(public) if !self.reaches(key.0, &key.1, unit, *public) => {
                Err(error(format!("private type {written}")))
            }
            Some(_) if ty.args.is_empty() => Ok(placed(key.0, key.1)),
            _ => Err(error(format!("unknown type {written}"))),
        }
    }
}
pub(super) const INTERFACE_METHOD: &str =
    "E_GENERIC_DISPATCH_OPEN: a generic method of an interface is not supported yet";

fn copy_name(name: &str, arguments: &[TypeSyntax]) -> String {
    let shown: Vec<_> = arguments.iter().map(shown).collect();
    format!("{name}<{}>", shown.join(", "))
}

/// The unit and name in a type made by `placed`.
pub(super) fn placed_name(path: &[String]) -> Result<Option<(usize, String)>, String> {
    match path {
        [marker, unit, name] if marker == UNIT => {
            let unit = unit.parse().map_err(|_| error("type argument unit"))?;
            Ok(Some((unit, name.clone())))
        }
        _ => Ok(None),
    }
}
pub(super) fn placed(unit: usize, name: String) -> TypeSyntax {
    TypeSyntax {
        name: vec![UNIT.into(), unit.to_string(), name],
        args: Vec::new(),
        lifetime: None,
    }
}
pub(super) fn shown(ty: &TypeSyntax) -> String {
    let args: Vec<_> = ty.args.iter().map(shown).collect();
    match ty.name.as_slice() {
        [marker, unit, name] if marker == UNIT => format!("{name}@{unit}"),
        [marker, label] if marker == LABEL => format!("{label} = {}", args.join(", ")),
        [name] if name == "$product" => format!("({})", args.join(", ")),
        [name] if name == "$union" => args.join(" | "),
        [name] if function::is_function(ty) => {
            function::shown(name, &args, ", ", " => ").unwrap_or_default()
        }
        name if args.is_empty() => name.join("."),
        name => format!("{}<{}>", name.join("."), args.join(", ")),
    }
}
fn substitute(ty: &mut TypeSyntax, arguments: &HashMap<String, TypeSyntax>) {
    if let ([name], true) = (ty.name.as_slice(), ty.args.is_empty())
        && let Some(argument) = arguments.get(name)
    {
        *ty = argument.clone();
        return;
    }
    for argument in &mut ty.args {
        substitute(argument, arguments);
    }
}
