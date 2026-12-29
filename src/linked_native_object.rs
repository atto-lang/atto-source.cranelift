//! Closed native object emission for checked linked scalar graphs.
//! No JIT allocation, cache activation, external linker or source fallback.
use super::*;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_module::{Linkage, default_libcall_names};
use cranelift_object::{ObjectBuilder, ObjectModule};

pub(crate) fn emit_closed_object(program: &[ScalarFn]) -> Result<Vec<u8>, String> {
    emit_closed_object_with_arity(program, crate::functional_pipelines::LINKED_MAX_ARITY)
}

pub(super) fn emit_closed_object_with_arity(
    program: &[ScalarFn],
    cap: usize,
) -> Result<Vec<u8>, String> {
    // Complete graph, return type, dependency and expression validation
    // precedes target setup and emission, including unreachable helpers.
    // The fixed native object ABI has four i64 argument slots. The JIT
    // and imported-module validator still requires a zero-argument main.
    validate_direct_calls_with_entry(program, true, cap)?;
    if program.iter().any(|f| f.name == NAMED_STAGE) {
        return Err("E_LINK_AOT_NAMED_STAGE_UNSUPPORTED".into());
    }
    let mut flags = settings::builder();
    flags.set("is_pic", "true").map_err(|e| e.to_string())?;
    let isa = cranelift_native::builder()
        .map_err(|e| e.to_string())?
        .finish(settings::Flags::new(flags))
        .map_err(|e| e.to_string())?;
    let builder = ObjectBuilder::new(isa, "atto_closed_scalar", default_libcall_names())
        .map_err(|e| e.to_string())?;
    let mut module = ObjectModule::new(builder);
    let mut ids = HashMap::new();
    let mut signatures = HashMap::new();
    for (index, function) in program.iter().enumerate() {
        let entry = function.name == "main";
        let sig = signature(
            &module,
            if entry {
                None
            } else {
                Some(function.params.len())
            },
        );
        let symbol = if entry {
            "oreslang_scalar_entry".to_owned()
        } else {
            format!("atto_closed_helper_{index}")
        };
        let linkage = if entry {
            Linkage::Export
        } else {
            Linkage::Local
        };
        let id = module
            .declare_function(&symbol, linkage, &sig)
            .map_err(|e| format!("E_LINK_AOT_DECLARE {e}"))?;
        ids.insert(function.name.clone(), id);
        signatures.insert(function.name.clone(), sig);
    }
    for function in program {
        let mut ctx = prepare_function(&mut module, program, function, &ids, &signatures)?;
        module
            .define_function(ids[&function.name], &mut ctx)
            .map_err(|e| format!("E_LINK_AOT_DEFINE {e}"))?;
        module.clear_context(&mut ctx);
    }
    let bytes = module.finish().emit().map_err(|e| e.to_string())?;
    if bytes.is_empty() || bytes.len() > 1024 * 1024 {
        return Err("E_LINK_AOT_OBJECT_BUDGET".into());
    }
    Ok(bytes)
}

