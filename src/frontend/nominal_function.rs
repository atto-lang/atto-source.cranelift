//! Function values: `fnc(int) => int` as the type of a local, a parameter or a
//! result (atto-spec callable-owned-closure-abi-v1 and the decision on function
//! type spellings).
//!
//! A function value is an immutable record with the captured values. Its record
//! schema names the code, so a call finds its target the way an interface call
//! does, and no address or index that a program could forge exists at run time.
//! The value owns its captures, which are copied when the value is made. Only
//! `int` and `bool` bindings that never change can be captured.
use super::*;

/// Record schemas of function values lie between the classes and the sums.
const ENVIRONMENT: usize = 1 << 19;
const MAX_LAMBDAS: usize = 512;
const MAX_CAPTURES: usize = 16;

/// `|int a, b| : int -> a + b`, or a body of statements in braces.
#[derive(Clone, Debug)]
pub(super) struct LambdaSyntax {
    pub(super) params: Vec<(Option<TypeSyntax>, String)>,
    pub(super) result: Option<TypeSyntax>,
    pub(super) body: Vec<Stmt>,
}
/// The signature of a function type, and the code of each value made for it.
pub(super) struct FunctionType {
    params: Vec<Ty>,
    result: Ty,
    targets: Targets,
}
/// The class or environment, and the function, behind each possible receiver.
/// A function type learns its targets while the program is checked.
#[derive(Clone, Default)]
pub(crate) struct Targets(Rc<RefCell<Vec<(usize, usize)>>>);
impl Targets {
    pub(super) fn of(list: Vec<(usize, usize)>) -> Self {
        Self(Rc::new(RefCell::new(list)))
    }
    pub(crate) fn list(&self) -> Vec<(usize, usize)> {
        self.0.borrow().clone()
    }
}
/// The compiled body of one function value. Its first parameter is the record.
pub(super) struct Lambda {
    ty: usize,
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
    /// Only statement, initializer, return and grouped roots admit a trailing
    /// callback. Keep ordinary calls on the usual expression path.
    pub(super) fn call_root(&mut self, depth: usize) -> Result<Expr, String> {
        let start = self.at;
        let member = self.tokens.get(start + 1).is_some_and(|t| t == ".");
        let arg = start + if member { 3 } else { 1 };
        if !self.brace_lambda_at(arg + 1)
            || !self.tokens[arg]
                .starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '_' | '"' | '\''))
            || !self
                .peek()
                .starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        {
            return self.expr(0, depth);
        }
        let mut callee = Expr::Name(self.name()?);
        if member {
            self.need(".")?;
            callee = Expr::Member(Box::new(callee), self.name()?);
        }
        let first = if self.peek().starts_with(['"', '\'']) {
            let text = crate::frontend::quoted_source::decode_ordinary(self.peek())?;
            self.at += 1;
            Expr::Text(text)
        } else {
            Expr::Name(self.name()?)
        };
        let callback = self.lambda(depth + 1)?;
        self.trailing_end = self.at;
        self.root = start;
        Ok(Expr::Call(Box::new(callee), vec![first, callback]))
    }

    pub(super) fn statement_end(&mut self) -> Result<(), String> {
        if self.at == self.trailing_end {
            self.eat(";");
            Ok(())
        } else {
            self.need(";")
        }
    }

    pub(super) fn brace_lambda_at(&self, at: usize) -> bool {
        self.tokens.get(at).is_some_and(|t| t == "{")
            && (self
                .tokens
                .get(at + 1)
                .is_some_and(|t| matches!(t.as_str(), "|" | "->"))
                || self.tokens.get(at + 2).is_some_and(|t| t == "->"))
    }

    /// Whether a lambda starts here.
    pub(super) fn at_lambda(&self) -> bool {
        matches!(self.peek(), "{" | "|" | "||")
            || (self.peek() == "susp"
                && self
                    .tokens
                    .get(self.at + 1)
                    .is_some_and(|token| token == "|"))
    }
    pub(super) fn lambda(&mut self, depth: usize) -> Result<Expr, String> {
        // Initializers restart expression precedence and depth. Bound nested
        // lambda blocks independently across those statement boundaries.
        if self.lambda_depth >= MAX_DEPTH {
            return Err(error("lambda nesting limit"));
        }
        self.lambda_depth += 1;
        let parsed = self.lambda_inner(depth);
        self.lambda_depth -= 1;
        parsed
    }

    fn lambda_inner(&mut self, depth: usize) -> Result<Expr, String> {
        self.cover_refuse("a lambda");
        let suspends = self.eat("susp");
        let mut params = Vec::new();
        let inside = !suspends && self.eat("{");
        if inside && self.peek() != "|" {
            if self.peek() != "->" {
                if matches!(self.peek(), "(" | "||") {
                    return Err(error("E_LAMBDA_HEAD: use |Type name| or one inferred name"));
                }
                params.push((None, self.name()?));
            }
        } else if !self.eat("||") {
            self.need("|")?;
            loop {
                let next = self.tokens.get(self.at + 1).map(String::as_str);
                params.push(match next {
                    Some("," | "|") => (None, self.name()?),
                    Some(":") => {
                        let name = self.name()?;
                        self.need(":")?;
                        (Some(self.single_ty(0)?), name)
                    }
                    _ => {
                        let ty = self.single_ty(0)?;
                        (Some(ty), self.name()?)
                    }
                });
                if params.len() > MAX_FIELDS {
                    return Err(error("lambda parameter limit"));
                }
                if !self.eat(",") {
                    break;
                }
            }
            self.need("|")?;
        }
        // Discards keep their ABI slots without introducing a source binding.
        let mut names = BTreeSet::new();
        for (index, (_, name)) in params.iter_mut().enumerate() {
            if name == "_" {
                *name = format!("$discard{index}");
            } else if !names.insert(name.clone()) {
                return Err(error("E_LAMBDA_BINDING: duplicate parameter name"));
            }
        }
        let result = if !inside && self.eat(":") {
            Some(self.result_ty()?)
        } else {
            None
        };
        self.need("->")?;
        let mut body = if inside || self.eat("{") {
            let body = Parser::statements(self, &["}"], depth + 1)?;
            self.need("}")?;
            body
        } else {
            vec![Stmt::Return(Some(self.expr(0, depth + 1)?))]
        };
        // The stages of a stream take this form and read its type off the stream.
        if let ([(None, name)], None, [Stmt::Return(Some(_))]) =
            (params.as_slice(), &result, body.as_slice())
            && let Some(Stmt::Return(Some(value))) = body.pop()
        {
            return Ok(Expr::Lambda(name.clone(), suspends, Box::new(value)));
        }
        if suspends {
            return Err(error(SUSPENDING));
        }
        Ok(Expr::Function(Box::new(LambdaSyntax {
            params,
            result,
            body,
        })))
    }
}
/// `|name| -> body` in the general form.
fn short_lambda(name: &str, body: &Expr) -> LambdaSyntax {
    LambdaSyntax {
        params: vec![(None, name.to_owned())],
        result: None,
        body: vec![Stmt::Return(Some(body.clone()))],
    }
}
const SUSPENDING: &str = "E_FUNCTION_TYPE: a function value cannot suspend yet";

