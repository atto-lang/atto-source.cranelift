// Shared checked per-function Cranelift IR construction.
use crate::backend::TEXT_RUNTIME_FAILURE;
use crate::functional_pipelines::{Fn as ScalarFn, NAMED_STAGE, OVERFLOW_REGION, Raw, ScalarType, ShiftOp};
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::instructions::BlockArg;
use cranelift_codegen::ir::{AbiParam, AtomicRmwOp, Block, FuncRef, InstBuilder, MemFlagsData, Value, types};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_module::{DataId, FuncId, Module};
use std::collections::HashMap;

const MAX_FUNCTIONS: usize = crate::functional_pipelines::LINKED_MAX_FUNCTIONS;
const MAX_CALL_DEPTH: usize = 16;
const MAX_EXPR_DEPTH: usize = 32;
const MAX_EXPR_NODES: usize = 4096;
const MAX_LOCALS: usize = crate::functional_pipelines::FUNCTION_LOCAL_LIMIT;
const NAMED_DEPTH: &str = "$named_depth";
const MAX_NAMED_EDGES: i64 = 1024;
/// Counters stop here (docs/TOOL_HOOKS_V1.md section 5).
const COVERAGE_MAX: i64 = u32::MAX as i64;

/// Adds one to counter `site` of the block at `base`.
pub(crate) fn count_hit(builder: &mut FunctionBuilder, base: Value, site: u32) {
    count_to(builder, base, site, COVERAGE_MAX);
}

/// As `count_hit`, for a counter that stops at `limit`.
pub(crate) fn count_to(builder: &mut FunctionBuilder, base: Value, site: u32, limit: i64) {
    let address = builder.ins().iadd_imm_s(base, i64::from(site) * 8);
    let flags = MemFlagsData::trusted();
    // Atomic, because a host may run the guest on several threads.
    // Adding 0 at the limit saturates without a branch.
    let count = builder.ins().atomic_load(types::I64, flags, address);
    let below = builder.ins().icmp_imm_u(IntCC::UnsignedLessThan, count, limit);
    let step = builder.ins().uextend(types::I64, below);
    builder.ins().atomic_rmw(types::I64, flags, AtomicRmwOp::Add, address, step);
}

#[derive(Clone, Copy)]
struct BoundValue {
    value: Value,
    ty: ScalarType,
}

struct Callee {
    reference: FuncRef,
    formals: Vec<String>,
    result: ScalarType,
}

#[derive(Default)]
struct TextLiterals {
    ids: HashMap<String, i64>,
    values: Vec<String>,
}

impl TextLiterals {
    fn handle(&mut self, value: &str) -> i64 {
        if let Some(handle) = self.ids.get(value) {
            return *handle;
        }
        self.values.push(value.into());
        let handle = self.values.len() as i64;
        self.ids.insert(value.into(), handle);
        handle
    }
}

struct TextImports {
    concat: FuncId,
    replace: FuncId,
}

struct TextLowering<'a> {
    concat: FuncRef,
    replace: FuncRef,
    literals: &'a mut TextLiterals,
}

struct EmitBindings<'a> {
    calls: HashMap<String, Callee>,
    /// Address of the coverage counter block, only in coverage objects.
    counters: Option<Value>,
    text: Option<TextLowering<'a>>,
}

fn emit_type(
    expr: &Raw,
    scope: &HashMap<String, BoundValue>,
    refs: &EmitBindings<'_>,
) -> Result<ScalarType, String> {
    use ScalarType::{Bool, Int, Text};
    match expr {
        Raw::Text(_) | Raw::ReplaceLiteral(..) => Ok(Text),
        Raw::Typed(ty, _) => Ok(*ty),
        Raw::Cover(_, value) => emit_type(value, scope, refs),
        Raw::Name(name) => scope
            .get(name)
            .map(|binding| binding.ty)
            .ok_or_else(|| "E_LINK_UNBOUND_IDENTIFIER".into()),
        Raw::Call(name, _) => Ok(refs.calls.get(name).map_or(Bool, |callee| callee.result)),
        Raw::If(_, value, _) | Raw::Add(value, _) => emit_type(value, scope, refs),
        Raw::Bool(_)
        | Raw::Not(_)
        | Raw::Eq(..)
        | Raw::Ne(..)
        | Raw::Lt(..)
        | Raw::Le(..)
        | Raw::Gt(..)
        | Raw::Ge(..)
        | Raw::And(..)
        | Raw::Or(..)
        | Raw::Xor(..) => Ok(Bool),
        _ => Ok(Int),
    }
}

// Only the linked typed scalar profile supports these reductions. Ordinary
// linked declarations take precedence; no array or untyped truthiness lowering.
fn named_reduction(name: &str, args: &[Raw]) -> Result<Option<Raw>, String> {
    if !matches!(name, "And" | "Or" | "Xor") {
        return Ok(None);
    }
    if !(2..=4).contains(&args.len()) {
        return Err("E_LINK_BOOLEAN_ARITY".into());
    }
    let mut operands = args.iter().cloned();
    let mut result = operands.next().expect("checked operand minimum");
    for rhs in operands {
        let lhs = Box::new(result);
        let rhs = Box::new(rhs);
        result = match name {
            "And" => Raw::And(lhs, rhs),
            "Or" => Raw::Or(lhs, rhs),
            "Xor" => Raw::Xor(lhs, rhs),
            _ => unreachable!(),
        };
    }
    Ok(Some(result))
}

