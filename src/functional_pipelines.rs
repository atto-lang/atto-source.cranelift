//! Strict pure-int64 Atto functional-pipeline expansion into the existing
//! native Cranelift Expr IR. No host expression evaluation or JIT fallback.
//! Only single-use lexical bindings/call parameters are admitted, because
//! the stage-0 Expr IR has no let node; this keeps checked evaluation order
//! and exact-once semantics for the admitted subset.

use crate::frontend::{Expr, Program, validate_ast_depth};

/// The instrumented scalar graph and its sites (atto.tool-hooks.v1).
pub(crate) fn parse_coverage_native(source: &str) -> Result<(Vec<Fn>, Vec<CoverSite>), String> {
    validate_source_envelope(source)?;
    Parser::new(source, LINKED_MAX_ARITY)?.parse_with_coverage()
}

/// Distinguish real tuple/named source syntax from synthetic binding IR.
/// This wrapper belongs to the executable frontend, not the AOT library.
pub(crate) fn parse_cli_linked_native(source: &str) -> Result<(Vec<Fn>, bool), String> {
    validate_source_envelope(source)?;
    Parser::new(source, LINKED_MAX_ARITY)?.parse_with_source_route()
}

pub(crate) fn parse_cli_hosted_text(source: &str) -> Result<Vec<Fn>, String> {
    validate_source_envelope(source)?;
    Parser::with_scope(source, LINKED_MAX_ARITY, LinkScope::File)?.parse()
}

// Select the complete, tokenized terminal overflow profile. No fallback after
// selection; no import graph, generic or tuple/named-AOT expansion is granted.
pub(crate) fn parse_cli_overflow_linked_native(source: &str) -> Result<Option<Vec<Fn>>, String> {
    validate_source_envelope(source)?;
    let tokens = match lex(source) {
        Ok(tokens) => tokens,
        Err(_) => return Ok(None),
    };
    if !tokens.iter().any(|t| t == "try") {
        return Ok(None);
    }
    let (functions, source_tuple_or_named) =
        Parser::new(source, LINKED_MAX_ARITY)?.parse_with_source_route()?;
    if source_tuple_or_named || !requires_overflow_recovery(&functions) {
        return Err("E_LINK_OVERFLOW_PROFILE".into());
    }
    Ok(Some(functions))
}

// Select only the bounded closed multi-function conditional-return profile.
// Lexical tokens (not substring counts) distinguish the actual markers from
// comments. Once selected, parse/validate/emit errors must not fall back.
pub(crate) fn parse_cli_conditional_linked_native(source: &str) -> Result<Option<Vec<Fn>>, String> {
    validate_source_envelope(source)?;
    let tokens = match lex(source) {
        Ok(tokens) => tokens,
        Err(_) => return Ok(None),
    };
    if !tokens
        .iter()
        .any(|t| matches!(t.as_str(), "^?" | "return?" | "^?=" | "return?="))
        || tokens.iter().filter(|t| t.as_str() == "fnc").count() < 2
    {
        return Ok(None);
    }
    let functions = Parser::new(source, LINKED_MAX_ARITY)?.parse()?;
    if functions.len() < 2 {
        return Err("E_LINK_CONDITIONAL_GRAPH".into());
    }
    Ok(Some(functions))
}

