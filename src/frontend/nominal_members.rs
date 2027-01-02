//! `option.map(f)`, `result.and_then(f)`, `array.filter(f)` and the other methods
//! whose bodies are shared Atto functions. atto-common-source lists them in
//! contracts/virtual-members-v1; the bodies are `alloc/option_with`,
//! `alloc/result_with`, `alloc/array_with` and, for `f::compose g`, `alloc/callable`.
//!
//! `value.map(f)` is a call of the shared `map(value, f)`. A program that may use
//! such a method gets the files as units of its own, like the built-in pairs.
//! They are generic functions, so the call is an open site (`inference`), and its
//! answer puts the value in front of the other arguments.
use super::*;
use std::sync::OnceLock;

const FILES: [(Of, &str); 5] = [
    (
        Of::Future,
        include_str!("../../stdlib/std/future_with.atto"),
    ),
    (
        Of::Function,
        include_str!("../../stdlib/alloc/callable.atto"),
    ),
    (
        Of::Array,
        include_str!("../../stdlib/alloc/array_with.atto"),
    ),
    (
        Of::Option,
        include_str!("../../stdlib/alloc/option_with.atto"),
    ),
    (
        Of::Result,
        include_str!("../../stdlib/alloc/result_with.atto"),
    ),
];

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Of {
    Array,
    Function,
    Future,
    Option,
    Result,
}

/// How the value that has the method is passed.
#[derive(Clone, Copy)]
pub(super) enum Receiver {
    /// As it is: a value that nothing else owns, or an array, which is only lent.
    Given,
    /// The method takes the value of a name or a field.
    Taken,
    /// It holds only values that copy, so the name keeps it.
    Copied,
}

/// Starts the name of a method of a function: `f::compose g` calls `::compose`.
const OF_FUNCTION: &str = "::";
pub(super) fn is_function_method(name: &str) -> bool {
    name.starts_with(OF_FUNCTION)
}
/// The name of the shared function behind a method.
pub(super) fn function_name(method: &str) -> &str {
    method.strip_prefix(OF_FUNCTION).unwrap_or(method)
}

/// The names in the files.
fn names() -> &'static HashSet<&'static str> {
    static NAMES: OnceLock<HashSet<&'static str>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let lines = FILES.iter().flat_map(|(_, source)| source.lines());
        lines
            .filter_map(|line| line.trim_start().strip_prefix("pub fnc "))
            .filter_map(|rest| rest.split(['<', '(']).next())
            .collect()
    })
}

/// No program can write this name, so it cannot hide one of its own.
const MARK: &str = "$member";
pub(super) fn local(of: Of, receiver: Receiver, copy: &str) -> String {
    let how = match receiver {
        Receiver::Given => "given",
        Receiver::Taken => "take!",
        Receiver::Copied => "copy!",
    };
    format!("{MARK} {how} {of:?} {copy}")
}
/// Makes `value.<shared>(rest)` the call `<shared>(value, rest)`.
pub(super) fn pass_receiver(callee: &mut Expr, arguments: &mut Vec<Expr>) {
    let Expr::Member(_, name) = callee else {
        return;
    };
    let Some(how) = name.strip_prefix(MARK).and_then(|rest| rest.get(1..6)) else {
        return;
    };
    let how = how.to_owned();
    let function = Expr::Name(std::mem::take(name));
    let Expr::Member(value, _) = std::mem::replace(callee, function) else {
        unreachable!()
    };
    arguments.insert(
        0,
        match how.as_str() {
            "given" => *value,
            _ => Expr::Prefix(how, value),
        },
    );
}