// Shared checker/emitter slot plan. Keep operands in lexical order.
fn bind_actuals<'a>(args: &'a [Raw], formals: &[String]) -> Result<Vec<(&'a Raw, usize)>, String> {
    if args.len() != formals.len() || args.len() > 16 {
        return Err("E_LINK_CALL_ARITY_OR_ENTRY".into());
    }
    let mut occupied = vec![false; formals.len()];
    let mut named = false;
    let mut positional = 0;
    let mut plan = Vec::with_capacity(args.len());
    for arg in args {
        let (value, slot) = match arg {
            Raw::NamedActual(label, value) => {
                named = true;
                let slot = formals
                    .iter()
                    .position(|f| f == label)
                    .ok_or("E_LINK_NAMED_UNKNOWN")?;
                (value.as_ref(), slot)
            }
            value => {
                if named {
                    return Err("E_LINK_NAMED_ORDER".into());
                }
                let slot = positional;
                positional += 1;
                (value, slot)
            }
        };
        if occupied[slot] {
            return Err("E_LINK_NAMED_DUP".into());
        }
        occupied[slot] = true;
        plan.push((value, slot));
    }
    Ok(plan)
}

#[derive(Default)]
struct InspectionBudget {
    nodes: usize,
    uses_text: bool,
}

fn inspect_expression(
    expr: &Raw,
    scope: &HashMap<String, ScalarType>,
    functions: &HashMap<String, usize>,
    program: &[ScalarFn],
    dependencies: &mut Vec<String>,
    budget: &mut InspectionBudget,
    depth: usize,
) -> Result<ScalarType, String> {
    // A probe has the type of its value and spends no expression budget.
    if let Raw::Cover(_, inner) = expr {
        return inspect_expression(inner, scope, functions, program, dependencies, budget, depth);
    }
    if depth > MAX_EXPR_DEPTH {
        return Err("E_LINK_EXPR_DEPTH".into());
    }
    budget.nodes += 1;
    if budget.nodes > MAX_EXPR_NODES {
        return Err("E_LINK_EXPR_BUDGET".into());
    }
    use ScalarType::{Bool, Int, Text};
    budget.uses_text |= matches!(
        expr,
        Raw::Text(_) | Raw::Typed(ScalarType::Text, _) | Raw::ReplaceLiteral(..)
    );
    let mut child = |e: &Raw| {
        inspect_expression(
            e,
            scope,
            functions,
            program,
            dependencies,
            budget,
            depth + 1,
        )
    };
    match expr {
        Raw::Cover(_, _) => unreachable!("handled above"),
        Raw::NamedActual(_, _) => Err("E_LINK_NAMED_CONTEXT".into()),
        Raw::Tuple(_) => Err("E_LINK_UNSUPPORTED_TUPLE_VALUE".into()),
        Raw::TuplePattern(values, bindings, body) => {
            if values.len() != bindings.len() || values.len() > 8 {
                return Err("E_LINK_PATTERN_ARITY".into());
            }
            // All root elements are typed in the outer scope, including discards.
            for value in values {
                if child(value)? != Int {
                    return Err("E_LINK_PATTERN_ELEMENT_TYPE".into());
                }
            }
            let mut nested = scope.clone();
            let mut names = std::collections::HashSet::new();
            for name in bindings.iter().flatten() {
                if matches!(name.as_str(), "_" | "self" | "arguments") || !names.insert(name) {
                    return Err("E_LINK_PATTERN_DUP_BINDING".into());
                }
                nested.insert(name.clone(), Int);
            }
            let ty = inspect_expression(
                body,
                &nested,
                functions,
                program,
                dependencies,
                budget,
                depth + 1,
            )?;
            if ty != Int {
                return Err("E_LINK_PATTERN_RESULT_TYPE".into());
            }
            Ok(Int)
        }
        Raw::Literal(_) => Ok(Int),
        Raw::Bool(_) => Ok(Bool),
        Raw::Text(_) => Ok(Text),
        Raw::Typed(expected, operand) => {
            if child(operand)? != *expected {
                return Err("E_LINK_BINDING_TYPE".into());
            }
            Ok(*expected)
        }
        Raw::ReplaceLiteral(text, needle, replacement) => {
            if child(text)? != Text || child(needle)? != Text || child(replacement)? != Text {
                return Err("E_LINK_TEXT_OPERANDS".into());
            }
            Ok(Text)
        }
        Raw::Name(name) => scope
            .get(name)
            .copied()
            .ok_or_else(|| "E_LINK_UNBOUND_IDENTIFIER".into()),
        Raw::Add(a, b) => match (child(a)?, child(b)?) {
            (Int, Int) => Ok(Int),
            (Text, Text) => Ok(Text),
            _ => Err("E_LINK_INTEGER_OPERANDS".into()),
        },
        Raw::Sub(a, b)
        | Raw::Mul(a, b)
        | Raw::Div(a, b)
        | Raw::BitAnd(a, b)
        | Raw::Shift(_, a, b) => {
            if child(a)? != Int || child(b)? != Int {
                return Err("E_LINK_INTEGER_OPERANDS".into());
            }
            Ok(Int)
        }
        Raw::Lt(a, b) | Raw::Le(a, b) | Raw::Gt(a, b) | Raw::Ge(a, b) => {
            if child(a)? != Int || child(b)? != Int {
                return Err("E_LINK_INTEGER_OPERANDS".into());
            }
            Ok(Bool)
        }
        Raw::Eq(a, b) | Raw::Ne(a, b) => {
            let lhs = child(a)?;
            let rhs = child(b)?;
            if lhs != rhs {
                return Err("E_LINK_EQUALITY_TYPES".into());
            }
            Ok(Bool)
        }
        Raw::And(a, b) | Raw::Or(a, b) | Raw::Xor(a, b) => {
            if child(a)? != Bool || child(b)? != Bool {
                return Err("E_LINK_BOOLEAN_OPERANDS".into());
            }
            Ok(Bool)
        }
        Raw::Not(a) => {
            if child(a)? != Bool {
                return Err("E_LINK_BOOLEAN_OPERANDS".into());
            }
            Ok(Bool)
        }
        Raw::If(condition, yes, no) => {
            if child(condition)? != Bool {
                return Err("E_LINK_BOOLEAN_CONDITION".into());
            }
            let y = child(yes)?;
            let n = child(no)?;
            if y != n {
                return Err("E_LINK_BRANCH_TYPES".into());
            }
            Ok(y)
        }
        Raw::Call(target, args) => {
            if target == OVERFLOW_REGION {
                if depth != 0 || !matches!(args.as_slice(), [_, Raw::Literal(_)]) {
                    return Err("E_LINK_OVERFLOW_REGION_SHAPE".into());
                }
                if child(&args[0])? != Int {
                    return Err("E_LINK_OVERFLOW_REGION_TYPE".into());
                }
                return Ok(Int);
            }
            // Match the reserved integer intrinsic lowering exactly. Check
            // operands in source order and keep ordinary expression budgets.
            if matches!(target.as_str(), "Integer.rem" | "Integer.mod" | "Integer.bit_xor") {
                if scope.contains_key(target) || functions.contains_key(target) {
                    return Err("E_INTEGER_INTRINSIC_SHADOW".into());
                }
                if args.len() != 2 {
                    return Err("E_INTEGER_INTRINSIC_ARITY".into());
                }
                for arg in args {
                    if child(arg)? != Int {
                        return Err("E_LINK_INTEGER_OPERANDS".into());
                    }
                }
                return Ok(Int);
            }
            // Non-callable lexical names must not fall through to an ordinary
            // declaration or the intrinsic solely because the spelling matches.
            if matches!(target.as_str(), "And" | "Or" | "Xor") && scope.contains_key(target) {
                return Err("E_LINK_BOOLEAN_SHADOW".into());
            }
            if args.iter().any(|a| matches!(a, Raw::NamedActual(_, _)))
                && (!functions.contains_key(target) || scope.contains_key(target))
            {
                return Err("E_LINK_NAMED_TARGET".into());
            }
            if !functions.contains_key(target)
                && let Some(expanded) = named_reduction(target, args)?
            {
                // Validate the expanded typed tree, including skipped operands,
                // under the existing depth, node and call-graph budgets.
                return inspect_expression(
                    &expanded,
                    scope,
                    functions,
                    program,
                    dependencies,
                    budget,
                    depth,
                );
            }
            let index = functions.get(target).ok_or("E_LINK_UNBOUND_CALLEE")?;
            let callee = &program[*index];
            if target == "main" || args.len() != callee.params.len() {
                return Err("E_LINK_CALL_ARITY_OR_ENTRY".into());
            }
            for (arg, slot) in bind_actuals(args, &callee.params)? {
                if child(arg)? != callee.param_types[slot] {
                    return Err("E_LINK_ARGUMENT_TYPE".into());
                }
            }
            dependencies.push(target.clone());
            Ok(callee.return_type)
        }
    }
}