impl Raw {
    fn requires_tuple_lowering(&self) -> bool {
        match self {
            Self::Tuple(_) | Self::TuplePattern(_, _, _) | Self::NamedActual(_, _) => true,
            Self::Literal(_) | Self::Bool(_) | Self::Name(_) | Self::Text(_) => false,
            Self::Not(v) | Self::Typed(_, v) | Self::Cover(_, v) => v.requires_tuple_lowering(),
            Self::Add(a, b)
            | Self::Sub(a, b)
            | Self::Mul(a, b)
            | Self::Div(a, b)
            | Self::Eq(a, b)
            | Self::Ne(a, b)
            | Self::BitAnd(a, b)
            | Self::Shift(_, a, b)
            | Self::Lt(a, b)
            | Self::Le(a, b)
            | Self::Gt(a, b)
            | Self::Ge(a, b)
            | Self::And(a, b)
            | Self::Or(a, b)
            | Self::Xor(a, b) => a.requires_tuple_lowering() || b.requires_tuple_lowering(),
            Self::If(c, y, n) | Self::ReplaceLiteral(c, y, n) => {
                c.requires_tuple_lowering()
                    || y.requires_tuple_lowering()
                    || n.requires_tuple_lowering()
            }
            Self::Call(_, args) => args.iter().any(Self::requires_tuple_lowering),
        }
    }
}
pub(crate) fn requires_tuple_lowering(functions: &[Fn]) -> bool {
    functions.iter().any(|f| {
        f.result.requires_tuple_lowering()
            || f.locals.iter().any(|(_, v)| v.requires_tuple_lowering())
    })
}
// Keep actual tuple values and patterns outside the newly admitted named-call AOT profile.
impl Raw {
    fn contains_tuple_for_aot(&self) -> bool {
        match self {
            Self::Tuple(_) | Self::TuplePattern(_, _, _) => true,
            Self::NamedActual(_, v) => v.contains_tuple_for_aot(),
            Self::Literal(_) | Self::Bool(_) | Self::Name(_) | Self::Text(_) => false,
            Self::Not(v) | Self::Typed(_, v) | Self::Cover(_, v) => v.contains_tuple_for_aot(),
            Self::Add(a, b)
            | Self::Sub(a, b)
            | Self::Mul(a, b)
            | Self::Div(a, b)
            | Self::Eq(a, b)
            | Self::Ne(a, b)
            | Self::BitAnd(a, b)
            | Self::Shift(_, a, b)
            | Self::Lt(a, b)
            | Self::Le(a, b)
            | Self::Gt(a, b)
            | Self::Ge(a, b)
            | Self::And(a, b)
            | Self::Or(a, b)
            | Self::Xor(a, b) => a.contains_tuple_for_aot() || b.contains_tuple_for_aot(),
            Self::If(c, y, n) | Self::ReplaceLiteral(c, y, n) => {
                c.contains_tuple_for_aot()
                    || y.contains_tuple_for_aot()
                    || n.contains_tuple_for_aot()
            }
            Self::Call(_, args) => args.iter().any(Self::contains_tuple_for_aot),
        }
    }
}
pub(crate) fn contains_tuple_for_aot(functions: &[Fn]) -> bool {
    functions.iter().any(|f| {
        f.result.contains_tuple_for_aot()
            || f.locals.iter().any(|(_, v)| v.contains_tuple_for_aot())
    })
}
// Dispatch a fully parsed single-main source to the typed linked backend
// when it contains a named reduction. Never grant admission from raw text.
fn has_named_boolean_call(expr: &Raw) -> bool {
    match expr {
        Raw::Call(name, args) => {
            matches!(name.as_str(), "And" | "Or" | "Xor") || args.iter().any(has_named_boolean_call)
        }
        Raw::Not(v) | Raw::NamedActual(_, v) | Raw::Typed(_, v) | Raw::Cover(_, v) => {
            has_named_boolean_call(v)
        }
        Raw::Add(a, b)
        | Raw::Sub(a, b)
        | Raw::Mul(a, b)
        | Raw::Div(a, b)
        | Raw::Eq(a, b)
        | Raw::Ne(a, b)
        | Raw::BitAnd(a, b)
        | Raw::Shift(_, a, b)
        | Raw::Lt(a, b)
        | Raw::Le(a, b)
        | Raw::Gt(a, b)
        | Raw::Ge(a, b)
        | Raw::And(a, b)
        | Raw::Or(a, b)
        | Raw::Xor(a, b) => has_named_boolean_call(a) || has_named_boolean_call(b),
        Raw::If(c, y, n) | Raw::ReplaceLiteral(c, y, n) => {
            has_named_boolean_call(c) || has_named_boolean_call(y) || has_named_boolean_call(n)
        }
        Raw::Tuple(values) => values.iter().any(has_named_boolean_call),
        Raw::TuplePattern(values, _, body) => {
            values.iter().any(has_named_boolean_call) || has_named_boolean_call(body)
        }
        Raw::Literal(_) | Raw::Bool(_) | Raw::Name(_) | Raw::Text(_) => false,
    }
}

pub(crate) fn requires_named_boolean_lowering(functions: &[Fn]) -> bool {
    functions.iter().any(|f| {
        has_named_boolean_call(&f.result) || f.locals.iter().any(|(_, v)| has_named_boolean_call(v))
    })
}