impl Parser {
    /// Whether the file has `.map(` or another of these names.
    pub(super) fn calls_members(&self) -> bool {
        self.tokens.windows(3).any(|next| {
            next[0] == ":" && next[1] == ":" && names().contains(next[2].as_str())
                || next[0] == "."
                    && matches!(next[2].as_str(), "(" | "<")
                    && names().contains(next[1].as_str())
        })
    }
    pub(super) fn at_function_method(&self) -> bool {
        self.peek() == ":"
            && self.tokens.get(self.at + 1).is_some_and(|next| next == ":")
            && self
                .tokens
                .get(self.at + 2)
                .is_some_and(|name| matches!(name.as_str(), "compose" | "and_then"))
    }
    /// `f::compose g` and `f::and_then g`, also written `f::compose(g)`,
    /// `f::compose::call g` and `f::compose::do g` (atto-spec
    /// explicit-invocation-v1). A program cannot name the method without calling it.
    pub(super) fn function_method(&mut self, function: Expr, depth: usize) -> Result<Expr, String> {
        self.at += 2;
        let method = format!("{OF_FUNCTION}{}", self.name()?);
        if self.peek() == ":" && self.tokens.get(self.at + 1).is_some_and(|next| next == ":") {
            self.at += 2;
            if !(self.eat("call") || self.eat("do")) {
                return Err(error(format!(
                    "E_INTRINSIC: {method} can only be called, as in `f{method} g`"
                )));
            }
        }
        let grouped = self.peek() == "(";
        let arguments = if grouped {
            self.arguments(depth + 1)?
        } else {
            vec![self.expr(OPERAND, depth + 1)?]
        };
        if arguments.len() != 1 {
            return Err(error(format!(
                "E_ARITY: {method} takes one function, found {}",
                arguments.len()
            )));
        }
        let nested = |argument: &Expr| matches!(argument, Expr::Call(callee, _) if matches!(callee.as_ref(), Expr::Member(_, name) if is_function_method(name)));
        if !grouped && arguments.iter().any(nested) {
            return Err(error(format!(
                "E_INTRINSIC: put parentheses around one of the calls of {method}"
            )));
        }
        let callee = Expr::Member(Box::new(function), method);
        Ok(Expr::Call(Box::new(callee), arguments))
    }
}

impl ModuleGraph {
    /// Adds the shared methods, if a file may use one.
    pub(super) fn add_members(&mut self) -> Result<(), String> {
        if !self.units.iter().any(|unit| unit.calls_members) {
            return Ok(());
        }
        for (of, source) in FILES {
            if of == Of::Future {
                let library = self.units.len();
                for unit in self.units.iter_mut().filter(|unit| unit.calls_futures) {
                    unit.imports.entry(future::NAME.into()).or_insert(library);
                }
            }
            let mut unit = Parser::new(source, &[])?.unit(false, true)?;
            unit.built_in = true;
            unit.members_of = Some(of);
            self.units.push(unit);
        }
        Ok(())
    }
}

impl Checker<'_> {
    /// The unit with the body of `ty.name(...)`, if that is a shared function.
    pub(super) fn shared_member(&self, ty: Ty, name: &str, arity: usize) -> Option<(Of, usize)> {
        let of = match ty {
            Ty::Array(_) if !self.declarations.is_list(ty) => Of::Array,
            Ty::Option(_) => Of::Option,
            Ty::Result(_) => Of::Result,
            Ty::Future(_) | Ty::TaskFuture(_) => Of::Future,
            _ => return None,
        };
        self.shared_function(of, name, arity)
    }
    fn shared_function(&self, of: Of, name: &str, arity: usize) -> Option<(Of, usize)> {
        let templates = &self.declarations.templates;
        let unit = *templates.members.get(&of)?;
        let key = (unit, name.to_owned(), arity + 1);
        templates.functions.contains_key(&key).then_some((of, unit))
    }
    /// The same for `f::compose g`, whose name decides alone.
    pub(super) fn function_method_body(&self, name: &str) -> Option<(Of, usize)> {
        self.shared_function(Of::Function, function_name(name), 1)
    }
    /// The error for a shared method with the wrong number of arguments.
    pub(super) fn shared_member_arity(&self, ty: Ty, name: &str, found: usize) -> Option<String> {
        let takes = (0..4).find(|count| self.shared_member(ty, name, *count).is_some())?;
        Some(error(format!(
            "E_ARITY: {name} takes {takes} argument(s), found {found}"
        )))
    }
    pub(super) fn receiver_use(&self, scope: &Scope, receiver: &Expr, ty: Option<Ty>) -> Receiver {
        let place = match receiver {
            _ if matches!(ty, Some(Ty::Array(_))) => false,
            Expr::Name(name) => scope.contains_key(name),
            Expr::Member(..) | Expr::Index(..) => true,
            _ => false,
        };
        match (place, ty.is_some_and(|ty| self.declarations.copy_sum(ty))) {
            (false, _) => Receiver::Given,
            (true, false) => Receiver::Taken,
            (true, true) => Receiver::Copied,
        }
    }
}
