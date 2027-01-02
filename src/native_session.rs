use std::{fs, io::Read, os::unix::fs::MetadataExt, path::Path};

unsafe extern "C" {
    fn atto_clif_plan(src: *const u8, size: usize, out: *mut u8, limit: usize) -> usize;
}

fn check<'a>(args: &'a [&str]) -> Option<(&'a str, String)> {
    let &[profile, package, symbol, hash, file] = args else {
        return None;
    };
    if profile != "regular"
        || package != "archive_store"
        || symbol != "session_blocking"
        || hash.len() != 64
        || !hash.bytes().all(|c| matches!(c,b'0'..=b'9'|b'a'..=b'f'))
    {
        return None;
    }
    let path = Path::new(file);
    if !path.is_absolute() || !file.ends_with(".atto") {
        return None;
    }
    let stamp = |m: &fs::Metadata| {
        (
            m.dev(),
            m.ino(),
            m.len(),
            m.mtime(),
            m.mtime_nsec(),
            m.ctime(),
            m.ctime_nsec(),
        )
    };
    let mut fd = super::open_source_file(path).ok()?;
    let before = fd.metadata().ok()?;
    if !(1..=262144).contains(&before.len()) {
        return None;
    }
    let mut source = Vec::new();
    (&mut fd).take(262145).read_to_end(&mut source).ok()?;
    if source.len() as u64 != before.len() || stamp(&before) != stamp(&fd.metadata().ok()?) {
        return None;
    }
    let mut out = [0u8; 195];
    // SAFETY: both buffers remain live and disjoint for this synchronous call.
    // The bridge checks capacity, catches exceptions and never retains a pointer.
    let len = unsafe { atto_clif_plan(source.as_ptr(), source.len(), out.as_mut_ptr(), out.len()) };
    let plan = std::str::from_utf8(out.get(..len)?).ok()?;
    if plan.is_empty()
        || !plan
            .bytes()
            .all(|c| matches!(c, b'0'..=b'9' | b'a' | b'p' | b'v' | b's' | b'c' | b'r'))
    {
        return None;
    }
    Some((hash, plan.to_owned()))
}

// Emit a host object. The executable's only authority is the separately
// linked launcher, which applies runtime policy and verifies the package.
fn object(hash: &str, plan: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    use cranelift_codegen::{
        ir::{AbiParam, InstBuilder, types},
        settings::{self, Configurable},
    };
    use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
    use cranelift_module::{DataDescription, Linkage, Module, default_libcall_names};
    use cranelift_object::{ObjectBuilder, ObjectModule};
    use std::ffi::CString;

    let mut flags = settings::builder();
    flags.set("is_pic", "true")?;
    let isa = cranelift_native::builder()?.finish(settings::Flags::new(flags))?;
    let mut module = ObjectModule::new(ObjectBuilder::new(
        isa,
        "atto_native_session",
        default_libcall_names(),
    )?);
    let ptr = module.target_config().pointer_type();
    let mut sig = module.make_signature();
    sig.params
        .extend([AbiParam::new(types::I32), AbiParam::new(ptr)]);
    sig.returns.push(AbiParam::new(types::I32));
    let main = module.declare_function("main", Linkage::Export, &sig)?;
    let strings = ["archive_store", "session_blocking", hash, plan];
    let mut target = sig.clone();
    target
        .params
        .extend(strings.iter().map(|_| AbiParam::new(ptr)));
    let launch = module.declare_function("atto_native_launch_session", Linkage::Import, &target)?;
    let mut ctx = module.make_context();
    ctx.func.signature = sig;
    let mut bctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut bctx);
    let block = b.create_block();
    b.append_block_params_for_function_params(block);
    b.switch_to_block(block);
    b.seal_block(block);
    let mut args = b.block_params(block).to_vec();
    for value in strings {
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

pub fn run(args: &[std::ffi::OsString]) -> Result<(), Box<dyn std::error::Error>> {
    use std::io::Write;
    let args = args
        .iter()
        .map(|s| s.to_str())
        .collect::<Option<Vec<_>>>()
        .ok_or("invalid session arguments")?;
    let (hash, plan) = check(&args).ok_or("invalid native session request or source")?;
    let bytes = object(hash, &plan)?;
    let mut out = std::io::stdout().lock();
    out.write_all(&bytes)?;
    out.flush()?;
    Ok(())
}