// Explicit zero-argument provider calls use the existing checked linked scalar
// graph. Signature-only synthetic functions are never emitted as definitions.
#[allow(dead_code)] // The CLI and tests use this entry point, the host library does not.
pub(crate) fn emit_qualified_consumer(
    source: &str,
    bindings: &[String],
) -> Result<Vec<u8>, String> {
    emit_consumer_impl(source, bindings, false)
}
#[allow(dead_code)] // The CLI and tests use this entry point, the host library does not.
pub(crate) fn emit_portable_consumer(source: &str, bindings: &[String]) -> Result<Vec<u8>, String> {
    emit_consumer_impl(source, bindings, true)
}
#[allow(dead_code)] // The CLI and tests use this entry point, the host library does not.
fn emit_consumer_impl(
    source: &str,
    bindings: &[String],
    portable: bool,
) -> Result<Vec<u8>, String> {
    use cranelift_codegen::ir::{StackSlotData, StackSlotKind};
    use std::collections::{BTreeMap, BTreeSet};
    let deny = |s: &str| format!("E_QUALIFIED_CONSUMER: {s}");
    if source.len() > 4096 || bindings.is_empty() || bindings.len() > 8 {
        return Err(deny("source/binding budget"));
    }
    let expr = source
        .strip_prefix("pub fnc main(): int { return ")
        .and_then(|s| s.strip_suffix("; }\n"))
        .ok_or_else(|| deny("closed main"))?;
    if expr.is_empty()
        || expr.len() > 1024
        || !expr
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_ +-*/()".contains(&b))
        || expr.contains("//")
        || expr.contains("/*")
        || expr.contains("*/")
    {
        return Err(deny("closed expression"));
    }
    let mut exports = BTreeMap::new();
    let mut identities = BTreeSet::new();
    for binding in bindings {
        if binding.len() > 600 {
            return Err(deny("binding budget"));
        }
        let parts: Vec<_> = binding.split(':').collect();
        let [alias, pkg, version, ns, decl] = parts.as_slice() else {
            return Err(deny("binding fields"));
        };
        if !alias.starts_with("pkg_")
            || alias.len() <= 4
            || alias.len() > 128
            || !alias
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(deny("alias"));
        }
        let symbol = if portable {
            crate::namespace_provider::portable_symbol(pkg, version, ns, decl)?
        } else {
            crate::namespace_provider::qualified_symbol(pkg, version, ns, decl, 0)?
        };
        if !identities.insert(symbol.clone())
            || exports.insert((*alias).to_owned(), symbol).is_some()
        {
            return Err(deny("duplicate binding"));
        }
    }
    let units: Vec<_> = exports
        .keys()
        .map(|a| {
            (
                a.clone(),
                a.clone(),
                format!("pub fnc {a}(): int {{ return 0; }}"),
            )
        })
        .collect();
    let program = crate::functional_pipelines::parse_linked_native(source, &units)?;
    let edges = validate_direct_calls(&program)?;
    let entry = program.first().ok_or_else(|| deny("missing main"))?;
    if program.len() != 1 + exports.len() || entry.name != "main" || !entry.locals.is_empty() {
        return Err(deny("unexpected declarations"));
    }
    fn closed(r: &Raw, depth: usize, budget: &mut usize) -> bool {
        *budget += 1;
        if depth > 32 || *budget > 256 {
            return false;
        }
        match r {
            Raw::Literal(_) => true,
            Raw::Add(a, b) | Raw::Sub(a, b) | Raw::Mul(a, b) | Raw::Div(a, b) => {
                closed(a, depth + 1, budget) && closed(b, depth + 1, budget)
            }
            Raw::Call(_, args) => args.is_empty(),
            _ => false,
        }
    }
    if !closed(&entry.result, 0, &mut 0)
        || edges[0].iter().cloned().collect::<BTreeSet<_>>() != exports.keys().cloned().collect()
    {
        return Err(deny("closed call inventory"));
    }
    for (i, f) in program.iter().enumerate().skip(1) {
        if !exports.contains_key(&f.name)
            || !f.params.is_empty()
            || !f.locals.is_empty()
            || f.return_type != ScalarType::Int
            || !edges[i].is_empty()
        {
            return Err(deny("unexpected signature"));
        }
    }
    let mut flags = settings::builder();
    flags.set("is_pic", "true").map_err(|e| e.to_string())?;
    let isa = cranelift_native::builder()
        .map_err(|e| e.to_string())?
        .finish(settings::Flags::new(flags))
        .map_err(|e| e.to_string())?;
    let mut module = ObjectModule::new(
        ObjectBuilder::new(isa, "atto_qualified_consumer", default_libcall_names())
            .map_err(|e| e.to_string())?,
    );
    let entry_sig = signature(&module, None);
    let helper_sig = signature(&module, Some(0));
    let ptr = module.target_config().pointer_type();
    let mut ids = HashMap::new();
    let mut signatures = HashMap::new();
    let entry_id = module
        .declare_function("atto_consumer_entry_v1", Linkage::Local, &entry_sig)
        .map_err(|e| e.to_string())?;
    ids.insert("main".into(), entry_id);
    signatures.insert("main".into(), entry_sig.clone());
    // Convert provider status/out to the existing linked helper (value,status)
    // ABI. A failed provider returns zero placeholder and unchanged status.
    for (i, (alias, export)) in exports.iter().enumerate() {
        let imported = module
            .declare_function(export, Linkage::Import, &entry_sig)
            .map_err(|e| e.to_string())?;
        let helper = module
            .declare_function(
                &format!("atto_consumer_import_{i}"),
                Linkage::Local,
                &helper_sig,
            )
            .map_err(|e| e.to_string())?;
        ids.insert(alias.clone(), helper);
        signatures.insert(alias.clone(), helper_sig.clone());
        let mut ctx = module.make_context();
        ctx.func.signature = helper_sig.clone();
        let callee = module.declare_func_in_func(imported, &mut ctx.func);
        let mut fbctx = FunctionBuilderContext::new();
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
        let start = b.create_block();
        let success = b.create_block();
        let fail = b.create_block();
        b.switch_to_block(start);
        let slot = b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 3));
        let address = b.ins().stack_addr(ptr, slot, 0);
        let zero = b.ins().iconst(types::I64, 0);
        b.ins().stack_store(ptr, zero, slot, 0);
        let call = b.ins().call(callee, &[zero, zero, zero, zero, address]);
        let status = b.inst_results(call)[0];
        let ok = b.ins().icmp_imm_s(IntCC::Equal, status, 0);
        b.ins().brif(ok, success, &[], fail, &[]);
        b.switch_to_block(success);
        let value = b.ins().stack_load(ptr, types::I64, slot, 0);
        b.ins().return_(&[value, status]);
        b.switch_to_block(fail);
        let status = if portable {
            let known = b
                .ins()
                .icmp_imm_s(IntCC::UnsignedLessThanOrEqual, status, 2);
            let invalid = b.ins().iconst(types::I32, 3);
            b.ins().select(known, status, invalid)
        } else {
            status
        };
        b.ins().return_(&[zero, status]);
        b.seal_all_blocks();
        b.finalize(module.target_config());
        cranelift_codegen::verify_function(&ctx.func, module.isa()).map_err(|e| e.to_string())?;
        module
            .define_function(helper, &mut ctx)
            .map_err(|e| e.to_string())?;
    }
    let mut ctx = prepare_function(&mut module, &program, entry, &ids, &signatures)?;
    module
        .define_function(entry_id, &mut ctx)
        .map_err(|e| e.to_string())?;
    // Native process entry, not a C consumer. Exit status is only a fixture
    // observation; status failure maps to 125 (not a full error wire format).
    let mut sig = module.make_signature();
    sig.returns.push(AbiParam::new(types::I32));
    let main = module
        .declare_function("main", Linkage::Export, &sig)
        .map_err(|e| e.to_string())?;
    let mut ctx = module.make_context();
    ctx.func.signature = sig;
    let callee = module.declare_func_in_func(entry_id, &mut ctx.func);
    let mut fbctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let start = b.create_block();
    let ok = b.create_block();
    let fail = b.create_block();
    b.switch_to_block(start);
    let slot = b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 3));
    let addr = b.ins().stack_addr(ptr, slot, 0);
    let zero = b.ins().iconst(types::I64, 0);
    b.ins().stack_store(ptr, zero, slot, 0);
    let call = b.ins().call(callee, &[zero, zero, zero, zero, addr]);
    let status = b.inst_results(call)[0];
    let valid = b.ins().icmp_imm_s(IntCC::Equal, status, 0);
    b.ins().brif(valid, ok, &[], fail, &[]);
    b.switch_to_block(ok);
    let value = b.ins().stack_load(ptr, types::I64, slot, 0);
    let code = b.ins().ireduce(types::I32, value);
    b.ins().return_(&[code]);
    b.switch_to_block(fail);
    let code = b.ins().iconst(types::I32, 125);
    b.ins().return_(&[code]);
    b.seal_all_blocks();
    b.finalize(module.target_config());
    cranelift_codegen::verify_function(&ctx.func, module.isa()).map_err(|e| e.to_string())?;
    module
        .define_function(main, &mut ctx)
        .map_err(|e| e.to_string())?;
    let bytes = module.finish().emit().map_err(|e| e.to_string())?;
    if bytes.is_empty() || bytes.len() > 1024 * 1024 {
        return Err(deny("object budget"));
    }
    Ok(bytes)
}