fn cycle_visit(
    index: usize,
    names: &HashMap<String, usize>,
    edges: &[Vec<String>],
    states: &mut [u8],
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_CALL_DEPTH {
        return Err("E_LINK_CALL_DEPTH".into());
    }
    if states[index] == 1 {
        return Err("E_LINK_CALL_CYCLE".into());
    }
    if states[index] == 2 {
        return Ok(());
    }
    states[index] = 1;
    for target in &edges[index] {
        let other = names[target];
        cycle_visit(other, names, edges, states, depth + 1)?;
    }
    states[index] = 2;
    Ok(())
}

// Recheck the hidden graph independently of the source parser. This exception
// to ordinary cycle denial is available only for one exact closed unary
// graph, never for user-named recursive functions or imported cycles.
fn validate_named_graph(program: &[ScalarFn]) -> Result<bool, String> {
    if !program.iter().any(|f| f.name == NAMED_STAGE) {
        return Ok(false);
    }
    if program.len() != 2 {
        return Err("E_NAMED_STAGE_GRAPH".into());
    }
    let main = &program[0];
    let helper = &program[1];
    if main.name != "main"
        || !main.public
        || helper.name != NAMED_STAGE
        || helper.public
        || !main.params.is_empty()
        || !main.param_types.is_empty()
        || !main.locals.is_empty()
        || !helper.locals.is_empty()
        || helper.params.len() != 1
        || helper.param_types.as_slice() != [ScalarType::Int]
        || main.return_type != ScalarType::Int
        || helper.return_type != ScalarType::Int
        || helper.params[0].starts_with('$')
        || !matches!(&main.result,Raw::Call(n,args) if n==NAMED_STAGE && matches!(args.as_slice(),[Raw::Literal(_)]))
    {
        return Err("E_NAMED_STAGE_GRAPH".into());
    }
    fn closed(e: &Raw, param: &str, depth: usize, nodes: &mut usize, match_allowed: bool) -> bool {
        *nodes += 1;
        if depth > MAX_EXPR_DEPTH || *nodes > 256 {
            return false;
        }
        match e {
            Raw::Literal(_) => true,
            Raw::Name(n) => n == param,
            Raw::Add(a, b) | Raw::Sub(a, b) | Raw::Mul(a, b) => {
                closed(a, param, depth + 1, nodes, false)
                    && closed(b, param, depth + 1, nodes, false)
            }
            Raw::Call(n, args) => {
                n == NAMED_STAGE
                    && args.len() == 1
                    && closed(&args[0], param, depth + 1, nodes, false)
            }
            Raw::If(c, y, n) if match_allowed => {
                matches!(c.as_ref(),Raw::Eq(a,b) if matches!(a.as_ref(),Raw::Name(s) if s==param)&&matches!(b.as_ref(),Raw::Literal(_)))
                    && closed(y, param, depth + 1, nodes, false)
                    && closed(n, param, depth + 1, nodes, true)
            }
            _ => false,
        }
    }
    if !closed(&helper.result, &helper.params[0], 0, &mut 0, true) {
        return Err("E_NAMED_STAGE_GRAPH".into());
    }
    Ok(true)
}


