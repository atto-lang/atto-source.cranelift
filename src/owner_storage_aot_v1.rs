//! Fixed trusted-host scalar kernels for an already admitted owner cell.
//! No pointer ABI is exposed to Atto source; callers must hold an exclusive
//! lease of the matching scalar kind for the entire native invocation.
use cranelift_codegen::{
    ir::{AbiParam, InstBuilder, MemFlagsData, types},
    settings::{self, Configurable},
};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_module::{Linkage, Module, default_libcall_names};
use cranelift_object::{ObjectBuilder, ObjectModule};

/// Emit PIC object containing three closed scalar kernels. Each consumes a
/// pointer to a live, exclusive cell and a scalar payload, returns only bits.
/// Boolean input outside 0/1 must be rejected by the trusted typed caller.
/// This is a native artifact, not a general guest compiler or sandbox.
pub fn emit_object() -> Result<Vec<u8>, String> {
    if !cfg!(all(
        target_os = "linux",
        target_arch = "x86_64",
        target_endian = "little"
    )) {
        return Err("owner native kernel v1 requires Linux x86_64 little endian".into());
    }
    let mut flags = settings::builder();
    flags.set("is_pic", "true").map_err(|e| e.to_string())?;
    let isa = cranelift_native::builder()
        .map_err(|e| e.to_string())?
        .finish(settings::Flags::new(flags))
        .map_err(|e| e.to_string())?;
    let builder = ObjectBuilder::new(isa, "atto_owner_cell_v1", default_libcall_names())
        .map_err(|e| e.to_string())?;
    let mut module = ObjectModule::new(builder);
    let ptr = module.target_config().pointer_type();
    if ptr != types::I64 {
        return Err("unsupported pointer type".into());
    }
    for (name, ty) in [
        ("atto_owner_cell_i64_v1", types::I64),
        ("atto_owner_cell_bool_v1", types::I8),
        ("atto_owner_cell_f64_bits_v1", types::I64),
    ] {
        let mut sig = module.make_signature();
        sig.params
            .extend([AbiParam::new(ptr), AbiParam::new(types::I64)]);
        sig.returns.push(AbiParam::new(types::I64));
        let id = module
            .declare_function(name, Linkage::Export, &sig)
            .map_err(|e| e.to_string())?;
        let mut ctx = module.make_context();
        ctx.func.signature = sig;
        let mut fbctx = FunctionBuilderContext::new();
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        let p = b.block_params(entry)[0];
        let bits = b.block_params(entry)[1];
        let v = if ty == types::I8 {
            b.ins().ireduce(ty, bits)
        } else {
            bits
        };
        // No aligned flag: Box<[u8]> promises byte alignment only. f64 is
        // deliberately transported as bits to preserve signaling NaN payloads.
        b.ins().store(MemFlagsData::new(), v, p, 0);
        let loaded = b.ins().load(ty, MemFlagsData::new(), p, 0);
        let result = if ty == types::I8 {
            b.ins().uextend(types::I64, loaded)
        } else {
            loaded
        };
        b.ins().return_(&[result]);
        b.seal_all_blocks();
        b.finalize(module.target_config());
        cranelift_codegen::verify_function(&ctx.func, module.isa()).map_err(|e| e.to_string())?;
        module
            .define_function(id, &mut ctx)
            .map_err(|e| e.to_string())?;
    }
    module.finish().emit().map_err(|e| e.to_string())
}
