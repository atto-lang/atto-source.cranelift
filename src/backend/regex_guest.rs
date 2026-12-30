//! Direct native regex guest lowering under the existing scalar ABI.
use super::*;
pub(crate) mod plan;
use plan::Plan;
use std::io::Write;

fn table(
    module: &mut impl Module,
    ctx: &mut cranelift_codegen::Context,
    bytes: Vec<u8>,
) -> Result<GlobalValue, String> {
    let id = module
        .declare_anonymous_data(false, false)
        .map_err(|e| e.to_string())?;
    let mut data = DataDescription::new();
    data.define(bytes.into_boxed_slice());
    data.set_align(8);
    module.define_data(id, &data).map_err(|e| e.to_string())?;
    Ok(module.declare_data_in_func(id, &mut ctx.func))
}

fn prepare(
    plan: &Plan,
    module: &mut impl Module,
    linkage: Linkage,
) -> Result<(cranelift_codegen::Context, cranelift_module::FuncId), String> {
    let ptr = module.target_config().pointer_type();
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
    // This compiler targets the host. Rows and terminal outputs use its byte order.
    let rows = table(
        module,
        &mut ctx,
        plan.rows().iter().flat_map(|n| n.to_ne_bytes()).collect(),
    )?;
    let values = table(
        module,
        &mut ctx,
        plan.results()
            .iter()
            .flat_map(|n| n.to_ne_bytes())
            .collect(),
    )?;
    let mut fc = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut fc);
    let entry = b.create_block();
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    let n = b.block_params(entry)[0];
    let out = b.block_params(entry)[4];
    let base = b.ins().symbol_value(ptr, rows);
    let winners = b.ins().symbol_value(ptr, values);
    let zero = b.ins().iconst(ptr, 0);
    // Only compiler-generated scalar values reach this step. Row zero is
    // initial, all successors are checked state indices and the column is
    // in 0..cuts.len(). The table has at most 16384 two-byte entries.
    let step = |b: &mut FunctionBuilder<'_>, q: Value, cp: Value| {
        let mut col = zero;
        for (k, &lo) in plan.cuts().iter().enumerate().skip(1) {
            let yes = b
                .ins()
                .icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, cp, i64::from(lo));
            let next = b.ins().iconst(ptr, k as i64);
            col = b.ins().select(yes, next, col);
        }
        let row = b.ins().imul_imm_u(q, plan.cuts().len() as i64);
        let idx = b.ins().iadd(row, col);
        let offset = b.ins().ishl_imm_u(idx, 1);
        let addr = b.ins().iadd(base, offset);
        let dest = b.ins().load(types::I16, MemFlagsData::new(), addr, 0);
        b.ins().uextend(ptr, dest)
    };
    let mut q = zero;
    if let Some(literal) = plan.literal() {
        for c in literal.chars() {
            let scalar = b.ins().iconst(types::I64, c as i64);
            q = step(&mut b, q, scalar);
        }
    } else {
        let neg = b.ins().icmp_imm_s(IntCC::SignedLessThan, n, 0);
        let inverse = b.ins().ineg(n);
        let mag = b.ins().select(neg, inverse, n);
        let minus = b.ins().iconst(types::I64, 45);
        let signed = step(&mut b, q, minus);
        q = b.ins().select(neg, signed, q);
        for power in (0..=18).rev() {
            let divisor = b.ins().iconst(types::I64, 10i64.pow(power));
            let prefix = b.ins().udiv(mag, divisor);
            let ten = b.ins().iconst(types::I64, 10);
            let digit = b.ins().urem(prefix, ten);
            let cp = b.ins().iadd_imm_u(digit, 48);
            let next = step(&mut b, q, cp);
            q = if power == 0 {
                next
            } else {
                let active = b
                    .ins()
                    .icmp(IntCC::UnsignedGreaterThanOrEqual, mag, divisor);
                b.ins().select(active, next, q)
            };
        }
    }
    let offset = b.ins().ishl_imm_u(q, 3);
    let addr = b.ins().iadd(winners, offset);
    let result = b.ins().load(types::I64, MemFlagsData::new(), addr, 0);
    b.ins().store(MemFlagsData::new(), result, out, 0);
    let ok = b.ins().iconst(types::I32, 0);
    b.ins().return_(&[ok]);
    b.seal_all_blocks();
    b.finalize(module.target_config());
    validate_ir(&ctx.func, module.isa())?;
    Ok((ctx, id))
}

pub(crate) fn command(plan: &Plan, mode: &str, args: &[i64]) -> Result<(), String> {
    if mode == "emit-object" {
        let mut flags = settings::builder();
        flags.set("is_pic", "true").map_err(|e| e.to_string())?;
        let isa = cranelift_native::builder()
            .map_err(|e| e.to_string())?
            .finish(settings::Flags::new(flags))
            .map_err(|e| e.to_string())?;
        let builder = ObjectBuilder::new(isa, "atto_regex", default_libcall_names())
            .map_err(|e| e.to_string())?;
        let mut module = ObjectModule::new(builder);
        let (mut ctx, id) = prepare(plan, &mut module, Linkage::Export)?;
        module
            .define_function(id, &mut ctx)
            .map_err(|e| e.to_string())?;
        let bytes = module.finish().emit().map_err(|e| e.to_string())?;
        return std::io::stdout()
            .lock()
            .write_all(&bytes)
            .map_err(|e| e.to_string());
    }
    let mut module = jit_module()?;
    let (mut ctx, id) = prepare(plan, &mut module, Linkage::Local)?;
    match mode {
        "check" => Ok(()),
        "ir" => {
            print!("{}", ctx.func.display());
            Ok(())
        }
        "run" => {
            module
                .define_function(id, &mut ctx)
                .map_err(|e| e.to_string())?;
            module.finalize_definitions().map_err(|e| e.to_string())?;
            let compiled = Compiled {
                module,
                id,
                arity: usize::from(plan.literal().is_none()),
                #[cfg(test)]
                clif: ctx.func.display().to_string(),
            };
            println!("{}", compiled.run(args)?);
            Ok(())
        }
        _ => Err("E_REGEX_MODE".into()),
    }
}