#[cfg(test)]
mod qualified_consumer_tests {
    use super::*;
    #[test]
    fn exact_qualified_consumer() {
        let source = "pub fnc main(): int { return pkg_a()+pkg_b(); }\n";
        let a = "pkg_a:pkg:1.0.0:billing:value".to_owned();
        let b = "pkg_b:pkg:2.0.0:billing:value".to_owned();
        let obj = emit_qualified_consumer(source, &[a.clone(), b.clone()]).unwrap();
        assert!(obj.starts_with(crate::namespace_provider::NATIVE_OBJECT_MAGIC));
        assert_eq!(
            obj,
            emit_qualified_consumer(source, &[b.clone(), a.clone()]).unwrap()
        );
        for bad in [
            source.replace("pkg_a()", "pkg_a(1)"),
            source.replace("pkg_b()", "missing()"),
            source.replace("pkg_b()", "1"),
            source.replace("pkg_a()", "main()"),
            source.replace("pkg_a()", "1/*2*/"),
        ] {
            assert!(emit_qualified_consumer(&bad, &[a.clone(), b.clone()]).is_err());
        }
        assert!(emit_qualified_consumer(source, std::slice::from_ref(&a)).is_err());
        assert!(emit_qualified_consumer(source, &[a.clone(), a.clone()]).is_err());
        assert!(
            emit_qualified_consumer(source, &[a.clone(), b.replace("2.0.0", "1.0.0")]).is_err()
        );
        let portable = emit_portable_consumer(source, &[a.clone(), b.clone()]).unwrap();
        assert_ne!(obj, portable);
        assert_eq!(
            portable,
            emit_portable_consumer(source, &[b.clone(), a.clone()]).unwrap()
        );
        assert!(emit_portable_consumer(source, std::slice::from_ref(&a)).is_err());
        println!("CLIF_QUALIFIED_CONSUMER_PASS negatives=8");
        println!("CLIF_PORTABLE_CONSUMER_PASS");
    }
}
