//! Native linked text object with a versioned static runtime provider.
//! The entry wrapper creates, seeds, and retires a synchronous invocation
//! region. All helper/status lowering is the existing checked native graph.
use super::*;
use crate::parallel_object::ObjectModule;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_module::{DataDescription, Linkage, default_libcall_names};
use cranelift_object::ObjectBuilder;

pub(crate) fn emit_hosted_text_object(program: &[ScalarFn]) -> Result<Vec<u8>, String> {
    let (_, uses_text) = validate_linked_graph(
        program,
        false,
        crate::functional_pipelines::LINKED_MAX_ARITY,
    )?;
    if !uses_text || program.iter().any(|f| f.name == NAMED_STAGE) {
        return Err(
            "E_LINK_TEXT_AOT_PROFILE: expected a checked, nonrecursive linked text graph".into(),
        );
    }
    let mut flags = settings::builder();
    flags.set("is_pic", "true").map_err(|e| e.to_string())?;
    let isa = cranelift_native::builder()
        .map_err(|e| e.to_string())?
        .finish(settings::Flags::new(flags))
        .map_err(|e| e.to_string())?;
    let builder = ObjectBuilder::new(isa, "atto_hosted_text_v1", default_libcall_names())
        .map_err(|e| e.to_string())?;
    let mut module = ObjectModule::new(builder);
    let pointer = module.target_config().pointer_type();
    if pointer != types::I64 {
        return Err("E_LINK_TEXT_AOT_PROFILE: 64-bit hosted target required".into());
    }

    fn import(
        module: &mut ObjectModule,
        name: &str,
        parameters: &[cranelift_codegen::ir::Type],
        result: Option<cranelift_codegen::ir::Type>,
    ) -> Result<FuncId, String> {
        let mut sig = module.make_signature();
        sig.params
            .extend(parameters.iter().copied().map(AbiParam::new));
        if let Some(result) = result {
            sig.returns.push(AbiParam::new(result));
        }
        module
            .declare_function(name, Linkage::Import, &sig)
            .map_err(|e| e.to_string())
    }
    let text_imports = TextImports {
        concat: import(
            &mut module,
            "atto_link_text_concat_v1",
            &[types::I64; 2],
            Some(types::I64),
        )?,
        replace: import(
            &mut module,
            "atto_link_text_replace_literal_v1",
            &[types::I64; 3],
            Some(types::I64),
        )?,
    };
    let begin = import(
        &mut module,
        "atto_link_text_begin_v1",
        &[],
        Some(types::I32),
    )?;
    let seed = import(
        &mut module,
        "atto_link_text_seed_v1",
        &[pointer, types::I64, types::I64],
        Some(types::I32),
    )?;
    let end = import(&mut module, "atto_link_text_end_v1", &[], None)?;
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
        let symbol = format!("atto_text_body_{index}");
        let id = module
            .declare_function(&symbol, Linkage::Local, &sig)
            .map_err(|e| e.to_string())?;
        ids.insert(function.name.clone(), id);
        signatures.insert(function.name.clone(), sig);
    }
    let mut literals = TextLiterals::default();
    for function in program {
        let mut context = prepare_function(
            &mut module,
            program,
            function,
            &ids,
            &signatures,
            Some((&text_imports, &mut literals)),
        )?;
        module
            .define_function(ids[&function.name], &mut context)
            .map_err(|e| e.to_string())?;
        module.clear_context(&mut context);
    }

    // The binder assigns handles in this exact order. Copy literal UTF-8
    // bytes into local read-only object data, including a sentinel byte for
    // the zero-length string so the provider always receives a valid pointer.
    let sig = signature(&module, None);
    let wrapper = module
        .declare_function("oreslang_scalar_entry", Linkage::Export, &sig)
        .map_err(|e| e.to_string())?;
    let mut context = module.make_context();
    context.func.signature = sig;
    let begin_ref = module.declare_func_in_func(begin, &mut context.func);
    let seed_ref = module.declare_func_in_func(seed, &mut context.func);
    let end_ref = module.declare_func_in_func(end, &mut context.func);
    let body_ref = module.declare_func_in_func(ids["main"], &mut context.func);
    let mut literal_refs = Vec::new();
    for literal in &literals.values {
        let data_id = module
            .declare_anonymous_data(false, false)
            .map_err(|e| e.to_string())?;
        let mut data = DataDescription::new();
        let storage: Box<[u8]> = if literal.is_empty() {
            vec![0].into_boxed_slice()
        } else {
            literal.as_bytes().into()
        };
        data.define(storage);
        module
            .define_data(data_id, &data)
            .map_err(|e| e.to_string())?;
        literal_refs.push((
            module.declare_data_in_func(data_id, &mut context.func),
            literal.len(),
        ));
    }

    let mut fbctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut context.func, &mut fbctx);
    let entry = b.create_block();
    let acquired = b.create_block();
    let begin_failed = b.create_block();
    let cleanup = b.create_block();
    b.append_block_params_for_function_params(entry);
    b.append_block_param(begin_failed, types::I32);
    b.append_block_param(cleanup, types::I32);
    b.switch_to_block(entry);
    let params = b.block_params(entry).to_vec();
    let call = b.ins().call(begin_ref, &[]);
    let status = b.inst_results(call)[0];
    b.ins().brif(
        status,
        begin_failed,
        &[BlockArg::Value(status)],
        acquired,
        &[],
    );
    b.switch_to_block(begin_failed);
    let failed_status = b.block_params(begin_failed)[0];
    b.ins().return_(&[failed_status]);

    b.switch_to_block(acquired);
    for (index, (data, length)) in literal_refs.into_iter().enumerate() {
        let address = b.ins().symbol_value(pointer, data);
        let len = b.ins().iconst(types::I64, length as i64);
        let handle = b.ins().iconst(types::I64, index as i64 + 1);
        let call = b.ins().call(seed_ref, &[address, len, handle]);
        let status = b.inst_results(call)[0];
        let next = b.create_block();
        b.ins()
            .brif(status, cleanup, &[BlockArg::Value(status)], next, &[]);
        b.switch_to_block(next);
    }
    let call = b.ins().call(body_ref, &params);
    let status = b.inst_results(call)[0];
    b.ins().jump(cleanup, &[BlockArg::Value(status)]);
    b.switch_to_block(cleanup);
    let status = b.block_params(cleanup)[0];
    b.ins().call(end_ref, &[]);
    b.ins().return_(&[status]);
    b.seal_all_blocks();
    b.finalize(module.target_config());
    cranelift_codegen::verify_function(&context.func, module.isa())
        .map_err(|e| format!("E_LINK_TEXT_AOT_VERIFY {e}"))?;
    module
        .define_function(wrapper, &mut context)
        .map_err(|e| e.to_string())?;
    let object = module
        .finish()
        .map_err(|e| format!("E_LINK_AOT_DEFINE {e}"))?;
    let bytes = object.emit().map_err(|e| e.to_string())?;
    if bytes.is_empty() || bytes.len() > 1024 * 1024 {
        return Err("E_LINK_AOT_OBJECT_BUDGET".into());
    }
    Ok(bytes)
}