fn has_named_integer_intrinsic(expr: &Raw) -> bool {
    match expr {
        Raw::Call(name, args) => {
            matches!(
                name.as_str(),
                "Integer.rem" | "Integer.mod" | "Integer.bit_xor"
            ) || args.iter().any(has_named_integer_intrinsic)
        }
        Raw::Not(v) | Raw::NamedActual(_, v) | Raw::Typed(_, v) | Raw::Cover(_, v) => {
            has_named_integer_intrinsic(v)
        }
        Raw::Add(a, b)
        | Raw::Sub(a, b)
        | Raw::Mul(a, b)
        | Raw::Div(a, b)
        | Raw::Eq(a, b)
        | Raw::Ne(a, b)
        | Raw::BitAnd(a, b)
        | Raw::Shift(_, a, b)
        | Raw::Lt(a, b)
        | Raw::Le(a, b)
        | Raw::Gt(a, b)
        | Raw::Ge(a, b)
        | Raw::And(a, b)
        | Raw::Or(a, b)
        | Raw::Xor(a, b) => has_named_integer_intrinsic(a) || has_named_integer_intrinsic(b),
        Raw::If(c, y, n) | Raw::ReplaceLiteral(c, y, n) => {
            has_named_integer_intrinsic(c)
                || has_named_integer_intrinsic(y)
                || has_named_integer_intrinsic(n)
        }
        Raw::Tuple(values) => values.iter().any(has_named_integer_intrinsic),
        Raw::TuplePattern(values, _, body) => {
            values.iter().any(has_named_integer_intrinsic) || has_named_integer_intrinsic(body)
        }
        Raw::Literal(_) | Raw::Bool(_) | Raw::Name(_) | Raw::Text(_) => false,
    }
}

pub(crate) fn requires_named_integer_intrinsic_lowering(functions: &[Fn]) -> bool {
    functions.iter().any(|f| {
        has_named_integer_intrinsic(&f.result)
            || f.locals.iter().any(|(_, v)| has_named_integer_intrinsic(v))
    })
}

// Route a completely parsed, closed single-main conditional through the
// same typed native graph validator as private helper conditionals. Do not
// use textual syntax guesses or expand the parameterized legacy entry ABI.
pub(crate) fn requires_closed_conditional_lowering(functions: &[Fn]) -> bool {
    matches!(functions, [f] if f.name == "main" && f.params.is_empty()
        && f.return_type == ScalarType::Int && f.locals.is_empty()
        && matches!(&f.result, Raw::If(..)))
}