// Keep the typed dependency inventory from the same validation pass.
pub(crate) fn validate_direct_calls(program: &[ScalarFn]) -> Result<Vec<Vec<String>>, String> {
    validate_linked_graph(program, false, crate::functional_pipelines::LINKED_MAX_ARITY)
        .map(|(edges, _)| edges)
}

fn validate_linked_graph(
    program: &[ScalarFn],
    object_entry: bool,
    cap: usize,
) -> Result<(Vec<Vec<String>>, bool), String> {
    if cap > 16 {
        return Err("E_LINK_FUNCTION_ARITY_OR_LOCAL_BUDGET".into());
    }
    if program.is_empty() || program.len() > MAX_FUNCTIONS {
        return Err("E_LINK_FUNCTION_BUDGET".into());
    }
    let named = validate_named_graph(program)?;
    let mut names = HashMap::new();
    for (i, func) in program.iter().enumerate() {
        if names.insert(func.name.clone(), i).is_some() {
            return Err("E_LINK_DUP_FUNCTION".into());
        }
        if func.params.len() != func.param_types.len()
            || func.params.len() > cap
            || func.locals.len() > MAX_LOCALS
        {
            return Err("E_LINK_FUNCTION_ARITY_OR_LOCAL_BUDGET".into());
        }
    }
    let main = names.get("main").ok_or("E_LINK_MAIN_REQUIRED")?;
    if program[*main].return_type != ScalarType::Int {
        return Err("E_LINK_MAIN_TYPE".into());
    }
    let entry = &program[*main];
    if !entry.params.is_empty()
        && (!object_entry || entry.params.len() > 4 || entry.param_types.iter().any(|t| *t != ScalarType::Int))
    {
        return Err("E_LINK_MAIN_ARITY".into());
    }
    let mut edges = Vec::with_capacity(program.len());
    let mut budget = InspectionBudget::default();
    for func in program {
        budget.uses_text |=
            func.return_type == ScalarType::Text || func.param_types.contains(&ScalarType::Text);
        let mut scope = HashMap::new();
        for (param, ty) in func.params.iter().zip(&func.param_types) {
            if scope.insert(param.clone(), *ty).is_some() {
                return Err("E_LINK_DUP_PARAMETER".into());
            }
        }
        let mut dependencies = Vec::new();
        for (name, init) in &func.locals {
            if matches!(init, Raw::Call(name, _) if name == OVERFLOW_REGION) {
                return Err("E_LINK_OVERFLOW_REGION_SCOPE".into());
            }
            let ty = inspect_expression(
                init,
                &scope,
                &names,
                program,
                &mut dependencies,
                &mut budget,
                0,
            )?;
            if scope.insert(name.clone(), ty).is_some() {
                return Err("E_LINK_DUP_LOCAL".into());
            }
        }
        let actual = inspect_expression(
            &func.result,
            &scope,
            &names,
            program,
            &mut dependencies,
            &mut budget,
            0,
        )?;
        if actual != func.return_type {
            return Err("E_LINK_RETURN_TYPE".into());
        }
        if named && func.name == NAMED_STAGE {
            dependencies.retain(|n| n != NAMED_STAGE);
        }
        edges.push(dependencies);
    }
    let mut states = vec![0; program.len()];
    for i in 0..program.len() {
        cycle_visit(i, &names, &edges, &mut states, 0)?;
    }
    Ok((edges, budget.uses_text))
}

fn fail_on_overflow(builder: &mut FunctionBuilder, overflow: Value, failure: Block) {
    let status = builder.ins().iconst(types::I32, 1);
    let continuation = builder.create_block();
    builder.ins().brif(
        overflow,
        failure,
        &[BlockArg::Value(status)],
        continuation,
        &[],
    );
    builder.switch_to_block(continuation);
    builder.seal_block(continuation);
}

fn emit_text_call(
    builder: &mut FunctionBuilder,
    func: FuncRef,
    args: &[Value],
    failure: Block,
) -> Value {
    let call = builder.ins().call(func, args);
    let result = builder.inst_results(call)[0];
    let invalid = builder.ins().icmp_imm_s(IntCC::Equal, result, 0);
    let status = builder
        .ins()
        .iconst(types::I32, i64::from(TEXT_RUNTIME_FAILURE));
    let continuation = builder.create_block();
    builder.ins().brif(
        invalid,
        failure,
        &[BlockArg::Value(status)],
        continuation,
        &[],
    );
    builder.switch_to_block(continuation);
    builder.seal_block(continuation);
    result
}

