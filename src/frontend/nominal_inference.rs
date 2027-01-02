//! Type arguments that a call leaves out (atto-spec generic-callables-v1,
//! "Binding and inference").
//!
//! Copies are made before any type is known, so such a call first becomes an
//! open site. The checker reads the arguments of every site it reaches, and the
//! program is then checked again with the answers in place of the sites. The
//! pass that is kept has only calls with type arguments, so a call means the
//! same whether they were written or not.
use super::*;
use generics::{TypeParameter, UNIT, arrange, labeled, placed};

/// The declaration a call is in, and its place among the open calls there.
pub(super) type Site = (usize, String, usize);
pub(super) type Answers = HashMap<Site, Answer>;
/// What the checker found out about one open site. Type arguments carry the name
/// of their parameter; one that is not there has a default.
#[derive(Clone)]
pub(super) enum Answer {
    Types(Vec<TypeSyntax>),
    /// A generic method of this class, and the type arguments of the method.
    Method(Named, Vec<TypeSyntax>),
    /// A shared method of `Option` or `Result`, and its type arguments.
    Member(members::Of, members::Receiver, Vec<TypeSyntax>),
    /// An ordinary method that shares its name with a generic one.
    Plain,
}
/// The unit and name of a class, and the name and parameter count of a method.
pub(super) type MethodKey = (usize, String, String, usize);
/// A unit and the name of a declaration in it.
pub(super) type Named = (usize, String);
/// A chain of calls that each wait for the one before needs one pass per link.
pub(super) const MAX_PASSES: usize = 64;

const OPEN: &str = "$infer";
/// The name of each type without parts, as a type argument spells it.
const SIMPLE: &[&str] = &[
    "int",
    "double",
    "bool",
    "void",
    "String",
    "Bytes",
    "NioListener",
    "NioConnection",
    "NioReader",
    "NioWriter",
    "HttpExchange",
    "HttpHandler",
    "HttpServer",
    "HttpRequest",
    "HttpResponse",
    "Error",
    "IoError",
    "RequestError",
    "ReplyError",
    "SelectCase",
    "SelectPlan",
    "SelectResult",
];

/// What an open site uses: a function with its parameter count, an enum, or a
/// method, with the type arguments that are written.
pub(super) enum Target {
    Function((usize, String, usize), Option<Vec<TypeSyntax>>),
    Enum(Named, Vec<TypeSyntax>),
    Method(Option<Vec<TypeSyntax>>),
}

/// What the checker needs to know about the generic declarations.
#[derive(Default)]
pub(super) struct Templates {
    pub(super) functions: HashMap<(usize, String, usize), RawFunction>,
    pub(super) enums: HashMap<Named, enums::RawEnum>,
    pub(super) methods: HashMap<MethodKey, RawFunction>,
    pub(super) members: HashMap<members::Of, usize>,
    /// The generic class, interface or enum behind each copy, and its arguments.
    pub(super) origins: HashMap<Named, (Named, Vec<TypeSyntax>)>,
    /// The generic declaration behind each type name that a generic function
    /// writes, by the file it is written in.
    pub(super) heads: HashMap<(usize, Vec<String>), Named>,
    pub(super) sites: Vec<(Site, Target)>,
    /// Arguments of `T: Eq` and `T: Sendable`, with the declaration that asks.
    pub(super) limits: Vec<(generics::Limit, String, TypeSyntax)>,
}

/// The callee of a call that waits for its type arguments.
pub(super) fn open_callee(callee: Expr, site: usize) -> Expr {
    let mark = TypeSyntax {
        name: vec![OPEN.into(), site.to_string()],
        args: Vec::new(),
        lifetime: None,
    };
    Expr::Generic(Box::new(callee), vec![mark])
}
pub(super) fn open_site(callee: &Expr) -> Option<(&Expr, usize)> {
    let Expr::Generic(callee, arguments) = callee else {
        return None;
    };
    match arguments.as_slice() {
        [mark] if mark.name.first().is_some_and(|name| name == OPEN) => {
            Some((callee, mark.name.get(1)?.parse().ok()?))
        }
        _ => None,
    }
}