struct Lower<'a> {
    functions: &'a HashMap<String, Fn>,
    budget: usize,
    stack: Vec<String>,
}
impl Lower<'_> {
    fn lowered(
        &mut self,
        raw: &Raw,
        env: &HashMap<String, Expr>,
        used: &mut HashMap<String, usize>,
        order: &mut Vec<String>,
        depth: usize,
    ) -> Result<Expr, String> {
        if depth > MAX_DEPTH || self.budget == 0 {
            return Err("E_PIPE_EXPANSION_LIMIT".into());
        }
        self.budget -= 1;
        Ok(match raw {
            Raw::NamedActual(_, _) => return Err("E_PIPE_NAMED_REQUIRES_LINKED_NATIVE".into()),
            Raw::Tuple(_) | Raw::TuplePattern(_, _, _) => {
                return Err("E_PIPE_TUPLE_REQUIRES_LINKED_NATIVE".into());
            }
            // Never lower a probe to nothing on a path without counters.
            Raw::Cover(_, _) => return Err("E_COVERAGE_UNSUPPORTED".into()),
            Raw::Literal(v) => Expr::Literal(*v),
            Raw::Text(_) | Raw::Typed(_, _) | Raw::ReplaceLiteral(..) => {
                return Err("E_LINK_TEXT_HOST_REQUIRED".into());
            }
            Raw::Bool(_)
            | Raw::Not(_)
            | Raw::Eq(_, _)
            | Raw::Ne(_, _)
            | Raw::BitAnd(_, _)
            | Raw::Shift(_, _, _)
            | Raw::Lt(_, _)
            | Raw::Le(_, _)
            | Raw::Gt(_, _)
            | Raw::Ge(_, _)
            | Raw::And(_, _)
            | Raw::Or(_, _)
            | Raw::Xor(_, _)
            | Raw::If(_, _, _) => {
                return Err(
                    "E_PIPE_TYPE: typed Boolean/guard requires linked native lowering".into(),
                );
            }
            Raw::Name(n) => {
                let value = env.get(n).ok_or("E_PIPE_SYMBOL")?;
                *used.entry(n.clone()).or_default() += 1;
                order.push(n.clone());
                value.clone()
            }
            Raw::Add(a, b) => Expr::Add(
                Box::new(self.lowered(a, env, used, order, depth + 1)?),
                Box::new(self.lowered(b, env, used, order, depth + 1)?),
            ),
            Raw::Sub(a, b) => Expr::Sub(
                Box::new(self.lowered(a, env, used, order, depth + 1)?),
                Box::new(self.lowered(b, env, used, order, depth + 1)?),
            ),
            Raw::Mul(a, b) => Expr::Mul(
                Box::new(self.lowered(a, env, used, order, depth + 1)?),
                Box::new(self.lowered(b, env, used, order, depth + 1)?),
            ),
            Raw::Div(_, _) => return Err("E_PIPE_DIV_REQUIRES_LINKED_NATIVE".into()),
            Raw::Call(name, args) if name == "Integer.bit_xor" => {
                if args.len() != 2 {
                    return Err("E_INTEGER_INTRINSIC_ARITY".into());
                }
                Expr::BitXor(
                    Box::new(self.lowered(&args[0], env, used, order, depth + 1)?),
                    Box::new(self.lowered(&args[1], env, used, order, depth + 1)?),
                )
            }
            Raw::Call(name, args) if matches!(name.as_str(), "Integer.rem" | "Integer.mod") => {
                if args.len() != 2 {
                    return Err("E_INTEGER_INTRINSIC_ARITY".into());
                }
                let lhs = Box::new(self.lowered(&args[0], env, used, order, depth + 1)?);
                let rhs = Box::new(self.lowered(&args[1], env, used, order, depth + 1)?);
                if name == "Integer.rem" {
                    Expr::NamedRem(lhs, rhs)
                } else {
                    Expr::NamedMod(lhs, rhs)
                }
            }
            Raw::Call(name, args) => {
                let mut params = Vec::new();
                for arg in args {
                    params.push(self.lowered(arg, env, used, order, depth + 1)?);
                }
                self.call(name, params, depth + 1)?
            }
        })
    }
    fn call(&mut self, name: &str, args: Vec<Expr>, depth: usize) -> Result<Expr, String> {
        if depth > MAX_DEPTH {
            return Err("E_PIPE_EXPANSION_LIMIT".into());
        }
        let func = self.functions.get(name).ok_or("E_PIPE_SYMBOL")?;
        if func.params.len() != args.len() {
            return Err("E_PIPE_ARITY".into());
        }
        if self.stack.iter().any(|s| s == name) {
            return Err("E_PIPE_CYCLE".into());
        }
        self.stack.push(name.to_owned());
        let result = self.call_body(func, args, depth);
        self.stack.pop();
        result
    }
    fn call_body(&mut self, func: &Fn, args: Vec<Expr>, depth: usize) -> Result<Expr, String> {
        let mut env: HashMap<String, Expr> = func.params.iter().cloned().zip(args).collect();
        let mut used: HashMap<String, usize> = HashMap::new();
        let mut order = Vec::new();
        for (n, expr) in &func.locals {
            if env.contains_key(n) {
                return Err("E_PIPE_DUP_LOCAL".into());
            }
            let value = self.lowered(expr, &env, &mut used, &mut order, depth + 1)?;
            env.insert(n.clone(), value);
        }
        let answer = self.lowered(&func.result, &env, &mut used, &mut order, depth + 1)?;
        // Without a Cranelift let node or explicit function call IR, only
        // linearly consumed bindings are safe to substitute as pure trees.
        for n in func.params.iter().chain(func.locals.iter().map(|(n, _)| n)) {
            if used.get(n).copied() != Some(1) {
                return Err("E_PIPE_NONLINEAR_BINDING_UNSUPPORTED".into());
            }
        }
        // The call ABI evaluates argument expressions left-to-right before
        // entering the callee. Inlined parameter expressions must be observed
        // in their declaration order, or early checked failures could reorder.
        let parameter_uses: Vec<&str> = order
            .iter()
            .filter(|n| func.params.iter().any(|p| p == *n))
            .map(String::as_str)
            .collect();
        let declared_params: Vec<&str> = func.params.iter().map(String::as_str).collect();
        if parameter_uses != declared_params {
            return Err("E_PIPE_ARGUMENT_ORDER_UNSUPPORTED".into());
        }
        // Every eager val initializer must execute before later val bodies
        // and before the return expression. Enforce order of uses.
        let observed: Vec<&str> = order
            .iter()
            .filter(|n| func.locals.iter().any(|(declared, _)| declared == *n))
            .map(String::as_str)
            .collect();
        let declared: Vec<&str> = func.locals.iter().map(|(n, _)| n.as_str()).collect();
        if observed != declared {
            return Err("E_PIPE_LOCAL_ORDER_UNSUPPORTED".into());
        }
        Ok(answer)
    }
}
/// Compile a strict pure-i64 subset of named Atto functions by **checked**
/// static inlining, then let the existing Cranelift backend generate actual
/// machine code. This path is NOT an interpreter, general linker, or AOT.
pub fn parse(source: &str) -> Result<Program, String> {
    validate_source_envelope(source)?;
    compile_functions(Parser::new(source, 4)?.parse()?)
}

