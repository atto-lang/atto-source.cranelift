//! Closed readonly native reference and scalar SSA profile.
//! Internal helper ABI returns value plus status; no failure can be
//! mistaken for a successful value or publish a partial root result.
use super::{Compiled, jit_module, validate_ir};
use crate::frontend::native_readonly::{Arg, Body, Expr, Kind, Op, Plan};
use cranelift_codegen::ir::{
    AbiParam, Block, FuncRef, InstBuilder, MemFlagsData, StackSlotData, StackSlotKind, Value,
    condcodes::IntCC, types,
};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_module::{FuncId, Linkage, Module, default_libcall_names};
use cranelift_object::{ObjectBuilder, ObjectModule};

/// Logical resource facts for the closed readonly lowering profile.
/// Not a machine-stack bound, allocation observation or qualification token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadonlyResourceReceipt {
    pub root_objects: usize,
    pub root_payload_bytes: usize,
    pub guest_call_depth: usize,
    pub heap_ops: usize,
}

fn expr_depth(e: &Expr, earlier: &[usize]) -> Result<usize, String> {
    match e {
        Expr::Literal(_) | Expr::Local(_) | Expr::Field(_, _) => Ok(0),
        Expr::Bin(_, left, right) => {
            Ok(expr_depth(left, earlier)?.max(expr_depth(right, earlier)?))
        }
        Expr::Call(i, args) => {
            let mut depth = *earlier
                .get(*i)
                .ok_or("E_NATIVE_READONLY: invalid call rank")?;
            // Arguments execute before the callee frame becomes live.
            for arg in args {
                if let Arg::Int(e) = arg {
                    depth = depth.max(expr_depth(e, earlier)?);
                }
            }
            Ok(depth)
        }
    }
}

fn body_rank(body: &Body, earlier: &[usize]) -> Result<usize, String> {
    let mut depth = expr_depth(&body.result, earlier)?;
    for init in &body.locals {
        depth = depth.max(expr_depth(init, earlier)?);
    }
    depth
        .checked_add(1)
        .ok_or_else(|| "E_NATIVE_READONLY: call rank overflow".into())
}

fn resource_receipt(plan: &Plan) -> Result<ReadonlyResourceReceipt, String> {
    let mut ranks = Vec::with_capacity(plan.helpers().len());
    for helper in plan.helpers() {
        ranks.push(body_rank(&helper.body, &ranks)?);
    }
    let root_payload_bytes = plan
        .fields()
        .len()
        .checked_mul(8)
        .ok_or("E_NATIVE_READONLY: payload overflow")?;
    Ok(ReadonlyResourceReceipt {
        root_objects: 1,
        root_payload_bytes,
        guest_call_depth: body_rank(plan.root(), &ranks)?,
        heap_ops: 0,
    })
}