/// The type parameters of one call and what its arguments say about them.
struct Known<'a> {
    owner: usize,
    parameters: &'a [TypeParameter],
    types: HashMap<&'a str, Ty>,
}
impl<'a> Known<'a> {
    fn parameter(&self, ty: &TypeSyntax) -> Option<&'a str> {
        match ty.name.as_slice() {
            [name] if ty.args.is_empty() => self
                .parameters
                .iter()
                .find(|parameter| parameter.name == *name)
                .map(|parameter| parameter.name.as_str()),
            _ => None,
        }
    }
}

impl Declarations {
    /// The head of a type with parts, and the parts in written order.
    fn parts(&self, ty: Ty) -> Option<(&'static str, Vec<Ty>)> {
        Some(match ty {
            Ty::Array(at) => {
                let head = if self.is_list(ty) { "List" } else { "Array" };
                (head, vec![self.array_types.borrow()[at]])
            }
            Ty::Option(at) => ("Option", vec![self.option_types.borrow()[at]]),
            Ty::Result(at) => {
                let (success, failure) = self.result_types.borrow()[at];
                ("Result", vec![success, failure])
            }
            Ty::Future(at) => ("Future", vec![self.future_types.borrow()[at]]),
            Ty::TaskFuture(at) => ("TaskFuture", vec![self.future_types.borrow()[at]]),
            Ty::Channel(at) => ("Channel", vec![self.channel_types.borrow()[at]]),
            Ty::Shared(class) => ("Shared", vec![Ty::Class(class)]),
            Ty::Product(at) | Ty::OwningProduct(at) => {
                ("$product", self.product_types.borrow()[at].clone())
            }
            Ty::Function(at) | Ty::Worker(at) => self.function_parts(at),
            Ty::Class(at) => {
                let rows = self.classes[at].rows?;
                ("InvertedArray", vec![Ty::Class(rows)])
            }
            _ => return None,
        })
    }
    /// The place of a class, an interface or an enum.
    pub(super) fn declared(&self, ty: Ty) -> Option<(usize, String)> {
        let named = |names: &HashMap<(usize, String), usize>, at| {
            names
                .iter()
                // Other files of the namespace have an entry for it too.
                .find(|((unit, name), index)| {
                    **index == at && self.units[*unit].declares_type(name)
                })
                .map(|(key, _)| key.clone())
        };
        match ty {
            Ty::Class(class) => {
                let class = &self.classes[class];
                // A store is written as `InvertedArray<T>`.
                let named = class.rows.is_none();
                named.then(|| (class.unit, class.name.clone()))
            }
            Ty::Interface(interface) => named(&self.interface_names, interface),
            Ty::Enum(at) | Ty::Data(at) | Ty::Owning(at) => named(&self.enum_names, at),
            _ => None,
        }
    }
    /// `ty` as a type argument. `None` for a type that has no written form.
    pub(super) fn written(&self, ty: Ty) -> Option<TypeSyntax> {
        let (name, args) = match self.parts(ty) {
            Some((head, parts)) => (
                head,
                parts
                    .into_iter()
                    .map(|part| self.written(part))
                    .collect::<Option<_>>()?,
            ),
            None => match SIMPLE.iter().find(|name| primitive_type(name) == Some(ty)) {
                Some(name) => (*name, Vec::new()),
                None => return self.declared(ty).map(|(unit, name)| placed(unit, name)),
            },
        };
        Some(TypeSyntax {
            name: vec![name.to_owned()],
            args,
            lifetime: None,
        })
    }
    fn generic_named(&self, unit: usize, path: &[String]) -> Option<(usize, String)> {
        self.templates.heads.get(&(unit, path.to_vec())).cloned()
    }
    /// The arguments with which `ty` is a copy of `generic`, or implements one.
    fn arguments_of(&self, ty: Ty, generic: &(usize, String)) -> Option<Vec<Ty>> {
        let interfaces = (0..self.interfaces.len())
            .filter(|interface| self.is_interface(ty, *interface))
            .map(Ty::Interface);
        let mut found = std::iter::once(ty).chain(interfaces).filter_map(|ty| {
            let (origin, arguments) = self.templates.origins.get(&self.declared(ty)?)?;
            (origin == generic).then_some(arguments)
        });
        let arguments = found.next()?;
        // A class with `Read<int>` and `Read<String>` says nothing about `T`.
        if found.next().is_some() {
            return None;
        }
        arguments
            .iter()
            .map(|ty| self.resolve_type(0, ty).ok())
            .collect()
    }
    /// The type arguments that are written decide before anything else.
    fn give(
        &self,
        known: &mut Known<'_>,
        name: &str,
        written: &[TypeSyntax],
    ) -> Result<(), String> {
        let parameters = known.parameters;
        for (parameter, ty) in parameters.iter().zip(arrange(name, parameters, written)?) {
            if let Some(ty) = ty {
                let ty = self.resolve_type(0, &ty)?;
                known.types.insert(&parameter.name, ty);
            }
        }
        Ok(())
    }
    /// Reads the type parameters in `pattern` off the type of its argument. The
    /// first answer stays; the ordinary check reports an argument against it.
    fn learn(&self, known: &mut Known<'_>, pattern: &TypeSyntax, ty: Ty) {
        if let Some(name) = known.parameter(pattern) {
            let ty = match ty {
                Ty::Row(class) => Ty::Class(class),
                ty => ty,
            };
            if ty != Ty::Void {
                known.types.entry(name).or_insert(ty);
            }
            return;
        }
        if pattern.args.is_empty() {
            return;
        }
        let parts = match self.parts(ty) {
            Some((head, parts)) if pattern.name == [head] => Some(parts),
            // A started task is a Future too.
            Some(("TaskFuture", parts)) if pattern.name == ["Future"] => Some(parts),
            // A lambda, or the name of a function, where a `Sendable` one is expected.
            Some((_, mut parts)) if function::takes_literal(pattern, ty) => {
                if !function::gives_future(pattern) {
                    parts[0] = self.awaited(parts[0]);
                }
                Some(parts)
            }
            _ => self
                .generic_named(known.owner, &pattern.name)
                .and_then(|generic| self.arguments_of(ty, &generic)),
        };
        let Some(parts) = parts.filter(|parts| parts.len() == pattern.args.len()) else {
            return;
        };
        for (pattern, part) in pattern.args.iter().zip(parts) {
            // A Future may give nothing, which is no value of its own.
            match known.parameter(pattern) {
                Some(name)
                    if part == Ty::Void && matches!(ty, Ty::Future(_) | Ty::TaskFuture(_)) =>
                {
                    known.types.entry(name).or_insert(part);
                }
                _ => self.learn(known, pattern, part),
            }
        }
    }
    /// `pattern` with the known type arguments in place, where all are known.
    fn close(&self, known: &Known<'_>, pattern: &TypeSyntax) -> Option<Ty> {
        let syntax = self.close_syntax(known, pattern)?;
        self.resolve_type(known.owner, &syntax).ok()
    }
    fn close_syntax(&self, known: &Known<'_>, pattern: &TypeSyntax) -> Option<TypeSyntax> {
        if let Some(name) = known.parameter(pattern) {
            return self.written(*known.types.get(name)?);
        }
        let args = pattern
            .args
            .iter()
            .map(|ty| self.close_syntax(known, ty))
            .collect::<Option<Vec<_>>>()?;
        let syntax = TypeSyntax {
            name: pattern.name.clone(),
            args,
            lifetime: None,
        };
        let generic = match pattern.name.first() {
            Some(name) if name != UNIT && !syntax.args.is_empty() => {
                self.generic_named(known.owner, &pattern.name)
            }
            _ => None,
        };
        let same = |given: &[TypeSyntax]| {
            given.len() == syntax.args.len()
                && given.iter().zip(&syntax.args).all(|(given, wanted)| {
                    matches!(
                        (self.resolve_type(0, given), self.resolve_type(known.owner, wanted)),
                        (Ok(given), Ok(wanted)) if given == wanted
                    )
                })
        };
        let copy = self
            .templates
            .origins
            .iter()
            .find(|(_, (origin, given))| Some(origin) == generic.as_ref() && same(given));
        Some(match copy {
            Some(((unit, name), _)) => placed(*unit, name.clone()),
            None => syntax,
        })
    }
    /// Whether `path`, written in `unit`, names the generic enum behind `ty`.
    pub(super) fn copies_enum(&self, ty: Ty, unit: usize, path: &[String]) -> bool {
        let copy = self.declared(ty);
        let origin = copy.and_then(|copy| self.templates.origins.get(&copy));
        origin.is_some_and(|(origin, _)| Some(origin) == self.generic_named(unit, path).as_ref())
    }
    /// The arguments of parameters with this limit.
    fn limited(&self, by: generics::Limit) -> impl Iterator<Item = (&String, &TypeSyntax)> {
        let limits = self.templates.limits.iter();
        limits.filter_map(move |(limit, name, ty)| (*limit == by).then_some((name, ty)))
    }
    /// `T: Sendable` takes what a task can take and give back. The fields of every
    /// class have to be known, because what they hold counts too. A value that its
    /// owner has to finish, such as a protocol handle, stays with that owner.
    pub(super) fn check_sendable(&self) -> Result<(), String> {
        for (name, ty) in self.limited(generics::Limit::Sendable) {
            self.goes_to_tasks(name, ty)?;
        }
        Ok(())
    }
    fn goes_to_tasks(&self, name: &str, ty: &TypeSyntax) -> Result<(), String> {
        let argument = self.resolve_type(0, ty)?;
        if self.must_use(argument).is_some() || self.task_value_layout(argument).is_err() {
            return Err(error(format!(
                "E_GENERIC_BOUND: {name} needs a Sendable type, and {} cannot go to a task",
                generics::shown(ty)
            )));
        }
        Ok(())
    }
    /// A generic class cannot state `T: Sendable`, so each call of a suspending
    /// method proves it for the type arguments of the class.
    pub(super) fn class_goes_to_tasks(&self, class: usize, method: &str) -> Result<(), String> {
        let copy = self.declared(Ty::Class(class));
        let Some((_, arguments)) = copy.and_then(|copy| self.templates.origins.get(&copy)) else {
            return Ok(());
        };
        (arguments.iter()).try_for_each(|ty| self.goes_to_tasks(method, ty))
    }
    /// Whether an owner that waits for its type arguments can become `ty`: the
    /// same enum, with every argument that is written.
    pub(super) fn site_allows(&self, site: usize, ty: Ty) -> Result<bool, String> {
        let (_, Target::Enum(key, written)) = &self.templates.sites[site] else {
            return Ok(false);
        };
        let Some(arguments) = self.arguments_of(ty, key) else {
            return Ok(false);
        };
        let item = &self.templates.enums[key];
        let mut known = Known {
            owner: key.0,
            parameters: &item.type_parameters,
            types: HashMap::new(),
        };
        self.give(&mut known, &key.1, written)?;
        let mut pairs = item.type_parameters.iter().zip(arguments);
        Ok(pairs.all(|(parameter, ty)| {
            let given = known.types.get(parameter.name.as_str());
            given.is_none_or(|given| *given == ty)
        }))
    }
    /// `T: Eq` takes the types that `eq` compares by value.
    pub(super) fn check_equalities(&self) -> Result<(), String> {
        for (name, ty) in self.limited(generics::Limit::Eq) {
            let equal = ty.args.is_empty()
                && matches!(
                    self.resolve_type(0, ty)?,
                    Ty::Int | Ty::Double | Ty::Bool | Ty::Text | Ty::Enum(_) | Ty::Data(_)
                );
            if !equal {
                return Err(error(format!(
                    "E_EQUALITY: {name} needs a type with equality, and {} has none",
                    ty.name.last().map_or("it", String::as_str)
                )));
            }
        }
        Ok(())
    }
}