/// Closed static identity specialization. No runtime generic dictionary,
/// type objects, heap storage, or changes to the linked-native ABI.
pub(crate) fn parse_generic_identity(source: &str) -> Result<Option<Program>, String> {
    validate_source_envelope(source)?;
    let tokens = match lex(source) {
        Ok(tokens) => tokens,
        Err(_) => return Ok(None),
    };
    // Return-first `fnc int <- main` also contains '<' after a word.
    // Never select the generic lane for an ownership/return arrow.
    if !tokens
        .windows(4)
        .any(|w| w[0] == "fnc" && w[2] == "<" && w[3] != "-")
    {
        return Ok(None);
    }
    let mut p = Parser::from_tokens(tokens, 1);
    let mut functions = Vec::new();
    let mut formals = HashMap::<String, (String, String)>::new();
    loop {
        let public = p.eat("pub");
        p.need("fnc")?;
        let name = p.name()?;
        if !p.eat("<") {
            if name != "main" || formals.is_empty() {
                return Err("E_GENERIC_UNSUPPORTED: terminal main required".into());
            }
            p.need("(")?;
            p.need(")")?;
            if !p.eat(":") {
                p.need("->")?;
            }
            p.need("int")?;
            p.need("{")?;
            p.need("return")?;
            // Normalize only validated identity calls. The independent
            // bounded expression parser still checks nesting and arity.
            let mut normalized = Vec::new();
            while p.peek() != ";" {
                let token = p.peek().to_owned();
                if let Some((ty, value)) = formals.get(&token) {
                    p.at += 1;
                    if p.eat("<") {
                        if p.peek() != "int" {
                            p.need(ty)?;
                            p.need("=")?;
                        }
                        p.need("int")?;
                        p.need(">")?;
                    }
                    p.need("(")?;
                    normalized.push(token);
                    normalized.push("(".to_owned());
                    if p.tokens.get(p.at + 1).is_some_and(|t| t == ":" || t == "=") {
                        p.need(value)?;
                        if !p.eat(":") {
                            p.need("=")?;
                        }
                    }
                } else if matches!(token.as_str(), "(" | ")" | "+" | "-" | "*")
                    || token.as_bytes().first().is_some_and(u8::is_ascii_digit)
                {
                    normalized.push(token);
                    p.at += 1;
                } else {
                    return Err("E_GENERIC_UNSUPPORTED: closed integer expression required".into());
                }
            }
            p.need(";")?;
            p.need("}")?;
            p.need("<eof>")?;
            normalized.push("<eof>".into());
            let mut expression = Parser::from_tokens(normalized, 1);
            let result = expression.expr(0, 0, None)?;
            if expression.peek() != "<eof>" {
                return Err("E_GENERIC_UNSUPPORTED: trailing expression tokens".into());
            }
            functions.push(Fn {
                public,
                name,
                params: Vec::new(),
                param_types: Vec::new(),
                return_type: ScalarType::Int,
                locals: Vec::new(),
                result,
            });
            return Ok(Some(compile_functions(functions)?));
        }
        if public
            || matches!(name.as_str(), "main" | "init" | "_" | "self" | "arguments")
            || functions.len() >= 15
            || formals.contains_key(&name)
        {
            return Err("E_GENERIC_UNSUPPORTED: private identity required".into());
        }
        let ty = p.name()?;
        if ty == name || matches!(ty.as_str(), "_" | "self" | "arguments") {
            return Err("E_GENERIC_BINDER: invalid type binder".into());
        }
        p.need(">")?;
        p.need("(")?;
        let first = p.name()?;
        let parameter = if p.eat(":") {
            p.need(&ty)?;
            first
        } else {
            if first != ty {
                return Err("E_GENERIC_BINDER: expected type parameter".into());
            }
            p.name()?
        };
        if parameter == ty
            || parameter == name
            || matches!(parameter.as_str(), "_" | "self" | "arguments")
        {
            return Err("E_GENERIC_BINDER: invalid value binder".into());
        }
        p.need(")")?;
        if !p.eat(":") {
            p.need("->")?;
        }
        p.need(&ty)?;
        p.need("{")?;
        p.need("return")?;
        p.need(&parameter)?;
        p.need(";")?;
        p.need("}")?;
        formals.insert(name.clone(), (ty, parameter.clone()));
        functions.push(Fn {
            public,
            name,
            params: vec![parameter.clone()],
            param_types: vec![ScalarType::Int],
            return_type: ScalarType::Int,
            locals: Vec::new(),
            result: Raw::Name(parameter),
        });
    }
}