fn require_ok(b: &mut FunctionBuilder<'_>, bad: Value, failure: Block) {
    let next = b.create_block();
    b.ins().brif(bad, failure, &[], next, &[]);
    b.switch_to_block(next);
}
fn expr(
    b: &mut FunctionBuilder<'_>,
    e: &Expr,
    values: &[Value],
    targets: &[FuncRef],
    failure: Block,
) -> Value {
    match e {
        Expr::Literal(n) => b.ins().iconst(types::I64, *n),
        Expr::Local(n) => values[*n],
        Expr::Field(n, offset) => b.ins().load(
            types::I64,
            MemFlagsData::new(),
            values[*n],
            (*offset * 8) as i32,
        ),
        Expr::Call(i, args) => {
            let mut actual = Vec::new();
            for arg in args {
                actual.push(match arg {
                    Arg::Ref(n) => values[*n],
                    Arg::Int(e) => expr(b, e, values, targets, failure),
                });
            }
            let call = b.ins().call(targets[*i], &actual);
            let value = b.inst_results(call)[0];
            let status = b.inst_results(call)[1];
            let bad = b.ins().icmp_imm_s(IntCC::NotEqual, status, 0);
            require_ok(b, bad, failure);
            value
        }
        Expr::Bin(op, left, right) => {
            let a = expr(b, left, values, targets, failure);
            let c = expr(b, right, values, targets, failure);
            let (value, bad) = match op {
                Op::Add => b.ins().sadd_overflow(a, c),
                Op::Sub => b.ins().ssub_overflow(a, c),
            };
            require_ok(b, bad, failure);
            value
        }
    }
}
fn body(
    b: &mut FunctionBuilder<'_>,
    body: &Body,
    mut values: Vec<Value>,
    targets: &[FuncRef],
    failure: Block,
) -> Value {
    for init in &body.locals {
        let value = expr(b, init, &values, targets, failure);
        values.push(value);
    }
    expr(b, &body.result, &values, targets, failure)
}
fn lower(
    plan: &Plan,
    module: &mut impl Module,
    linkage: Linkage,
) -> Result<(FuncId, String), String> {
    let ptr = module.target_config().pointer_type();
    let mut ids = Vec::new();
    let mut ir = String::new();
    for (i, helper) in plan.helpers().iter().enumerate() {
        let mut sig = module.make_signature();
        for kind in &helper.params {
            sig.params.push(AbiParam::new(match kind {
                Kind::Ref => ptr,
                Kind::Int => types::I64,
            }));
        }
        sig.returns.push(AbiParam::new(types::I64));
        sig.returns.push(AbiParam::new(types::I32));
        let id = module
            .declare_function(&format!("atto_ro_get_{i}"), Linkage::Local, &sig)
            .map_err(|e| e.to_string())?;
        let mut ctx = module.make_context();
        ctx.func.signature = sig;
        let targets: Vec<_> = ids
            .iter()
            .map(|id| module.declare_func_in_func(*id, &mut ctx.func))
            .collect();
        let mut fb = FunctionBuilderContext::new();
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut fb);
        let entry = b.create_block();
        let failure = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        let incoming = b.block_params(entry).to_vec();
        let value = body(&mut b, &helper.body, incoming, &targets, failure);
        let success = b.ins().iconst(types::I32, 0);
        b.ins().return_(&[value, success]);
        b.switch_to_block(failure);
        let zero = b.ins().iconst(types::I64, 0);
        let status = b.ins().iconst(types::I32, 1);
        b.ins().return_(&[zero, status]);
        b.seal_all_blocks();
        b.finalize(module.target_config());
        validate_ir(&ctx.func, module.isa())?;
        ir.push_str(&ctx.func.display().to_string());
        ir.push('\n');
        module
            .define_function(id, &mut ctx)
            .map_err(|e| e.to_string())?;
        ids.push(id);
    }
    // Stable scalar entry ABI; the root owns the only stack allocation.
    let mut sig = module.make_signature();
    for _ in 0..4 {
        sig.params.push(AbiParam::new(types::I64));
    }
    sig.params.push(AbiParam::new(ptr));
    sig.returns.push(AbiParam::new(types::I32));
    let id = module
        .declare_function("oreslang_scalar_entry", linkage, &sig)
        .map_err(|e| e.to_string())?;
    let mut ctx = module.make_context();
    ctx.func.signature = sig;
    let targets: Vec<_> = ids
        .iter()
        .map(|id| module.declare_func_in_func(*id, &mut ctx.func))
        .collect();
    let mut fb = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut fb);
    let entry = b.create_block();
    let failure = b.create_block();
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    let output = b.block_params(entry)[4];
    let object = b.create_sized_stack_slot(StackSlotData::new(
        StackSlotKind::ExplicitSlot,
        (plan.fields().len() * 8) as u32,
        3,
    ));
    for (i, v) in plan.fields().iter().enumerate() {
        let value = b.ins().iconst(types::I64, *v);
        b.ins().stack_store(ptr, value, object, (i * 8) as i32);
    }
    let owner = b.ins().stack_addr(ptr, object, 0);
    let value = body(&mut b, plan.root(), vec![owner], &targets, failure);
    b.ins().store(MemFlagsData::new(), value, output, 0);
    let success = b.ins().iconst(types::I32, 0);
    b.ins().return_(&[success]);
    b.switch_to_block(failure);
    let failed = b.ins().iconst(types::I32, 1);
    b.ins().return_(&[failed]);
    b.seal_all_blocks();
    b.finalize(module.target_config());
    validate_ir(&ctx.func, module.isa())?;
    ir.push_str(&ctx.func.display().to_string());
    module
        .define_function(id, &mut ctx)
        .map_err(|e| e.to_string())?;
    Ok((id, ir))
}
pub(crate) fn compile(plan: &Plan) -> Result<Compiled, String> {
    let mut module = jit_module()?;
    let (id, ir) = lower(plan, &mut module, Linkage::Local)?;
    module.finalize_definitions().map_err(|e| e.to_string())?;
    #[cfg(not(test))]
    let _ = ir;
    Ok(Compiled {
        module,
        id,
        arity: 0,
        #[cfg(test)]
        clif: ir,
    })
}
pub(crate) fn object_with_receipt(
    plan: &Plan,
) -> Result<(Vec<u8>, ReadonlyResourceReceipt), String> {
    let (bytes, receipt, _) = object_with_evidence(plan)?;
    Ok((bytes, receipt))
}