fn emit_expr(
    expr: &Raw,
    builder: &mut FunctionBuilder,
    scope: &HashMap<String, BoundValue>,
    refs: &mut EmitBindings<'_>,
    failure: Block,
    depth: usize,
) -> Result<Value, String> {
    if depth > MAX_EXPR_DEPTH {
        return Err("E_LINK_EXPR_DEPTH".into());
    }
    match expr {
        Raw::Cover(site, inner) => {
            // Only coverage objects have counters. Any other lane fails here
            // instead of dropping the probe.
            let base = refs.counters.ok_or("E_COVERAGE_UNSUPPORTED")?;
            count_hit(builder, base, *site);
            emit_expr(inner, builder, scope, refs, failure, depth)
        }
        Raw::NamedActual(_, _) => Err("E_LINK_NAMED_CONTEXT".into()),
        Raw::Tuple(_) => Err("E_LINK_UNSUPPORTED_TUPLE_VALUE".into()),
        Raw::TuplePattern(values, bindings, body) => {
            // Evaluate each input once, in source order, before binding any
            // names. Checked overflow/call failures branch out before body.
            let mut slots = Vec::with_capacity(values.len());
            for value in values {
                slots.push(emit_expr(value, builder, scope, refs, failure, depth + 1)?);
            }
            let mut nested = scope.clone();
            for (name, slot) in bindings.iter().zip(slots) {
                if let Some(name) = name {
                    nested.insert(
                        name.clone(),
                        BoundValue {
                            value: slot,
                            ty: ScalarType::Int,
                        },
                    );
                }
            }
            emit_expr(body, builder, &nested, refs, failure, depth + 1)
        }
        Raw::Literal(value) => Ok(builder.ins().iconst(types::I64, *value)),
        Raw::Text(value) => {
            let text = refs.text.as_mut().ok_or("E_LINK_TEXT_HOST_REQUIRED")?;
            Ok(builder
                .ins()
                .iconst(types::I64, text.literals.handle(value)))
        }
        Raw::Typed(_, value) => emit_expr(value, builder, scope, refs, failure, depth + 1),
        Raw::ReplaceLiteral(source, needle, replacement) => {
            let reference = refs
                .text
                .as_ref()
                .ok_or("E_LINK_TEXT_HOST_REQUIRED")?
                .replace;
            let source = emit_expr(source, builder, scope, refs, failure, depth + 1)?;
            let needle = emit_expr(needle, builder, scope, refs, failure, depth + 1)?;
            let replacement = emit_expr(replacement, builder, scope, refs, failure, depth + 1)?;
            Ok(emit_text_call(
                builder,
                reference,
                &[source, needle, replacement],
                failure,
            ))
        }
        // Boolean values have a canonical internal 0/1 representation in
        // the existing private i64 helper ABI, after full nominal typing.
        Raw::Bool(value) => Ok(builder.ins().iconst(types::I64, i64::from(*value))),
        Raw::Not(inner) => {
            let v = emit_expr(inner, builder, scope, refs, failure, depth + 1)?;
            let flag = builder.ins().icmp_imm_s(IntCC::Equal, v, 0);
            Ok(builder.ins().uextend(types::I64, flag))
        }
        Raw::Shift(op, a, b) => {
            let lhs = emit_expr(a, builder, scope, refs, failure, depth + 1)?;
            let rhs = emit_expr(b, builder, scope, refs, failure, depth + 1)?;
            // Reject negative and oversized counts before any masked shift.
            let invalid = builder.ins().icmp_imm_s(IntCC::UnsignedGreaterThanOrEqual, rhs, 64);
            let status = builder.ins().iconst(types::I32, 9);
            let valid = builder.create_block();
            builder.ins().brif(invalid, failure, &[BlockArg::Value(status)], valid, &[]);
            builder.switch_to_block(valid);
            builder.seal_block(valid);
            Ok(match op {
                ShiftOp::Left => builder.ins().ishl(lhs, rhs),
                ShiftOp::LogicalRight => builder.ins().ushr(lhs, rhs),
                ShiftOp::ArithmeticRight => builder.ins().sshr(lhs, rhs),
            })
        }
        Raw::BitAnd(a, b) => {
            let lhs = emit_expr(a, builder, scope, refs, failure, depth + 1)?;
            let rhs = emit_expr(b, builder, scope, refs, failure, depth + 1)?;
            Ok(builder.ins().band(lhs, rhs))
        }
        Raw::Lt(a, b) | Raw::Le(a, b) | Raw::Gt(a, b) | Raw::Ge(a, b) => {
            let lhs = emit_expr(a, builder, scope, refs, failure, depth + 1)?;
            let rhs = emit_expr(b, builder, scope, refs, failure, depth + 1)?;
            let cc = match expr {
                Raw::Lt(_, _) => IntCC::SignedLessThan,
                Raw::Le(_, _) => IntCC::SignedLessThanOrEqual,
                Raw::Gt(_, _) => IntCC::SignedGreaterThan,
                Raw::Ge(_, _) => IntCC::SignedGreaterThanOrEqual,
                _ => unreachable!(),
            };
            let flag = builder.ins().icmp(cc, lhs, rhs);
            Ok(builder.ins().uextend(types::I64, flag))
        }
        Raw::Eq(a, b) | Raw::Ne(a, b) | Raw::Xor(a, b) => {
            let lhs = emit_expr(a, builder, scope, refs, failure, depth + 1)?;
            let rhs = emit_expr(b, builder, scope, refs, failure, depth + 1)?;
            let cc = if matches!(expr, Raw::Eq(_, _)) {
                IntCC::Equal
            } else {
                IntCC::NotEqual
            };
            let flag = builder.ins().icmp(cc, lhs, rhs);
            Ok(builder.ins().uextend(types::I64, flag))
        }
        Raw::And(a, b) | Raw::Or(a, b) => {
            let lhs = emit_expr(a, builder, scope, refs, failure, depth + 1)?;
            let flag = builder.ins().icmp_imm_s(IntCC::NotEqual, lhs, 0);
            let rhs_block = builder.create_block();
            let merge = builder.create_block();
            builder.append_block_param(merge, types::I64);
            if matches!(expr, Raw::And(_, _)) {
                builder
                    .ins()
                    .brif(flag, rhs_block, &[], merge, &[BlockArg::Value(lhs)]);
            } else {
                builder
                    .ins()
                    .brif(flag, merge, &[BlockArg::Value(lhs)], rhs_block, &[]);
            }
            builder.switch_to_block(rhs_block);
            builder.seal_block(rhs_block);
            let rhs = emit_expr(b, builder, scope, refs, failure, depth + 1)?;
            builder.ins().jump(merge, &[BlockArg::Value(rhs)]);
            builder.switch_to_block(merge);
            builder.seal_block(merge);
            Ok(builder.block_params(merge)[0])
        }
        Raw::If(condition, yes, no) => {
            let value = emit_expr(condition, builder, scope, refs, failure, depth + 1)?;
            let flag = builder.ins().icmp_imm_s(IntCC::NotEqual, value, 0);
            let yes_block = builder.create_block();
            let no_block = builder.create_block();
            let merge = builder.create_block();
            builder.append_block_param(merge, types::I64);
            builder.ins().brif(flag, yes_block, &[], no_block, &[]);
            builder.switch_to_block(yes_block);
            builder.seal_block(yes_block);
            let y = emit_expr(yes, builder, scope, refs, failure, depth + 1)?;
            builder.ins().jump(merge, &[BlockArg::Value(y)]);
            builder.switch_to_block(no_block);
            builder.seal_block(no_block);
            let n = emit_expr(no, builder, scope, refs, failure, depth + 1)?;
            builder.ins().jump(merge, &[BlockArg::Value(n)]);
            builder.switch_to_block(merge);
            builder.seal_block(merge);
            Ok(builder.block_params(merge)[0])
        }
        Raw::Name(name) => scope
            .get(name)
            .map(|binding| binding.value)
            .ok_or_else(|| "E_LINK_UNBOUND_IDENTIFIER".into()),
        Raw::Div(a, b) => {
            // Evaluate operands once in source order; exclude both trapping cases.
            let lhs = emit_expr(a, builder, scope, refs, failure, depth + 1)?;
            let rhs = emit_expr(b, builder, scope, refs, failure, depth + 1)?;
            let zero = builder.ins().icmp_imm_s(IntCC::Equal, rhs, 0);
            let status = builder.ins().iconst(types::I32, 2);
            let nonzero = builder.create_block();
            builder
                .ins()
                .brif(zero, failure, &[BlockArg::Value(status)], nonzero, &[]);
            builder.switch_to_block(nonzero);
            builder.seal_block(nonzero);
            let minimum = builder.ins().icmp_imm_s(IntCC::Equal, lhs, i64::MIN);
            let minus_one = builder.ins().icmp_imm_s(IntCC::Equal, rhs, -1);
            let overflow = builder.ins().band(minimum, minus_one);
            fail_on_overflow(builder, overflow, failure);
            Ok(builder.ins().sdiv(lhs, rhs))
        }
        Raw::Add(a, b) | Raw::Sub(a, b) | Raw::Mul(a, b) => {
            let lhs = emit_expr(a, builder, scope, refs, failure, depth + 1)?;
            let rhs = emit_expr(b, builder, scope, refs, failure, depth + 1)?;
            if matches!(expr, Raw::Add(..)) && emit_type(a, scope, refs)? == ScalarType::Text {
                let reference = refs
                    .text
                    .as_ref()
                    .ok_or("E_LINK_TEXT_HOST_REQUIRED")?
                    .concat;
                return Ok(emit_text_call(builder, reference, &[lhs, rhs], failure));
            }
            let (value, overflow) = match expr {
                Raw::Add(_, _) => builder.ins().sadd_overflow(lhs, rhs),
                Raw::Sub(_, _) => builder.ins().ssub_overflow(lhs, rhs),
                Raw::Mul(_, _) => builder.ins().smul_overflow(lhs, rhs),
                _ => unreachable!(),
            };
            fail_on_overflow(builder, overflow, failure);
            Ok(value)
        }
        Raw::Call(name, arguments) => {
            if name == OVERFLOW_REGION {
                let [protected, Raw::Literal(fallback)] = arguments.as_slice() else {
                    return Err("E_LINK_OVERFLOW_REGION_SHAPE".into());
                };
                if depth != 0 { return Err("E_LINK_OVERFLOW_REGION_SCOPE".into()); }
                let local_failure = builder.create_block();
                builder.append_block_param(local_failure, types::I32);
                let recovered = builder.create_block();
                let merge = builder.create_block();
                builder.append_block_param(merge, types::I64);
                let result = emit_expr(protected, builder, scope, refs, local_failure, depth + 1)?;
                builder.ins().jump(merge, &[BlockArg::Value(result)]);
                builder.switch_to_block(local_failure);
                builder.seal_block(local_failure);
                let status = builder.block_params(local_failure)[0];
                let overflow = builder.ins().icmp_imm_s(IntCC::Equal, status, 1);
                builder.ins().brif(overflow, recovered, &[], failure, &[BlockArg::Value(status)]);
                builder.switch_to_block(recovered);
                builder.seal_block(recovered);
                let value = builder.ins().iconst(types::I64, *fallback);
                builder.ins().jump(merge, &[BlockArg::Value(value)]);
                builder.switch_to_block(merge);
                builder.seal_block(merge);
                return Ok(builder.block_params(merge)[0]);
            }
            if name == "Integer.bit_xor" {
                if arguments.len() != 2 {
                    return Err("E_INTEGER_INTRINSIC_ARITY".into());
                }
                // Total on i64: no failure edge. Operands in source order.
                let lhs =
                    emit_expr(&arguments[0], builder, scope, refs, failure, depth + 1)?;
                let rhs =
                    emit_expr(&arguments[1], builder, scope, refs, failure, depth + 1)?;
                return Ok(builder.ins().bxor(lhs, rhs));
            }
            if matches!(name.as_str(), "Integer.rem" | "Integer.mod") {
                if arguments.len() != 2 {
                    return Err("E_INTEGER_INTRINSIC_ARITY".into());
                }
                let lhs =
                    emit_expr(&arguments[0], builder, scope, refs, failure, depth + 1)?;
                let rhs =
                    emit_expr(&arguments[1], builder, scope, refs, failure, depth + 1)?;
                let zero_divisor = builder.ins().icmp_imm_s(IntCC::Equal, rhs, 0);
                let status = builder.ins().iconst(types::I32, 2);
                let nonzero = builder.create_block();
                builder
                    .ins()
                    .brif(zero_divisor, failure, &[BlockArg::Value(status)], nonzero, &[]);
                builder.switch_to_block(nonzero);
                builder.seal_block(nonzero);
                let minimum = builder.ins().icmp_imm_s(IntCC::Equal, lhs, i64::MIN);
                let minus_one = builder.ins().icmp_imm_s(IntCC::Equal, rhs, -1);
                let overflow = builder.ins().band(minimum, minus_one);
                let zero_value = builder.ins().iconst(types::I64, 0);
                let safe = builder.create_block();
                let merge = builder.create_block();
                builder.append_block_param(merge, types::I64);
                builder
                    .ins()
                    .brif(overflow, merge, &[BlockArg::Value(zero_value)], safe, &[]);
                builder.switch_to_block(safe);
                builder.seal_block(safe);
                let remainder = builder.ins().srem(lhs, rhs);
                let value = if name == "Integer.rem" {
                    remainder
                } else {
                    let negative =
                        builder.ins().icmp_imm_s(IntCC::SignedLessThan, remainder, 0);
                    let rhs_positive =
                        builder.ins().icmp_imm_s(IntCC::SignedGreaterThan, rhs, 0);
                    let add_rhs = builder.ins().iadd(remainder, rhs);
                    let sub_rhs = builder.ins().isub(remainder, rhs);
                    let adjusted = builder.ins().select(rhs_positive, add_rhs, sub_rhs);
                    builder.ins().select(negative, adjusted, remainder)
                };
                builder.ins().jump(merge, &[BlockArg::Value(value)]);
                builder.switch_to_block(merge);
                builder.seal_block(merge);
                return Ok(builder.block_params(merge)[0]);
            }
            if matches!(name.as_str(), "And" | "Or" | "Xor") && scope.contains_key(name) {
                return Err("E_LINK_BOOLEAN_SHADOW".into());
            }
            if !refs.calls.contains_key(name)
                && let Some(expanded) = named_reduction(name, arguments)?
            {
                return emit_expr(&expanded, builder, scope, refs, failure, depth);
            }
            let callee = refs.calls.get(name).ok_or("E_LINK_UNBOUND_CALLEE")?;
            let func_ref = callee.reference;
            let plan = bind_actuals(arguments, &callee.formals)?;
            let mut slots = vec![None; arguments.len()];
            // Evaluate in lexical order; SSA values survive nested calls and
            // only the final call operand list is placed in formal order.
            for (argument, slot) in plan {
                slots[slot] = Some(emit_expr(
                    argument,
                    builder,
                    scope,
                    refs,
                    failure,
                    depth + 1,
                )?);
            }
            let mut values = slots
                .into_iter()
                .collect::<Option<Vec<_>>>()
                .ok_or("E_LINK_NAMED_INCOMPLETE")?;
            // The helper has an independent native function body, not an
            // expanded/inlined syntax tree. A parameter may be read repeatedly
            // without re-evaluating any argument.
            if name == NAMED_STAGE {
                // Arguments are evaluated first, exactly once. Only the
                // compiler-created helper can hold the private depth slot.
                let next =
                    if let Some(current) = scope.get(NAMED_DEPTH).map(|binding| binding.value) {
                        let limit = builder.ins().icmp_imm_s(
                            IntCC::UnsignedGreaterThanOrEqual,
                            current,
                            MAX_NAMED_EDGES,
                        );
                        let status = builder.ins().iconst(types::I32, 6);
                        let continuation = builder.create_block();
                        builder.ins().brif(
                            limit,
                            failure,
                            &[BlockArg::Value(status)],
                            continuation,
                            &[],
                        );
                        builder.switch_to_block(continuation);
                        builder.seal_block(continuation);
                        builder.ins().iadd_imm_s(current, 1)
                    } else {
                        builder.ins().iconst(types::I64, 0)
                    };
                values.push(next);
            }
            let invocation = builder.ins().call(func_ref, &values);
            let results = builder.inst_results(invocation);
            if results.len() != 2 {
                return Err("E_LINK_CALL_ABI".into());
            }
            let result = results[0];
            let status = results[1];
            let bad = builder.ins().icmp_imm_s(IntCC::NotEqual, status, 0);
            let continuation = builder.create_block();
            builder
                .ins()
                .brif(bad, failure, &[BlockArg::Value(status)], continuation, &[]);
            builder.switch_to_block(continuation);
            builder.seal_block(continuation);
            Ok(result)
        }
    }
}