/// Admit only a closed scalar expression, and rewrite its lexical self
/// identity before the ordinary native call-graph checker sees the body.
fn close_named(
    e: &mut Raw,
    param: &str,
    own: &str,
    depth: usize,
    nodes: &mut usize,
) -> Result<(), String> {
    *nodes += 1;
    if depth > 24 || *nodes > 128 {
        return Err("E_NAMED_STAGE_BUDGET".into());
    }
    match e {
        Raw::Literal(_) => Ok(()),
        Raw::Name(n) if n == param => Ok(()),
        Raw::Add(a, b) | Raw::Sub(a, b) | Raw::Mul(a, b) => {
            close_named(a, param, own, depth + 1, nodes)?;
            close_named(b, param, own, depth + 1, nodes)
        }
        Raw::Call(n, args) if n == own && args.len() == 1 => {
            close_named(&mut args[0], param, own, depth + 1, nodes)?;
            *n = NAMED_STAGE.to_owned();
            Ok(())
        }
        _ => Err("E_NAMED_STAGE_CLOSED_INT".into()),
    }
}
/// Dedicated complete-file grammar. No fallback after token selection.
/// One public main, one literal upstream, one explicitly typed unary stage;
/// root match on the immutable parameter or a scalar return expression.
pub(crate) fn parse_named_recursive(source: &str) -> Result<Option<Vec<Fn>>, String> {
    validate_source_envelope(source)?;
    let tokens = match lex(source) {
        Ok(t) => t,
        Err(_) => return Ok(None),
    };
    if !tokens.windows(2).any(|w| w[0] == "|>" && w[1] == "fnc") {
        return Ok(None);
    }
    let mut p = Parser::from_tokens(tokens, 1);
    p.need("pub")?;
    p.need("fnc")?;
    p.need("main")?;
    p.need("(")?;
    p.need(")")?;
    if !p.eat(":") {
        p.need("->")?;
    }
    p.need("int")?;
    p.need("{")?;
    if !p.eat("return") {
        p.need("^")?;
    }
    let input = p.expr(6, 0, None)?;
    if !matches!(input, Raw::Literal(_)) {
        return Err("E_NAMED_STAGE_LITERAL_UPSTREAM".into());
    }
    p.need("|>")?;
    p.need("fnc")?;
    let own = p.name()?;
    p.need("(")?;
    p.need("int")?;
    let param = p.name()?;
    p.need(")")?;
    if own == param
        || matches!(
            own.as_str(),
            "main" | "_" | "over" | "on" | "end" | "self" | "arguments" | "And" | "Or" | "Xor"
        )
        || matches!(
            param.as_str(),
            "_" | "over" | "on" | "end" | "self" | "arguments"
        )
    {
        return Err("E_NAMED_STAGE_NAME".into());
    }
    if !p.eat(":") {
        p.need("->")?;
    }
    p.need("int")?;
    p.need("{")?;
    if !p.eat("return") {
        p.need("^")?;
    }
    let body_start = p.at;
    let mut nodes = 0;
    let result = if p.eat("match") {
        p.need(&param)?;
        p.need("over")?;
        let mut arms = Vec::new();
        let mut keys = std::collections::HashSet::new();
        let mut otherwise = None;
        while !p.eat("end") {
            if arms.len() >= 16 || otherwise.is_some() {
                return Err("E_NAMED_STAGE_MATCH".into());
            }
            p.need("on")?;
            let key = if p.eat("_") {
                None
            } else {
                let minus = p.eat("-");
                let spelling = if minus {
                    format!("-{}", p.peek())
                } else {
                    p.peek().to_owned()
                };
                let value = spelling
                    .parse::<i64>()
                    .map_err(|_| "E_NAMED_STAGE_PATTERN")?;
                p.at += 1;
                if !keys.insert(value) {
                    return Err("E_NAMED_STAGE_DUP_PATTERN".into());
                }
                Some(value)
            };
            p.need("->")?;
            let mut value = p.expr(0, 0, None)?;
            close_named(&mut value, &param, &own, 0, &mut nodes)?;
            if let Some(key) = key {
                arms.push((key, value));
            } else {
                otherwise = Some(value);
            }
            if !p.eat(",") && p.peek() != "end" {
                return Err("E_NAMED_STAGE_MATCH".into());
            }
        }
        let mut result = otherwise.ok_or("E_NAMED_STAGE_NONEXHAUSTIVE")?;
        for (key, body) in arms.into_iter().rev() {
            result = Raw::If(
                Box::new(Raw::Eq(
                    Box::new(Raw::Name(param.clone())),
                    Box::new(Raw::Literal(key)),
                )),
                Box::new(body),
                Box::new(result),
            );
        }
        result
    } else {
        let mut value = p.expr(0, 0, None)?;
        close_named(&mut value, &param, &own, 0, &mut nodes)?;
        value
    };
    // The general scalar expression parser may desugar pipelines into
    // calls. This profile admits only direct source self calls, not nested
    // pipelines, tuple patterns, or alternative callable forms.
    if p.tokens[body_start..p.at]
        .iter()
        .any(|t| matches!(t.as_str(), "|>" | "<|" | "|"))
    {
        return Err("E_NAMED_STAGE_NESTED_PIPE".into());
    }
    p.eat(";");
    p.need("}")?;
    p.eat(";");
    p.need("}")?;
    if p.peek() != "<eof>" {
        return Err("E_NAMED_STAGE_TRAILING".into());
    }
    Ok(Some(vec![
        Fn {
            public: true,
            name: "main".into(),
            params: vec![],
            param_types: vec![],
            return_type: ScalarType::Int,
            locals: vec![],
            result: Raw::Call(NAMED_STAGE.into(), vec![input]),
        },
        Fn {
            public: false,
            name: NAMED_STAGE.into(),
            params: vec![param],
            param_types: vec![ScalarType::Int],
            return_type: ScalarType::Int,
            locals: vec![],
            result,
        },
    ]))
}

