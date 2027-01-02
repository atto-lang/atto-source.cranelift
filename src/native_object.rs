// Emit a host object. The executable's only authority is the separately
// linked launcher, which applies runtime policy and verifies the package.
pub fn emit(
    package: &str,
    symbol: &str,
    hash: &str,
    plan: Option<&str>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    use cranelift_codegen::{
        ir::{types, AbiParam, InstBuilder},
        settings::{self, Configurable},
    };
    use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
    use cranelift_module::{default_libcall_names, DataDescription, Linkage, Module};
    use cranelift_object::{ObjectBuilder, ObjectModule};
    use std::ffi::CString;

    let mut flags = settings::builder();
    flags.set("is_pic", "true")?;
    let isa = cranelift_native::builder()?.finish(settings::Flags::new(flags))?;
    let mut module = ObjectModule::new(ObjectBuilder::new(
        isa,
        "atto_native",
        default_libcall_names(),
    )?);
    let ptr = module.target_config().pointer_type();
    let mut sig = module.make_signature();
    sig.params
        .extend([AbiParam::new(types::I32), AbiParam::new(ptr)]);
    sig.returns.push(AbiParam::new(types::I32));
    let main = module.declare_function("main", Linkage::Export, &sig)?;
    let strings = [package, symbol, hash, plan.unwrap_or_default()];
    let (launcher, strings) = if plan.is_some() {
        ("atto_native_launch_session", &strings[..])
    } else {
        ("atto_native_launch_buffer", &strings[..3])
    };
    let mut target = sig.clone();
    target
        .params
        .extend(strings.iter().map(|_| AbiParam::new(ptr)));
    let launch = module.declare_function(launcher, Linkage::Import, &target)?;
    let mut ctx = module.make_context();
    ctx.func.signature = sig;
    let mut bctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut bctx);
    let block = b.create_block();
    b.append_block_params_for_function_params(block);
    b.switch_to_block(block);
    b.seal_block(block);
    let mut args = b.block_params(block).to_vec();
    for &value in strings {
        let mut data = DataDescription::new();
        data.define(
            CString::new(value)?
                .into_bytes_with_nul()
                .into_boxed_slice(),
        );
        let id = module.declare_anonymous_data(false, false)?;
        module.define_data(id, &data)?;
        let gv = module.declare_data_in_func(id, b.func);
        args.push(b.ins().symbol_value(ptr, gv));
    }
    let f = module.declare_func_in_func(launch, b.func);
    let call = b.ins().call(f, &args);
    let status = b.inst_results(call)[0];
    b.ins().return_(&[status]);
    b.finalize(module.target_config());
    module.define_function(main, &mut ctx)?;
    Ok(module.finish().emit()?)
}