impl Checker<'_> {
    /// Whether the name means something else here than the generic function.
    fn hides_function(&self, scope: &Scope, callee: &Expr, arity: usize) -> bool {
        let Expr::Name(name) = callee else {
            return false;
        };
        scope.contains_key(name)
            || self.signature.actor.is_some_and(|actor| {
                self.declarations.actors[actor]
                    .members
                    .iter()
                    .any(|(member, _)| member.name == *name && member.params.len() == arity)
            })
    }
    /// A call that waits for its type arguments. This pass is not kept, so the
    /// arguments are only read for their types.
    pub(super) fn open_call(
        &mut self,
        scope: &mut Scope,
        callee: &Expr,
        site: usize,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        if self.hides_function(scope, callee, args.len()) {
            return self.call(scope, callee, args, false);
        }
        let declarations = self.declarations;
        let (site, target) = &declarations.templates.sites[site];
        let (key, written) = match target {
            Target::Function(key, written) => (key, written.as_deref()),
            Target::Method(written) => {
                return self.open_method(scope, callee, site, written.as_deref(), args);
            }
            Target::Enum(..) => return Err(error("a generic enum is not a function")),
        };
        let function = &declarations.templates.functions[key];
        let (answer, ty) = self.read_call(scope, key.0, function, written, args)?;
        let answer = Answer::Types(answer);
        declarations.found.borrow_mut().insert(site.clone(), answer);
        ty
    }
    /// The type whose method `receiver.name(...)` calls, if that is known.
    pub(super) fn receiver_type(
        &mut self,
        scope: &Scope,
        receiver: &Expr,
    ) -> Result<Option<Ty>, String> {
        let declarations = self.declarations;
        let unit = self.signature.unit;
        Ok(Some(match receiver {
            Expr::Name(name) if scope.contains_key(name) => scope[name].ty,
            receiver => {
                // `Utility.pick(1)` and `module.Utility.pick(1)` name the class.
                let path = match receiver {
                    Expr::Name(name) => vec![name.clone()],
                    Expr::Member(module, name) => match module.as_ref() {
                        Expr::Name(module) if !scope.contains_key(module) => {
                            vec![module.clone(), name.clone()]
                        }
                        _ => Vec::new(),
                    },
                    _ => Vec::new(),
                };
                let named = match path.as_slice() {
                    [name] => Some((unit, name.clone())),
                    [module, name] => {
                        let owner = declarations.units[unit].imports.get(module);
                        owner.map(|owner| (*owner, name.clone()))
                    }
                    _ => None,
                };
                if let Some(class) = named.and_then(|key| declarations.class_names.get(&key)) {
                    return Ok(Some(Ty::Class(*class)));
                }
                let imported = matches!(path.as_slice(), [name] if declarations.units[unit].imports.contains_key(name));
                if imported {
                    return Ok(None);
                }
                let reads = self.temporary_loans.clone();
                let fields = self.temporary_field_loans.clone();
                let writes = self.temporary_exclusive.clone();
                let value = self.expression(&mut scope.clone(), receiver)?;
                self.temporary_loans = reads;
                self.temporary_field_loans = fields;
                self.temporary_exclusive = writes;
                value.ty
            }
        }))
    }
    /// A call of a method that may be generic. This pass is not kept.
    fn open_method(
        &mut self,
        scope: &mut Scope,
        callee: &Expr,
        site: &Site,
        written: Option<&[TypeSyntax]>,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        let Expr::Member(receiver, name) = callee else {
            return Err(error("a generic method is called on an object"));
        };
        let declarations = self.declarations;
        // Every call of a chain is read for the type of the next one as well.
        if let Some(Answer::Plain) = declarations.found.borrow().get(site) {
            return self.call(scope, callee, args, false);
        }
        // The name of a function has no type of its own, so `f::compose g` is not asked for it.
        let (ty, shared) = if members::is_function_method(name) {
            (None, self.function_method_body(name))
        } else {
            let ty = self.receiver_type(scope, receiver)?;
            let shared = ty.and_then(|ty| self.shared_member(ty, name, args.len()));
            (ty, shared)
        };
        if let Some((of, unit)) = shared {
            let function = &declarations.templates.functions[&(
                unit,
                members::function_name(name).to_owned(),
                args.len() + 1,
            )];
            let how = self.receiver_use(scope, receiver, ty);
            let mut all = vec![receiver.as_ref().clone()];
            all.extend_from_slice(args);
            let (answer, ty) = self.read_call(scope, unit, function, written, &all)?;
            let answer = Answer::Member(of, how, answer);
            declarations.found.borrow_mut().insert(site.clone(), answer);
            return ty;
        }
        let class = match ty {
            Some(Ty::Class(class) | Ty::Shared(class) | Ty::Row(class)) => Some(class),
            _ => None,
        };
        let place = class.and_then(|class| declarations.declared(Ty::Class(class)));
        let found = place.and_then(|(unit, class)| {
            let key = (unit, class, name.clone(), args.len());
            let method = declarations.templates.methods.get(&key)?;
            Some((key, method))
        });
        let Some(((unit, owner, ..), method)) = found else {
            if written.is_some() {
                return Err(error(format!(
                    "E_GENERIC: no generic method {name} with {} parameters",
                    args.len()
                )));
            }
            declarations
                .found
                .borrow_mut()
                .insert(site.clone(), Answer::Plain);
            return self.call(scope, callee, args, false);
        };
        if self.signature.owner != class && !self.opens(method.public, unit) {
            return Err(error("private method"));
        }
        let (answer, ty) = self.read_call(scope, unit, method, written, args)?;
        declarations
            .found
            .borrow_mut()
            .insert(site.clone(), Answer::Method((unit, owner), answer));
        ty
    }
    /// The type arguments of a call, and the value it gives in this pass.
    #[allow(clippy::type_complexity)]
    fn read_call(
        &mut self,
        scope: &mut Scope,
        owner: usize,
        function: &RawFunction,
        written: Option<&[TypeSyntax]>,
        args: &[Expr],
    ) -> Result<(Vec<TypeSyntax>, Result<TypedValue, String>), String> {
        let declarations = self.declarations;
        let mut known = Known {
            owner,
            parameters: &function.type_parameters,
            types: HashMap::new(),
        };
        if let Some(written) = written {
            declarations.give(&mut known, &function.name, written)?;
        }
        let mut problem = None;
        let mut functions = Vec::new();
        for (position, arg) in args.iter().enumerate() {
            let (parameter, arg) = match arg {
                Expr::NamedArg(label, value) => (
                    function
                        .params
                        .iter()
                        .find(|parameter| parameter.name == *label)
                        .ok_or_else(|| error(format!("unknown named argument {label}")))?,
                    value.as_ref(),
                ),
                arg => (&function.params[position], arg),
            };
            let arg = bare(arg);
            // A lambda takes its parameter types from the other arguments.
            if function::is_function(&parameter.ty) && self.function_literal(scope, arg) {
                functions.push((&parameter.ty, arg));
                continue;
            }
            // A list without a declared type is read item by item.
            if let (Expr::List(items), [element]) = (arg, parameter.ty.args.as_slice())
                && matches!(parameter.ty.name.as_slice(), [name] if name == "List" || name == "Array")
            {
                for item in items {
                    // Its lambdas take their parameter types from the other arguments too.
                    if function::is_function(element) && self.function_literal(scope, item) {
                        functions.push((element, item));
                        continue;
                    }
                    match self.expression(scope, item) {
                        Ok(value) => declarations.learn(&mut known, element, value.ty),
                        Err(message) => problem = problem.or(Some(message)),
                    }
                }
                continue;
            }
            match self.expression(scope, arg) {
                Ok(value) => declarations.learn(&mut known, &parameter.ty, value.ty),
                Err(message) => problem = problem.or(Some(message)),
            }
        }
        for (pattern, arg) in functions {
            let params = pattern.args[1..]
                .iter()
                .map(|ty| declarations.close(&known, ty))
                .collect::<Option<Vec<_>>>();
            let result = declarations.close(&known, &pattern.args[0]);
            let worker = function::is_sendable(pattern).then(|| function::gives_future(pattern));
            match self.literal_type(scope, arg, pattern.args.len() - 1, params, result, worker) {
                Ok(Some(ty)) => declarations.learn(&mut known, pattern, ty),
                Ok(None) => {}
                Err(message) => problem = problem.or(Some(message)),
            }
        }
        let mut answer = Vec::new();
        for parameter in &function.type_parameters {
            let name = parameter.name.as_str();
            if parameter.default.is_some() && !known.types.contains_key(name) {
                continue;
            }
            let ty = known
                .types
                .get(name)
                .and_then(|ty| declarations.written(*ty))
                .ok_or_else(|| {
                    let reason = problem
                        .as_ref()
                        .map_or(String::new(), |message| format!(" ({message})"));
                    error(format!(
                        "E_GENERIC: write the type arguments of {}; {} does not follow from the arguments{reason}",
                        function.name, parameter.name
                    ))
                })?;
            answer.push(labeled(name, ty));
        }
        // Going on finds the other open calls of this body in the same pass.
        let value = declarations
            .close(&known, &function.result)
            .ok_or_else(|| error(format!("the result of {} has no copy yet", function.name)))
            .map(|ty| {
                if ty.owner() {
                    TypedValue::owned(ty, Value::Int(0))
                } else {
                    TypedValue::plain(ty, Value::Int(0))
                }
            });
        Ok((answer, value))
    }
}
/// `Poll.Ready`, `Poll.Count(7)` or `Poll.Ready { value: 7 }` with an open
/// owner: the name before the variant, its site, the variant and its fields.
type OpenVariant<'a> = (&'a Expr, usize, &'a str, Vec<(Option<&'a str>, &'a Expr)>);
fn open_variant(expr: &Expr) -> Option<OpenVariant<'_>> {
    let (path, fields) = match expr {
        Expr::Member(..) => (expr, vec![]),
        Expr::Call(callee, args) => (
            callee.as_ref(),
            args.iter().map(|arg| (None, arg)).collect(),
        ),
        Expr::Variant(callee, fields) => (
            callee.as_ref(),
            fields
                .iter()
                .map(|(name, value)| (Some(name.as_str()), value))
                .collect(),
        ),
        _ => return None,
    };
    let Expr::Member(owner, variant) = path else {
        return None;
    };
    let (owner, site) = open_site(owner)?;
    Some((owner, site, variant, fields))
}
/// `expr` as it was written, before its owner became an open site.
fn closed_variant(expr: &Expr) -> Expr {
    match expr {
        Expr::Member(owner, name) => {
            let owner = open_site(owner).map_or(owner.as_ref(), |(owner, _)| owner);
            Expr::Member(Box::new(owner.clone()), name.clone())
        }
        Expr::Call(callee, args) => Expr::Call(Box::new(closed_variant(callee)), args.clone()),
        Expr::Variant(callee, fields) => {
            Expr::Variant(Box::new(closed_variant(callee)), fields.clone())
        }
        expr => expr.clone(),
    }
}