fn compile_functions(functions: Vec<Fn>) -> Result<Program, String> {
    if functions.len() > 16 {
        return Err("E_PIPE_FUNCTION_LIMIT".into());
    }
    let mut names = HashMap::new();
    for f in functions {
        if f.return_type != ScalarType::Int || f.param_types.iter().any(|t| *t != ScalarType::Int) {
            return Err("E_PIPE_TYPE: typed callable requires linked native lowering".into());
        }
        if names.insert(f.name.clone(), f).is_some() {
            return Err("E_PIPE_DUP_FUNCTION".into());
        }
    }
    let main = names.get("main").ok_or("E_PIPE_ENTRY")?;
    if !main.params.is_empty() {
        return Err("E_PIPE_ENTRY".into());
    }
    // Also check dormant function bodies; reject errors before CLIF output.
    let mut sorted_names: Vec<_> = names.keys().cloned().collect();
    sorted_names.sort();
    for name in &sorted_names {
        let f = &names[name];
        let args = f.params.iter().map(|_| Expr::Literal(0)).collect();
        let mut lower = Lower {
            functions: &names,
            budget: MAX_EXPANSION,
            stack: Vec::new(),
        };
        lower.call(name, args, 0)?;
    }
    let mut lower = Lower {
        functions: &names,
        budget: MAX_EXPANSION,
        stack: Vec::new(),
    };
    let result = lower.call("main", Vec::new(), 0)?;
    validate_ast_depth(&result)?;
    Ok(Program {
        parameters: Vec::new(),
        locals: Vec::new(),
        result,
        trace_steps: Vec::new(),
    })
}