// One verified AOT emission supplies the object, typed receipt, and CLIF.
fn object_with_evidence(plan: &Plan) -> Result<(Vec<u8>, ReadonlyResourceReceipt, String), String> {
    let receipt = resource_receipt(plan)?;
    let mut flags = settings::builder();
    flags.set("is_pic", "true").map_err(|e| e.to_string())?;
    let isa = cranelift_native::builder()
        .map_err(|e| e.to_string())?
        .finish(settings::Flags::new(flags))
        .map_err(|e| e.to_string())?;
    let builder = ObjectBuilder::new(isa, "atto_readonly", default_libcall_names())
        .map_err(|e| e.to_string())?;
    let mut module = ObjectModule::new(builder);
    let (_, mut ir) = lower(plan, &mut module, Linkage::Export)?;
    let bytes = module.finish().emit().map_err(|e| e.to_string())?;
    ir.push_str(&format!("\n; ATTO_READONLY_RESOURCE_V1 root_objects={} root_payload_bytes={} guest_call_depth={} heap_ops={}\n",
        receipt.root_objects, receipt.root_payload_bytes, receipt.guest_call_depth, receipt.heap_ops));
    Ok((bytes, receipt, ir))
}
pub(crate) fn verified_ir(plan: &Plan) -> Result<String, String> {
    object_with_evidence(plan).map(|(_, _, ir)| ir)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::native_readonly::parse;
    const S: &str = "// atto-ownership: borrow-default-v1\ndefine class Parcel as pub let int padding = 99; pub let int value = 21; end\nfnc get(Parcel p): int { return p.value; }\nfnc forward(Parcel p): int { return get(p); }\npub fnc main(): int { let p = new Parcel(); return forward(p) + get(p); }";
    #[test]
    fn readonly_resource_receipt_tracks_reachable_calls_and_payload() {
        let (bytes, facts) = object_with_receipt(&parse(S).unwrap()).unwrap();
        assert!(!bytes.is_empty());
        assert_eq!(
            facts,
            ReadonlyResourceReceipt {
                root_objects: 1,
                root_payload_bytes: 16,
                guest_call_depth: 3,
                heap_ops: 0,
            }
        );
        let shallow = S.replace("forward(p) + get(p)", "get(p) + get(p)");
        let (_, facts) = object_with_receipt(&parse(&shallow).unwrap()).unwrap();
        assert_eq!(facts.guest_call_depth, 2);
        let wider = S.replace(
            "pub let int value",
            "pub let int other = 0; pub let int value",
        );
        let (_, facts) = object_with_receipt(&parse(&wider).unwrap()).unwrap();
        assert_eq!(facts.root_payload_bytes, 24);
        let nested = S
            .replace(
                "pub fnc main()",
                "fnc scalar(Parcel p, int n): int { return n; } pub fnc main()",
            )
            .replace("forward(p) + get(p)", "scalar(p, forward(p)) + get(p)");
        let (_, facts) = object_with_receipt(&parse(&nested).unwrap()).unwrap();
        assert_eq!(facts.guest_call_depth, 3);
    }

    #[test]
    fn readonly_resource_receipt_from_verified_aot_lowering() {
        let receipt = |source: &str| verified_ir(&parse(source).unwrap()).unwrap();
        assert!(receipt(S).contains("ATTO_READONLY_RESOURCE_V1 root_objects=1 root_payload_bytes=16 guest_call_depth=3 heap_ops=0"));
        let leaf = S.replace("forward(p) + get(p)", "get(p) + get(p)");
        assert!(receipt(&leaf).contains("ATTO_READONLY_RESOURCE_V1 root_objects=1 root_payload_bytes=16 guest_call_depth=2 heap_ops=0"));
        let wide = S.replace(
            "pub let int value = 21;",
            "pub let int value = 21; pub let int extra = 0;",
        );
        assert!(receipt(&wide).contains("ATTO_READONLY_RESOURCE_V1 root_objects=1 root_payload_bytes=24 guest_call_depth=3 heap_ops=0"));
        let nested = S
            .replace(
                "pub fnc main",
                "fnc combine(Parcel p, int x): int { return p.value + x; } pub fnc main",
            )
            .replace(
                "return forward(p) + get(p);",
                "return combine(p, forward(p));",
            );
        assert!(receipt(&nested).contains("ATTO_READONLY_RESOURCE_V1 root_objects=1 root_payload_bytes=16 guest_call_depth=3 heap_ops=0"));
        let (bytes, facts, ir) = object_with_evidence(&parse(S).unwrap()).unwrap();
        assert!(!bytes.is_empty());
        assert_eq!(facts.root_payload_bytes, 16);
        assert!(ir.contains("explicit_slot"));
    }
    #[test]
    fn readonly_rank_counts_local_and_nested_argument_without_double_counting() {
        let base = "// atto-ownership: borrow-default-v1\ndefine class Parcel as pub let int value = 42; end\nfnc leaf(Parcel p): int { return p.value; }\nfnc mid(Parcel p): int { return leaf(p); }\nfnc deep(Parcel p): int { return mid(p); }\nfnc identity(Parcel p, int n): int { return n; }\n";
        for body in [
            "return identity(p, deep(p));",
            "val int n = deep(p); return n;",
        ] {
            let source = format!("{base}pub fnc main(): int {{ let p = new Parcel(); {body} }}");
            let plan = parse(&source).unwrap();
            let (bytes, facts, ir) = object_with_evidence(&plan).unwrap();
            assert_eq!(facts.guest_call_depth, 4);
            assert_eq!(facts.root_payload_bytes, 8);
            assert_eq!(facts.root_objects, 1);
            assert_eq!(facts.heap_ops, 0);
            assert!(ir.contains("guest_call_depth=4"));
            assert_eq!(bytes, crate::backend::emit_readonly_plan(&plan).unwrap());
            assert_eq!(compile(&plan).unwrap().run(&[]).unwrap(), 42);
        }
    }

    #[test]
    fn readonly_class_native_jit_and_object() {
        let plan = parse(S).unwrap();
        let compiled = compile(&plan).unwrap();
        assert_eq!(compiled.run(&[]).unwrap(), 42);
        assert_eq!(compiled.clif.matches("explicit_slot").count(), 1);
        assert!(compiled.clif.contains("load.i64"));
        assert!(compiled.clif.contains("stack_addr"));
        assert!(
            !crate::backend::emit_readonly_plan(&plan)
                .unwrap()
                .is_empty()
        );
        let overflow = S.replace("value = 21", "value = 9223372036854775807");
        assert!(
            compile(&parse(&overflow).unwrap())
                .unwrap()
                .run(&[])
                .is_err()
        );
        assert_eq!(compiled.run(&[]).unwrap(), 42);
    }
    #[test]
    fn readonly_class_rejects_escape_and_unproved_shapes() {
        for bad in [
            S.replace("return get(p);", "return forward(p);"),
            S.replace("return get(p);", "return get(new Parcel());"),
            S.replace("return p.value;", "return p.missing;"),
            S.replace("return forward(p) + get(p);", "return forward(p) * get(p);"),
            S.replace("fnc get(Parcel p)", "fnc get(mut Parcel p)"),
            format!("{S} garbage"),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }
}

#[cfg(test)]
mod mixed_tests {
    use super::*;
    use crate::frontend::native_readonly::parse;
    const S: &str = "// atto-ownership: borrow-default-v1\ndefine class Parcel as pub let int padding = 99; pub let int value = 20; end\nfnc sum(Parcel a, int n, Parcel b): int { val int left = a.value + n; val int right = b.value; return left + right; }\nfnc forward(Parcel p, int n): int { val int result = sum(p, n, p); return result; }\npub fnc main(): int { let p = new Parcel(); val int n = 2; return forward(p, n); }";
    #[test]
    fn mixed_reference_and_scalar_jit() {
        let c = compile(&parse(S).unwrap()).unwrap();
        assert_eq!(c.run(&[]).unwrap(), 42);
        assert_eq!(c.clif.matches("explicit_slot").count(), 1);
        assert!(c.clif.contains("load.i64"));
        assert!(
            !crate::backend::emit_readonly_plan(&parse(S).unwrap())
                .unwrap()
                .is_empty()
        );
        let over = S.replace("value = 20", "value = 9223372036854775807");
        assert!(compile(&parse(&over).unwrap()).unwrap().run(&[]).is_err());
        assert_eq!(c.run(&[]).unwrap(), 42);
    }
    #[test]
    fn mixed_reference_rejects_bad_authority_and_rebinding() {
        for bad in [
            S.replace(
                "val int right = b.value;",
                "left = 1; val int right = b.value;",
            ),
            S.replace("val int right", "val int left"),
            S.replace("sum(p, n, p)", "sum(p, n, new Parcel())"),
            S.replace("sum(p, n, p)", "sum(p, p, p)"),
            S.replace("sum(p, n, p)", "sum(n, n, p)"),
            S.replace("Parcel a, int n", "Parcel a, int mut n"),
            S.replace("return left + right;", "return a;"),
            S.replace("val int left = a.value + n;", "val int left = right;"),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }
}