fn signature(module: &impl Module, helper_params: Option<usize>) -> cranelift_codegen::ir::Signature {
    let mut signature = module.make_signature();
    if let Some(n) = helper_params {
        for _ in 0..n {
            signature.params.push(AbiParam::new(types::I64));
        }
        signature.returns.push(AbiParam::new(types::I64));
        signature.returns.push(AbiParam::new(types::I32));
    } else {
        // Exact preexisting stage-0 native entry ABI.
        for _ in 0..4 {
            signature.params.push(AbiParam::new(types::I64));
        }
        signature
            .params
            .push(AbiParam::new(module.target_config().pointer_type()));
        signature.returns.push(AbiParam::new(types::I32));
    }
    signature
}

fn prepare_function(
    module: &mut impl Module, program: &[ScalarFn], function: &ScalarFn,
    ids: &HashMap<String,FuncId>,
    signatures: &HashMap<String,cranelift_codegen::ir::Signature>,
    text: Option<(&TextImports, &mut TextLiterals)>,
) -> Result<cranelift_codegen::Context, String> {
    prepare_function_with_counters(module, program, function, ids, signatures, text, None)
}

fn prepare_function_with_counters(
    module: &mut impl Module, program: &[ScalarFn], function: &ScalarFn,
    ids: &HashMap<String,FuncId>,
    signatures: &HashMap<String,cranelift_codegen::ir::Signature>,
    text: Option<(&TextImports, &mut TextLiterals)>,
    counters: Option<DataId>,
) -> Result<cranelift_codegen::Context, String> {
    let is_entry = function.name == "main";
    let mut ctx = module.make_context();
    ctx.func.signature = signatures[&function.name].clone();
    // Imports are declared before any body is emitted, supporting
    // call-graph forward references and the separately validated named self edge.
    let mut refs = EmitBindings {
        calls: HashMap::new(),
        counters: None,
        text: text.map(|(imports, literals)| TextLowering {
            concat: module.declare_func_in_func(imports.concat, &mut ctx.func),
            replace: module.declare_func_in_func(imports.replace, &mut ctx.func),
            literals,
        }),
    };
    for target in program
        .iter()
        .filter(|f| f.name != "main" && ids.contains_key(&f.name))
    {
        let func_id = ids[&target.name];
        let func_ref = module.declare_func_in_func(func_id, &mut ctx.func);
        refs.calls.insert(
            target.name.clone(),
            Callee {
                reference: func_ref,
                formals: target.params.clone(),
                result: target.return_type,
            },
        );
    }

    let mut fbctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let start = b.create_block();
    let failed = b.create_block();
    b.append_block_params_for_function_params(start);
    b.append_block_param(failed, types::I32);
    b.switch_to_block(start);
    b.seal_block(start);
    let params = b.block_params(start).to_vec();
    let mut scope = HashMap::new();
    for (position, name) in function.params.iter().enumerate() {
        scope.insert(
            name.clone(),
            BoundValue {
                value: params[position],
                ty: function.param_types[position],
            },
        );
    }
    if let Some(data) = counters {
        let global = module.declare_data_in_func(data, b.func);
        refs.counters = Some(b.ins().symbol_value(module.target_config().pointer_type(), global));
    }
    if function.name == NAMED_STAGE {
        scope.insert(
            NAMED_DEPTH.into(),
            BoundValue {
                value: params[function.params.len()],
                ty: ScalarType::Int,
            },
        );
    }
    // Native parameters and val initializers are SSA values; every
    // initializer executes exactly once in the original lexical order.
    for (name, initializer) in &function.locals {
        let value = emit_expr(initializer, &mut b, &scope, &mut refs, failed, 0)?;
        let ty = emit_type(initializer, &scope, &refs)?;
        scope.insert(name.clone(), BoundValue { value, ty });
    }
    let value = emit_expr(&function.result, &mut b, &scope, &mut refs, failed, 0)?;
    let success = b.ins().iconst(types::I32, 0);
    if is_entry {
        b.ins().store(MemFlagsData::new(), value, params[4], 0);
        b.ins().return_(&[success]);
    } else {
        b.ins().return_(&[value, success]);
    }

        b.switch_to_block(failed);
        let status = b.block_params(failed)[0];
        if is_entry {
            b.ins().return_(&[status]);
        } else {
            let placeholder = b.ins().iconst(types::I64, 0);
            b.ins().return_(&[placeholder, status]);
        }
        b.seal_all_blocks();
        b.finalize(module.target_config());
        cranelift_codegen::verify_function(&ctx.func, module.isa())
            .map_err(|e| format!("E_LINK_CLIF_VERIFY {e}"))?;
    Ok(ctx)
}