fn lex(text: &str) -> Result<Vec<String>, String> {
    lex_scalar(text, false)
}

/// Leading file-local module declarations reuse the linked scalar parser and
/// native function graph. No source rewriting, file lookup or fallback.
pub(crate) fn parse_cli_file_modules(source: &str) -> Result<Option<Vec<Fn>>, String> {
    validate_source_envelope(source)?;
    let tokens = match lex_scalar(source, true) {
        Ok(tokens) => tokens,
        Err(_) => return Ok(None),
    };
    let tokens = crate::module_names::normalize(tokens, [])?;
    let is_module = |at: usize| {
        tokens.get(at).is_some_and(|t| t == "define")
            && (tokens.get(at + 1).is_some_and(|t| t == "module")
                || (tokens.get(at + 1).is_some_and(|t| t == "pub")
                    && tokens.get(at + 2).is_some_and(|t| t == "module")))
    };
    if !is_module(0) {
        return Ok(None);
    }
    let mut at = 0;
    let mut aliases = HashSet::new();
    let mut exports = HashMap::new();
    let mut imported = Vec::new();
    let empty = ImportScope::default();
    while is_module(at) {
        let mut header = Parser::from_tokens(tokens[at..].to_vec(), LINKED_MAX_ARITY);
        header.need("define")?;
        header.eat("pub");
        header.need("module")?;
        let name = header.name()?;
        if matches!(name.as_str(), "main" | "Integer" | "String" | "end" | "as")
            || !aliases.insert(name.clone())
            || aliases.len() > 8
        {
            return Err("E_LINK_MODULE_NAME_OR_LIMIT".into());
        }
        header.need("as")?;
        at += header.at;
        let end = tokens[at..]
            .iter()
            .position(|t| t == "end")
            .map(|i| at + i)
            .ok_or("E_LINK_MODULE_END")?;
        let mut body = tokens[at..end].to_vec();
        body.push("<eof>".into());
        let prefix = format!("$file_module_{}", aliases.len() - 1);
        let mut parser = Parser::from_tokens(body, LINKED_MAX_ARITY);
        parser.link_scope = LinkScope::Module {
            prefix: &prefix,
            aliases: &empty.aliases,
            exports: &empty.exports,
            direct: &empty.direct,
        };
        let functions = parser.parse()?;
        if functions.is_empty() || requires_overflow_recovery(&functions) {
            return Err("E_LINK_FILE_MODULE_PROFILE".into());
        }
        let mut members = HashSet::new();
        for mut function in functions {
            if matches!(function.name.as_str(), "main" | "end" | "as")
                || !members.insert(function.name.clone())
            {
                return Err("E_LINK_MODULE_DUP_OR_RESERVED_MEMBER".into());
            }
            let symbol = format!("{prefix}.{}", function.name);
            if function.public {
                exports.insert(format!("{name}.{}", function.name), symbol.clone());
            }
            function.name = symbol;
            function.public = false;
            imported.push(function);
        }
        at = end + 1;
    }
    let mut parser = Parser::from_tokens(tokens[at..].to_vec(), LINKED_MAX_ARITY);
    parser.link_scope = LinkScope::Entry {
        aliases: &aliases,
        exports: &exports,
        direct: &empty.direct,
    };
    let mut root = parser.parse()?;
    if root.iter().filter(|f| f.name == "main" && f.public).count() != 1
        || requires_overflow_recovery(&root)
        || root.len() + imported.len() > LINKED_MAX_FUNCTIONS
    {
        return Err("E_LINK_FILE_MODULE_PROFILE".into());
    }
    root.extend(imported);
    Ok(Some(root))
}

include!("functional_pipelines_index.rs");
include!("functional_pipelines_core.rs");