pub(super) const ONLY_ALONE: &str = "E_FUNCTION_TYPE: a function value can be a local, a parameter or a result, not yet part of another value";

/// A value whose type was inferred and that another value is about to hold.
pub(super) fn not_inside(ty: Ty) -> Result<(), String> {
    match ty {
        Ty::Function(_) => Err(error(ONLY_ALONE)),
        _ => Ok(()),
    }
}
pub(super) fn is_function(ty: &TypeSyntax) -> bool {
    ty.name.as_slice() == ["$fnc"]
}
fn function_syntax(result: TypeSyntax, params: Vec<TypeSyntax>) -> TypeSyntax {
    let mut args = vec![result];
    args.extend(params);
    TypeSyntax {
        name: vec!["$fnc".into()],
        args,
        lifetime: None,
    }
}

impl Declarations {
    /// The type of a field or an element, which cannot be a function yet.
    pub(super) fn resolve_member(&self, unit: usize, ty: &TypeSyntax) -> Result<Ty, String> {
        let ty = self.resolve_type(unit, ty)?;
        not_inside(ty)?;
        Ok(ty)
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
        Ok(self.function_type(types, result))
    }
    /// The result and then the parameters, in the order of `function_syntax`.
    pub(super) fn function_parts(&self, ty: usize) -> Vec<Ty> {
        let ty = &self.function_types.borrow()[ty];
        std::iter::once(ty.result)
            .chain(ty.params.iter().copied())
            .collect()
    }
    fn function_type(&self, params: Vec<Ty>, result: Ty) -> Ty {
        let mut types = self.function_types.borrow_mut();
        let known = types
            .iter()
            .position(|ty| ty.result == result && ty.params == params);
        Ty::Function(known.unwrap_or_else(|| {
            types.push(FunctionType {
                params,
                result,
                targets: Targets::default(),
            });
            types.len() - 1
        }))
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
            let targets = &types[lambda.ty].targets;
            targets
                .0
                .borrow_mut()
                .push((ENVIRONMENT + index, functions.len()));
            functions.push(lambda.function);
        }
        types.iter().any(|ty| ty.targets.0.borrow().len() > 1)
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
        let Ty::Function(index) = ty else {
            return Ok(None);
        };
        match expr {
            Expr::Lambda(_, true, _) => Err(error(SUSPENDING)),
            Expr::Lambda(name, false, body) => self
                .lambda(scope, &short_lambda(name, body), Some(index))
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
    /// function type are known.
    pub(super) fn literal_type(
        &mut self,
        scope: &mut Scope,
        expr: &Expr,
        arity: usize,
        params: Option<Vec<Ty>>,
        result: Option<Ty>,
    ) -> Result<Option<Ty>, String> {
        let syntax = match expr {
            Expr::Lambda(_, true, _) => return Err(error(SUSPENDING)),
            Expr::Lambda(name, false, body) => short_lambda(name, body),
            Expr::Function(syntax) => syntax.as_ref().clone(),
            _ => {
                let names = &self.declarations.function_names;
                let index = self
                    .named_unit(scope, expr)
                    .and_then(|(owner, name)| names.get(&(owner, name.to_owned(), arity)));
                return Ok(index.map(|index| {
                    let target = &self.declarations.functions[*index];
                    let params = target.params.iter().map(|formal| formal.ty).collect();
                    self.declarations.function_type(params, target.result)
                }));
            }
        };
        self.lambda_of(scope, &syntax, params, result)
            .map(|value| Some(value.ty))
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
        let (params, result) = {
            let types = self.declarations.function_types.borrow();
            (types[ty].params.clone(), types[ty].result)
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
        if target.suspends || target.routine {
            return Err(error(format!(
                "E_FUNCTION_TYPE: {name} may wait, and a function value cannot yet"
            )));
        }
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
        let names: Vec<_> = (0..params.len()).map(|n| format!("${n}")).collect();
        let call = Expr::Call(
            Box::new(callee.clone()),
            names.iter().cloned().map(Expr::Name).collect(),
        );
        let syntax = LambdaSyntax {
            params: names.into_iter().map(|name| (None, name)).collect(),
            result: None,
            body: vec![Stmt::Return(Some(call))],
        };
        self.lambda(scope, &syntax, Some(ty)).map(Some)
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
                let types = self.declarations.function_types.borrow();
                (Some(types[index].params.clone()), Some(types[index].result))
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
        let captures = self.captures(scope, syntax)?;

        let signature = Signature {
            checked_on_call: false,
            copy: self.signature.copy,
            name: format!("a function value in {}", self.signature.name),
            unit,
            owner: self.signature.owner,
            constructor: None,
            public: Visibility::Private,
            routine: false,
            suspends: false,
            actor: None,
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
        for ((_, name), ty) in syntax.params.iter().zip(&params) {
            let access = if ty.owner() {
                Access::Read
            } else {
                Access::Copy
            };
            inner.bind(&mut inside, name.clone(), *ty, access, read, None)?;
        }
        let environment = ENVIRONMENT + inner.lambda_base;
        let mut locals = Vec::new();
        for (name, ty, _) in &captures {
            locals.push(inner.bind(&mut inside, name.clone(), *ty, Access::Copy, read, None)?);
        }
        let (code, result) = inner.lambda_body(&mut inside, syntax, result)?;
        if inner.uses_http || !inner.serve_callbacks.is_empty() || !inner.tasks.is_empty() {
            return Err(error(
                "E_FUNCTION_TYPE: a function value cannot start tasks or serve requests yet",
            ));
        }
        // Values inside this one come first, so its own number is known only now.
        let environment = environment + inner.lambdas.len();
        let mut body: Vec<_> = locals
            .into_iter()
            .enumerate()
            .map(|(field, local)| {
                let record = Box::new(Value::Local(RECEIVER));
                Instruction::Let(local, Value::Field(environment, field, record))
            })
            .collect();
        body.extend(code);
        let Ty::Function(ty) = self.declarations.function_type(params, result) else {
            unreachable!()
        };
        inner.local_types[RECEIVER] = Ty::Function(ty);
        self.adopt_uses(&inner);
        let function = Function {
            routine: false,
            suspends: false,
            spawns_tasks: false,
            actor: None,
            result,
            parameters: 1 + syntax.params.len(),
            locals: inner.locals,
            local_types: inner.local_types,
            body,
        };
        self.lambdas.extend(inner.lambdas);
        self.lambdas.push(Lambda { ty, function });
        if self.lambda_base + self.lambdas.len() > MAX_LAMBDAS {
            return Err(error("function value limit"));
        }
        if let Some(audit) = &mut self.audit {
            audit.unsupported("function value outside bounded ownership observation");
        }
        let values = captures.into_iter().map(|(_, _, value)| value).collect();
        Ok(TypedValue::owned(
            Ty::Function(ty),
            Value::New(environment, 0, values),
        ))
    }
    /// The body of a value, and its result type when none was given.
    fn lambda_body(
        &mut self,
        scope: &mut Scope,
        syntax: &LambdaSyntax,
        result: Option<Ty>,
    ) -> Result<(Vec<Instruction>, Ty), String> {
        if let [Stmt::Return(Some(value))] = syntax.body.as_slice() {
            let value = self.expression_expected(scope, value, result)?;
            let result = result.unwrap_or(value.ty);
            let value = self.expect_value(value, result, result.owner())?;
            let code = if result == Ty::Void {
                vec![Instruction::Eval(value), Instruction::Return(None)]
            } else {
                vec![Instruction::Return(Some(value))]
            };
            return Ok((code, result));
        }
        // Only infer through local declarations and conditional returns.
        // Keep ordinary arm checking, ownership cleanup and reachability.
        fn inferable(body: &[Stmt]) -> bool {
            body.iter().all(|stmt| match stmt {
                Stmt::Let(..) | Stmt::Return(..) => true,
                Stmt::If(_, yes, no) => inferable(yes) && inferable(no),
                _ => false,
            })
        }
        if result.is_none() && !syntax.body.is_empty() && inferable(&syntax.body) {
            self.expected_return = None;
            let (code, returned) = self.statements(scope, &syntax.body)?;
            if !returned {
                return Err(error("missing return on a control-flow path"));
            }
            let inferred = self
                .expected_return
                .ok_or_else(|| error("E_FUNCTION_TYPE: missing result"))?;
            return Ok((code, inferred));
        }
        let result = result.or_else(|| syntax.body.is_empty().then_some(Ty::Void));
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
    /// The outer bindings that the body names, read where the value is made.
    fn captures(
        &mut self,
        scope: &mut Scope,
        syntax: &LambdaSyntax,
    ) -> Result<Vec<(String, Ty, Value)>, String> {
        let mut names = BTreeSet::new();
        let mut body = syntax.body.clone();
        generics::walk_body(&mut body, &mut |node| {
            if let generics::Node::Expr(Expr::Name(name)) = node {
                names.insert(name.clone());
            }
            Ok(())
        })?;
        let mut captures = Vec::new();
        for name in names {
            if syntax.params.iter().any(|(_, param)| *param == name) {
                continue;
            }
            let Some(binding) = scope.get(&name) else {
                continue;
            };
            if binding.call_only {
                return Err(call_only::refused(&name));
            }
            if !matches!(binding.ty, Ty::Int | Ty::Double | Ty::Bool) || binding.flavor.rebinds() {
                return Err(error(format!(
                    "E_CAPTURE: a function value can keep only int, double and bool values that never change, and {name} is not one; for a let binding, copy it to a val first"
                )));
            }
            let ty = binding.ty;
            let value = self
                .expression(scope, &Expr::Name(name.clone()))?
                .expect(ty, false)?;
            captures.push((name, ty, value));
        }
        if captures.len() > MAX_CAPTURES {
            return Err(error("E_CAPTURE: a function value can keep 16 values"));
        }
        Ok(captures)
    }
    /// Calls `receiver`, which has a function type. The call only borrows it.
    pub(super) fn function_call(
        &mut self,
        scope: &mut Scope,
        receiver: TypedValue,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        let Ty::Function(index) = receiver.ty else {
            return Err(error("unsupported callable expression"));
        };
        let (formals, result, targets) = {
            let ty = &self.declarations.function_types.borrow()[index];
            let formals: Vec<_> = ty.params.iter().copied().map(formal).collect();
            (formals, ty.result, ty.targets.clone())
        };
        if args.iter().any(|arg| matches!(arg, Expr::NamedArg(..))) {
            return Err(error("a function type has no parameter names"));
        }
        let arguments = self.call_arguments(scope, args, &formals, true, None, true)?;
        Self::no_rows(&arguments)?;
        let value = Value::InterfaceCall(targets, Box::new(receiver.value), arguments);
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
        self.uses_cleanup |= inner.uses_cleanup;
        self.uses_nio |= inner.uses_nio;
        self.uses_stdout |= inner.uses_stdout;
        self.uses_process |= inner.uses_process;
        self.uses_cli |= inner.uses_cli;
        self.uses_pop |= inner.uses_pop;
        self.uses_codepoints |= inner.uses_codepoints;
        self.uses_double_text |= inner.uses_double_text;
        self.uses_split |= inner.uses_split;
        self.uses_dispatch |= inner.uses_dispatch;
        self.uses_array_set |= inner.uses_array_set;
    }
}