impl Checker<'_> {
    /// A variant of a generic enum that waits for its type arguments. The
    /// expected type decides; without one, the fields do. This pass is not kept.
    pub(super) fn open_variant(
        &mut self,
        scope: &mut Scope,
        expr: &Expr,
        expected: Option<Ty>,
    ) -> Result<Option<TypedValue>, String> {
        let Some((owner, site, variant, given)) = open_variant(expr) else {
            return Ok(None);
        };
        let root = match owner {
            Expr::Member(module, _) => module.as_ref(),
            owner => owner,
        };
        if matches!(root, Expr::Name(name) if scope.contains_key(name)) {
            return self.expression(scope, &closed_variant(expr)).map(Some);
        }
        let declarations = self.declarations;
        let (site, Target::Enum(key, written)) = &declarations.templates.sites[site] else {
            return Err(error("a generic function has no variants"));
        };
        let item = &declarations.templates.enums[key];
        let fields = item
            .fields(variant)
            .ok_or_else(|| error(format!("unknown enum variant {variant}")))?;
        let mut known = Known {
            owner: key.0,
            parameters: &item.type_parameters,
            types: HashMap::new(),
        };
        declarations.give(&mut known, &key.1, written)?;
        let wanted = expected.and_then(|ty| declarations.arguments_of(ty, key));
        for (parameter, ty) in item
            .type_parameters
            .iter()
            .zip(wanted.into_iter().flatten())
        {
            known.types.entry(&parameter.name).or_insert(ty);
        }
        let mut problem = None;
        let mut waiting = given;
        // A field may need what a later one says, so go on while that helps.
        loop {
            let before = waiting.len();
            let mut left = Vec::new();
            for (field, value) in waiting {
                let (_, pattern) = fields
                    .iter()
                    .find(|(name, _)| name.as_deref() == field)
                    .ok_or_else(|| error(format!("E_TYPE: enum variant {variant} field")))?;
                let wanted = declarations.close(&known, pattern);
                let mut attempt = scope.clone();
                match self.expression_expected(&mut attempt, value, wanted) {
                    Ok(found) => {
                        *scope = attempt;
                        declarations.learn(&mut known, pattern, found.ty);
                    }
                    Err(message) => {
                        problem = Some(message);
                        left.push((field, value));
                    }
                }
            }
            if left.is_empty() || left.len() == before {
                break;
            }
            waiting = left;
        }
        let mut answer = Vec::new();
        for parameter in &item.type_parameters {
            let name = parameter.name.as_str();
            if parameter.default.is_some() && !known.types.contains_key(name) {
                continue;
            }
            let ty = known
                .types
                .get(name)
                .and_then(|ty| declarations.written(*ty))
                .ok_or_else(|| {
                    let reason = problem
                        .as_ref()
                        .map_or(String::new(), |message| format!(" ({message})"));
                    error(format!(
                        "E_GENERIC: write the type arguments, as in {}<...>.{variant}; {} does not follow from the expected type or the fields{reason}",
                        key.1, parameter.name
                    ))
                })?;
            answer.push(labeled(name, ty));
        }
        let answer = Answer::Types(answer);
        declarations.found.borrow_mut().insert(site.clone(), answer);
        let whole = TypeSyntax {
            name: vec![key.1.clone()],
            args: item
                .type_parameters
                .iter()
                .map(|parameter| TypeSyntax {
                    name: vec![parameter.name.clone()],
                    args: Vec::new(),
                    lifetime: None,
                })
                .collect(),
            lifetime: None,
        };
        let ty = declarations
            .close(&known, &whole)
            .ok_or_else(|| error(format!("{} has no copy for these types yet", key.1)))?;
        Ok(Some(if ty.owner() {
            TypedValue::owned(ty, Value::Int(0))
        } else {
            TypedValue::plain(ty, Value::Int(0))
        }))
    }
}
/// The argument without the words that lend, move or copy it.
fn bare(mut arg: &Expr) -> &Expr {
    while let Expr::Prefix(op, inner) = arg
        && matches!(
            op.as_str(),
            "borrow!" | "borrow! mut" | "mut" | "take!" | "copy!"
        )
    {
        arg = inner;
    }
    arg
}
