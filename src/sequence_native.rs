//! Native object emission only; no JIT. Fixed scalar stack slots, signed checks,
//! and output-only host ABI. Profile-local index status 10.
use crate::sequence_frontend::{self as sequence_native, Index, Op};
use cranelift_codegen::ir::{
    AbiParam, InstBuilder, StackSlotData, StackSlotKind, condcodes::IntCC, types,
};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_module::{Linkage, Module, default_libcall_names};
use cranelift_object::{ObjectBuilder, ObjectModule};

pub(crate) fn emit(source: &str, heap32: bool) -> Result<Vec<u8>, String> {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Err("E_SEQUENCE_TARGET".into());
    }
    let p = sequence_native::parse(source)?;
    if heap32 && (p.boolean_cells || p.ops.iter().any(|op| matches!(op, Op::Sort { .. }))) {
        return Err("E_UNSUPPORTED: sorting requires scalar-local storage profile".into());
    }
    let mut flags = settings::builder();
    flags.set("is_pic", "true").map_err(|e| e.to_string())?;
    let isa = cranelift_native::builder()
        .map_err(|e| e.to_string())?
        .finish(settings::Flags::new(flags))
        .map_err(|e| e.to_string())?;
    let mut m = ObjectModule::new(
        ObjectBuilder::new(isa, "atto_sequence", default_libcall_names())
            .map_err(|e| e.to_string())?,
    );
    let cell_type = if p.boolean_cells {
        types::I8
    } else {
        types::I64
    };
    let mut print_sig = m.make_signature();
    print_sig.params.push(AbiParam::new(types::I64));
    let print = m
        .declare_function(
            if p.boolean_cells {
                "atto_sequence_print_bool"
            } else {
                "atto_sequence_print_i64"
            },
            Linkage::Import,
            &print_sig,
        )
        .map_err(|e| e.to_string())?;
    let mut run_sig = m.make_signature();
    run_sig.params.push(AbiParam::new(types::I64));
    run_sig.returns.push(AbiParam::new(types::I32));
    let run = m
        .declare_function("atto_sequence_run", Linkage::Export, &run_sig)
        .map_err(|e| e.to_string())?;
    let ptr = m.target_config().pointer_type();
    let heap_functions = if heap32 {
        let mut acquire_sig = m.make_signature();
        acquire_sig.params.push(AbiParam::new(types::I64));
        acquire_sig.returns.push(AbiParam::new(ptr));
        let mut release_sig = m.make_signature();
        release_sig.params.push(AbiParam::new(ptr));
        Some((
            m.declare_function(
                "atto_sequence_heap32_acquire",
                Linkage::Import,
                &acquire_sig,
            )
            .map_err(|e| e.to_string())?,
            m.declare_function(
                "atto_sequence_heap32_release",
                Linkage::Import,
                &release_sig,
            )
            .map_err(|e| e.to_string())?,
        ))
    } else {
        None
    };
    let mut ctx = m.make_context();
    ctx.func.signature = run_sig;
    let printer = m.declare_func_in_func(print, &mut ctx.func);
    let heap_functions = heap_functions.map(|(a, r)| {
        (
            m.declare_func_in_func(a, &mut ctx.func),
            m.declare_func_in_func(r, &mut ctx.func),
        )
    });
    {
        let mut fb = FunctionBuilderContext::new();
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut fb);
        let entry = b.create_block();
        let denied = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        let selected = b.block_params(entry)[0];
        let heap = if let Some((acquire, release)) = heap_functions {
            let bytes = b.ins().iconst(types::I64, (p.cells.len() * 8) as i64);
            let call = b.ins().call(acquire, &[bytes]);
            let addr = b.inst_results(call)[0];
            let missing = b.ins().icmp_imm_s(IntCC::Equal, addr, 0);
            let exhausted = b.create_block();
            let init = b.create_block();
            b.ins().brif(missing, exhausted, &[], init, &[]);
            b.switch_to_block(exhausted);
            let err = b.ins().iconst(types::I32, 12);
            b.ins().return_(&[err]);
            b.switch_to_block(init);
            Some((addr, release))
        } else {
            None
        };
        let cells: Vec<_> = p
            .cells
            .iter()
            .enumerate()
            .map(|(i, _)| {
                if let Some((addr, _)) = heap {
                    b.ins().iadd_imm_s(addr, (i * 8) as i64)
                } else {
                    let slot = b.create_sized_stack_slot(StackSlotData::new(
                        StackSlotKind::ExplicitSlot,
                        if p.boolean_cells { 1 } else { 8 },
                        if p.boolean_cells { 0 } else { 3 },
                    ));
                    b.ins().stack_addr(ptr, slot, 0)
                }
            })
            .collect();
        for (addr, v) in cells.iter().zip(&p.cells) {
            let value = b.ins().iconst(cell_type, *v);
            b.ins()
                .store(cranelift_codegen::ir::MemFlagsData::new(), value, *addr, 0);
        }
        for op in &p.ops {
            let (index, write) = match *op {
                Op::Read(i) => (i, None),
                Op::Write(i, v) => (i, Some(v)),
                Op::Sort { descending } => {
                    let pred = if descending {
                        IntCC::SignedLessThan
                    } else {
                        IntCC::SignedGreaterThan
                    };
                    for pass in 1..cells.len() {
                        for j in 0..cells.len() - pass {
                            let left = cells[j];
                            let right = cells[j + 1];
                            let a = b.ins().load(
                                cell_type,
                                cranelift_codegen::ir::MemFlagsData::new(),
                                left,
                                0,
                            );
                            let c = b.ins().load(
                                cell_type,
                                cranelift_codegen::ir::MemFlagsData::new(),
                                right,
                                0,
                            );
                            let swap = b.ins().icmp(pred, a, c);
                            let lo = b.ins().select(swap, c, a);
                            let hi = b.ins().select(swap, a, c);
                            b.ins()
                                .store(cranelift_codegen::ir::MemFlagsData::new(), lo, left, 0);
                            b.ins()
                                .store(cranelift_codegen::ir::MemFlagsData::new(), hi, right, 0);
                        }
                    }
                    continue;
                }
            };
            let raw = match index {
                Index::Local => selected,
                Index::Literal(v) => b.ins().iconst(types::I64, v),
            };
            let lo = b.ins().icmp_imm_s(IntCC::SignedLessThan, raw, 0);
            let hi = b
                .ins()
                .icmp_imm_s(IntCC::SignedGreaterThanOrEqual, raw, cells.len() as i64);
            let bad = b.ins().bor(lo, hi);
            let dispatch = b.create_block();
            b.ins().brif(bad, denied, &[], dispatch, &[]);
            b.switch_to_block(dispatch);
            let done = b.create_block();
            for (i, slot) in cells.iter().enumerate() {
                let eq = b.ins().icmp_imm_s(IntCC::Equal, raw, i as i64);
                let action = b.create_block();
                let next = b.create_block();
                b.ins().brif(eq, action, &[], next, &[]);
                b.switch_to_block(action);
                if let Some(v) = write {
                    let value = b.ins().iconst(cell_type, v);
                    b.ins()
                        .store(cranelift_codegen::ir::MemFlagsData::new(), value, *slot, 0);
                } else {
                    let value = b.ins().load(
                        cell_type,
                        cranelift_codegen::ir::MemFlagsData::new(),
                        *slot,
                        0,
                    );
                    let value = if p.boolean_cells {
                        b.ins().uextend(types::I64, value)
                    } else {
                        value
                    };
                    b.ins().call(printer, &[value]);
                }
                b.ins().jump(done, &[]);
                b.switch_to_block(next);
            }
            b.ins().jump(denied, &[]);
            b.switch_to_block(done);
        }
        if let Some((addr, release)) = heap {
            b.ins().call(release, &[addr]);
        }
        let ok = b.ins().iconst(types::I32, 0);
        b.ins().return_(&[ok]);
        b.switch_to_block(denied);
        if let Some((addr, release)) = heap {
            b.ins().call(release, &[addr]);
        }
        let err = b.ins().iconst(types::I32, 10);
        b.ins().return_(&[err]);
        b.seal_all_blocks();
        b.finalize(m.target_config());
    }
    cranelift_codegen::verify_function(&ctx.func, m.isa()).map_err(|e| e.to_string())?;
    m.define_function(run, &mut ctx)
        .map_err(|e| e.to_string())?;
    m.clear_context(&mut ctx);
    let mut sig = m.make_signature();
    sig.returns.push(AbiParam::new(types::I32));
    let entry = m
        .declare_function("atto_sequence_closed_main", Linkage::Export, &sig)
        .map_err(|e| e.to_string())?;
    ctx.func.signature = sig;
    let callee = m.declare_func_in_func(run, &mut ctx.func);
    {
        let mut fb = FunctionBuilderContext::new();
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut fb);
        let block = b.create_block();
        b.switch_to_block(block);
        let selected = b.ins().iconst(types::I64, p.selected);
        let call = b.ins().call(callee, &[selected]);
        let result = b.inst_results(call)[0];
        b.ins().return_(&[result]);
        b.seal_all_blocks();
        b.finalize(m.target_config());
    }
    cranelift_codegen::verify_function(&ctx.func, m.isa()).map_err(|e| e.to_string())?;
    m.define_function(entry, &mut ctx)
        .map_err(|e| e.to_string())?;
    let object = m.finish().emit().map_err(|e| e.to_string())?;
    if object.is_empty() || object.len() > 1024 * 1024 {
        return Err("E_SEQUENCE_OBJECT_BUDGET".into());
    }
    Ok(object)
}

pub(crate) fn emit_growing_host(source: &str) -> Result<Vec<u8>, String> {
    use cranelift_codegen::ir::MemFlagsData;
    use sequence_native::GrowOp;
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Err("E_SEQUENCE_TARGET".into());
    }
    let p = sequence_native::parse_growing(source)?;
    let _source_selector = p.selected;
    let mut flags = settings::builder();
    flags.set("is_pic", "true").map_err(|e| e.to_string())?;
    let isa = cranelift_native::builder()
        .map_err(|e| e.to_string())?
        .finish(settings::Flags::new(flags))
        .map_err(|e| e.to_string())?;
    let mut m = ObjectModule::new(
        ObjectBuilder::new(isa, "atto_growing_array", default_libcall_names())
            .map_err(|e| e.to_string())?,
    );
    let mut ps = m.make_signature();
    ps.params.push(AbiParam::new(types::I64));
    let print = m
        .declare_function("atto_sequence_print_i64", Linkage::Import, &ps)
        .map_err(|e| e.to_string())?;
    let ptr = m.target_config().pointer_type();
    let mut sig = m.make_signature();
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I32));
    sig.params.push(AbiParam::new(ptr));
    sig.params.push(AbiParam::new(types::I64));
    sig.returns.push(AbiParam::new(types::I32));
    let run = m
        .declare_function("atto_growing_array_host_run", Linkage::Export, &sig)
        .map_err(|e| e.to_string())?;
    let mut ctx = m.make_context();
    ctx.func.signature = sig;
    let printer = m.declare_func_in_func(print, &mut ctx.func);
    {
        let mut fb = FunctionBuilderContext::new();
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut fb);
        let entry = b.create_block();
        let init = b.create_block();
        let invalid = b.create_block();
        let budget_denied = b.create_block();
        let index_denied = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        let selected = b.block_params(entry)[0];
        let budget = b.block_params(entry)[1];
        let cells = b.block_params(entry)[2];
        let extent = b.block_params(entry)[3];
        let lo = b.ins().icmp_imm_s(IntCC::SignedLessThan, budget, 8);
        let hi = b.ins().icmp_imm_s(IntCC::SignedGreaterThan, budget, 248);
        let bad = b.ins().bor(lo, hi);
        let null = b.ins().icmp_imm_s(IntCC::Equal, cells, 0);
        let low = b.ins().band_imm_s(cells, 7);
        let unaligned = b.ins().icmp_imm_s(IntCC::NotEqual, low, 0);
        let wrong = b.ins().icmp_imm_s(IntCC::NotEqual, extent, 248);
        let bad = b.ins().bor(bad, null);
        let bad = b.ins().bor(bad, unaligned);
        let bad = b.ins().bor(bad, wrong);
        b.ins().brif(bad, invalid, &[], init, &[]);
        b.switch_to_block(invalid);
        let status = b.ins().iconst(types::I32, 12);
        b.ins().return_(&[status]);
        b.switch_to_block(init);
        let budget = b.ins().sextend(types::I64, budget);
        let meta =
            b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 40, 3));
        let meta = b.ins().stack_addr(ptr, meta, 0);
        let z = b.ins().iconst(types::I64, 0);
        let one = b.ins().iconst(types::I64, 1);
        for j in 0..31 {
            b.ins().store(MemFlagsData::new(), z, cells, j * 8);
        }
        for (off, v) in [(0, z), (8, one), (16, z), (24, one), (32, z)] {
            b.ins().store(MemFlagsData::new(), v, meta, off);
        }
        for op in p.ops {
            let len = b.ins().load(types::I64, MemFlagsData::new(), meta, 0);
            match op {
                GrowOp::Size => {
                    b.ins().call(printer, &[len]);
                }
                GrowOp::Add(v) => {
                    let cap = b.ins().load(types::I64, MemFlagsData::new(), meta, 8);
                    let full = b.ins().icmp(IntCC::Equal, len, cap);
                    let grow = b.create_block();
                    let append = b.create_block();
                    b.ins().brif(full, grow, &[], append, &[]);
                    b.switch_to_block(grow);
                    let used = b.ins().load(types::I64, MemFlagsData::new(), meta, 24);
                    let old = b.ins().load(types::I64, MemFlagsData::new(), meta, 16);
                    let next = b.ins().iadd(cap, cap);
                    let end = b.ins().iadd(used, next);
                    let bytes = b.ins().imul_imm_s(end, 8);
                    let max = b.ins().icmp_imm_s(IntCC::Equal, cap, 16);
                    let over = b.ins().icmp(IntCC::UnsignedGreaterThan, bytes, budget);
                    let backing = b.ins().icmp_imm_s(IntCC::UnsignedGreaterThan, end, 31);
                    let bad = b.ins().bor(max, over);
                    let bad = b.ins().bor(bad, backing);
                    let copy = b.create_block();
                    let loop_b = b.create_block();
                    let move_b = b.create_block();
                    let commit = b.create_block();
                    b.ins().brif(bad, budget_denied, &[], copy, &[]);
                    b.switch_to_block(copy);
                    b.ins().store(MemFlagsData::new(), z, meta, 32);
                    b.ins().jump(loop_b, &[]);
                    b.switch_to_block(loop_b);
                    let j = b.ins().load(types::I64, MemFlagsData::new(), meta, 32);
                    let done = b.ins().icmp(IntCC::Equal, j, cap);
                    b.ins().brif(done, commit, &[], move_b, &[]);
                    b.switch_to_block(move_b);
                    let from = b.ins().iadd(old, j);
                    let from = b.ins().imul_imm_s(from, 8);
                    let from = b.ins().iadd(cells, from);
                    let to = b.ins().iadd(used, j);
                    let to = b.ins().imul_imm_s(to, 8);
                    let to = b.ins().iadd(cells, to);
                    let value = b.ins().load(types::I64, MemFlagsData::new(), from, 0);
                    b.ins().store(MemFlagsData::new(), value, to, 0);
                    b.ins().store(MemFlagsData::new(), z, from, 0);
                    let j = b.ins().iadd_imm_s(j, 1);
                    b.ins().store(MemFlagsData::new(), j, meta, 32);
                    b.ins().jump(loop_b, &[]);
                    b.switch_to_block(commit);
                    b.ins().store(MemFlagsData::new(), used, meta, 16);
                    b.ins().store(MemFlagsData::new(), next, meta, 8);
                    b.ins().store(MemFlagsData::new(), end, meta, 24);
                    b.ins().jump(append, &[]);
                    b.switch_to_block(append);
                    let base = b.ins().load(types::I64, MemFlagsData::new(), meta, 16);
                    let offset = b.ins().iadd(base, len);
                    let offset = b.ins().imul_imm_s(offset, 8);
                    let addr = b.ins().iadd(cells, offset);
                    let value = b.ins().iconst(types::I64, v);
                    b.ins().store(MemFlagsData::new(), value, addr, 0);
                    let nl = b.ins().iadd_imm_s(len, 1);
                    b.ins().store(MemFlagsData::new(), nl, meta, 0);
                }
                GrowOp::Read(i) | GrowOp::Write(i, _) => {
                    let raw = match i {
                        Index::Local => selected,
                        Index::Literal(v) => b.ins().iconst(types::I64, v),
                    };
                    let lo = b.ins().icmp_imm_s(IntCC::SignedLessThan, raw, 0);
                    let hi = b.ins().icmp(IntCC::SignedGreaterThanOrEqual, raw, len);
                    let bad = b.ins().bor(lo, hi);
                    let access = b.create_block();
                    b.ins().brif(bad, index_denied, &[], access, &[]);
                    b.switch_to_block(access);
                    let base = b.ins().load(types::I64, MemFlagsData::new(), meta, 16);
                    let offset = b.ins().iadd(base, raw);
                    let offset = b.ins().imul_imm_s(offset, 8);
                    let addr = b.ins().iadd(cells, offset);
                    if let GrowOp::Write(_, v) = op {
                        let value = b.ins().iconst(types::I64, v);
                        b.ins().store(MemFlagsData::new(), value, addr, 0);
                    } else {
                        let value = b.ins().load(types::I64, MemFlagsData::new(), addr, 0);
                        b.ins().call(printer, &[value]);
                    }
                }
            }
        }
        for j in 0..31 {
            b.ins().store(MemFlagsData::new(), z, cells, j * 8);
        }
        let ok = b.ins().iconst(types::I32, 0);
        b.ins().return_(&[ok]);
        for (block, status) in [(index_denied, 10), (budget_denied, 12)] {
            b.switch_to_block(block);
            for j in 0..31 {
                b.ins().store(MemFlagsData::new(), z, cells, j * 8);
            }
            let e = b.ins().iconst(types::I32, status);
            b.ins().return_(&[e]);
        }
        b.seal_all_blocks();
        b.finalize(m.target_config());
    }
    cranelift_codegen::verify_function(&ctx.func, m.isa()).map_err(|e| e.to_string())?;
    m.define_function(run, &mut ctx)
        .map_err(|e| e.to_string())?;
    m.clear_context(&mut ctx);
    let object = m.finish().emit().map_err(|e| e.to_string())?;
    if object.is_empty() || object.len() > 1024 * 1024 {
        return Err("E_SEQUENCE_OBJECT_BUDGET".into());
    }
    Ok(object)
}

/// Opt-in x86-64 native object profile. No host allocator; fixed frame backing.
pub(crate) fn emit_growing(source: &str) -> Result<Vec<u8>, String> {
    use cranelift_codegen::ir::MemFlagsData;
    use sequence_native::GrowOp;
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Err("E_SEQUENCE_TARGET".into());
    }
    let p = sequence_native::parse_growing(source)?;
    let mut flags = settings::builder();
    flags.set("is_pic", "true").map_err(|e| e.to_string())?;
    let isa = cranelift_native::builder()
        .map_err(|e| e.to_string())?
        .finish(settings::Flags::new(flags))
        .map_err(|e| e.to_string())?;
    let mut m = ObjectModule::new(
        ObjectBuilder::new(isa, "atto_growing_array", default_libcall_names())
            .map_err(|e| e.to_string())?,
    );
    let mut ps = m.make_signature();
    ps.params.push(AbiParam::new(types::I64));
    let print = m
        .declare_function("atto_sequence_print_i64", Linkage::Import, &ps)
        .map_err(|e| e.to_string())?;
    let mut sig = m.make_signature();
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I32));
    sig.returns.push(AbiParam::new(types::I32));
    let run = m
        .declare_function("atto_growing_array_run", Linkage::Export, &sig)
        .map_err(|e| e.to_string())?;
    let ptr = m.target_config().pointer_type();
    let mut ctx = m.make_context();
    ctx.func.signature = sig;
    let printer = m.declare_func_in_func(print, &mut ctx.func);
    {
        let mut fb = FunctionBuilderContext::new();
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut fb);
        let entry = b.create_block();
        let init = b.create_block();
        let invalid = b.create_block();
        let budget_denied = b.create_block();
        let index_denied = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        let selected = b.block_params(entry)[0];
        let budget = b.block_params(entry)[1];
        let lo = b.ins().icmp_imm_s(IntCC::SignedLessThan, budget, 8);
        let hi = b.ins().icmp_imm_s(IntCC::SignedGreaterThan, budget, 248);
        let bad = b.ins().bor(lo, hi);
        b.ins().brif(bad, invalid, &[], init, &[]);
        b.switch_to_block(invalid);
        let status = b.ins().iconst(types::I32, 12);
        b.ins().return_(&[status]);
        b.switch_to_block(init);
        let budget = b.ins().sextend(types::I64, budget);
        let slot =
            b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 248, 3));
        let cells = b.ins().stack_addr(ptr, slot, 0);
        let meta =
            b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 40, 3));
        let meta = b.ins().stack_addr(ptr, meta, 0);
        let z = b.ins().iconst(types::I64, 0);
        let one = b.ins().iconst(types::I64, 1);
        for j in 0..31 {
            b.ins().store(MemFlagsData::new(), z, cells, j * 8);
        }
        for (off, v) in [(0, z), (8, one), (16, z), (24, one), (32, z)] {
            b.ins().store(MemFlagsData::new(), v, meta, off);
        }
        for op in p.ops {
            let len = b.ins().load(types::I64, MemFlagsData::new(), meta, 0);
            match op {
                GrowOp::Size => {
                    b.ins().call(printer, &[len]);
                }
                GrowOp::Add(v) => {
                    let cap = b.ins().load(types::I64, MemFlagsData::new(), meta, 8);
                    let full = b.ins().icmp(IntCC::Equal, len, cap);
                    let grow = b.create_block();
                    let append = b.create_block();
                    b.ins().brif(full, grow, &[], append, &[]);
                    b.switch_to_block(grow);
                    let used = b.ins().load(types::I64, MemFlagsData::new(), meta, 24);
                    let old = b.ins().load(types::I64, MemFlagsData::new(), meta, 16);
                    let next = b.ins().iadd(cap, cap);
                    let end = b.ins().iadd(used, next);
                    let bytes = b.ins().imul_imm_s(end, 8);
                    let max = b.ins().icmp_imm_s(IntCC::Equal, cap, 16);
                    let over = b.ins().icmp(IntCC::UnsignedGreaterThan, bytes, budget);
                    let backing = b.ins().icmp_imm_s(IntCC::UnsignedGreaterThan, end, 31);
                    let bad = b.ins().bor(max, over);
                    let bad = b.ins().bor(bad, backing);
                    let copy = b.create_block();
                    let loop_b = b.create_block();
                    let move_b = b.create_block();
                    let commit = b.create_block();
                    b.ins().brif(bad, budget_denied, &[], copy, &[]);
                    b.switch_to_block(copy);
                    b.ins().store(MemFlagsData::new(), z, meta, 32);
                    b.ins().jump(loop_b, &[]);
                    b.switch_to_block(loop_b);
                    let j = b.ins().load(types::I64, MemFlagsData::new(), meta, 32);
                    let done = b.ins().icmp(IntCC::Equal, j, cap);
                    b.ins().brif(done, commit, &[], move_b, &[]);
                    b.switch_to_block(move_b);
                    let from = b.ins().iadd(old, j);
                    let from = b.ins().imul_imm_s(from, 8);
                    let from = b.ins().iadd(cells, from);
                    let to = b.ins().iadd(used, j);
                    let to = b.ins().imul_imm_s(to, 8);
                    let to = b.ins().iadd(cells, to);
                    let value = b.ins().load(types::I64, MemFlagsData::new(), from, 0);
                    b.ins().store(MemFlagsData::new(), value, to, 0);
                    b.ins().store(MemFlagsData::new(), z, from, 0);
                    let j = b.ins().iadd_imm_s(j, 1);
                    b.ins().store(MemFlagsData::new(), j, meta, 32);
                    b.ins().jump(loop_b, &[]);
                    b.switch_to_block(commit);
                    b.ins().store(MemFlagsData::new(), used, meta, 16);
                    b.ins().store(MemFlagsData::new(), next, meta, 8);
                    b.ins().store(MemFlagsData::new(), end, meta, 24);
                    b.ins().jump(append, &[]);
                    b.switch_to_block(append);
                    let base = b.ins().load(types::I64, MemFlagsData::new(), meta, 16);
                    let offset = b.ins().iadd(base, len);
                    let offset = b.ins().imul_imm_s(offset, 8);
                    let addr = b.ins().iadd(cells, offset);
                    let value = b.ins().iconst(types::I64, v);
                    b.ins().store(MemFlagsData::new(), value, addr, 0);
                    let nl = b.ins().iadd_imm_s(len, 1);
                    b.ins().store(MemFlagsData::new(), nl, meta, 0);
                }
                GrowOp::Read(i) | GrowOp::Write(i, _) => {
                    let raw = match i {
                        Index::Local => selected,
                        Index::Literal(v) => b.ins().iconst(types::I64, v),
                    };
                    let lo = b.ins().icmp_imm_s(IntCC::SignedLessThan, raw, 0);
                    let hi = b.ins().icmp(IntCC::SignedGreaterThanOrEqual, raw, len);
                    let bad = b.ins().bor(lo, hi);
                    let access = b.create_block();
                    b.ins().brif(bad, index_denied, &[], access, &[]);
                    b.switch_to_block(access);
                    let base = b.ins().load(types::I64, MemFlagsData::new(), meta, 16);
                    let offset = b.ins().iadd(base, raw);
                    let offset = b.ins().imul_imm_s(offset, 8);
                    let addr = b.ins().iadd(cells, offset);
                    if let GrowOp::Write(_, v) = op {
                        let value = b.ins().iconst(types::I64, v);
                        b.ins().store(MemFlagsData::new(), value, addr, 0);
                    } else {
                        let value = b.ins().load(types::I64, MemFlagsData::new(), addr, 0);
                        b.ins().call(printer, &[value]);
                    }
                }
            }
        }
        for j in 0..31 {
            b.ins().store(MemFlagsData::new(), z, cells, j * 8);
        }
        let ok = b.ins().iconst(types::I32, 0);
        b.ins().return_(&[ok]);
        for (block, status) in [(index_denied, 10), (budget_denied, 12)] {
            b.switch_to_block(block);
            for j in 0..31 {
                b.ins().store(MemFlagsData::new(), z, cells, j * 8);
            }
            let e = b.ins().iconst(types::I32, status);
            b.ins().return_(&[e]);
        }
        b.seal_all_blocks();
        b.finalize(m.target_config());
    }
    cranelift_codegen::verify_function(&ctx.func, m.isa()).map_err(|e| e.to_string())?;
    m.define_function(run, &mut ctx)
        .map_err(|e| e.to_string())?;
    m.clear_context(&mut ctx);
    let mut sig = m.make_signature();
    sig.returns.push(AbiParam::new(types::I32));
    let entry = m
        .declare_function("atto_growing_array_closed_main", Linkage::Export, &sig)
        .map_err(|e| e.to_string())?;
    ctx.func.signature = sig;
    let callee = m.declare_func_in_func(run, &mut ctx.func);
    {
        let mut fb = FunctionBuilderContext::new();
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut fb);
        let block = b.create_block();
        b.switch_to_block(block);
        let selected = b.ins().iconst(types::I64, p.selected);
        let budget = b.ins().iconst(types::I32, 248);
        let call = b.ins().call(callee, &[selected, budget]);
        let result = b.inst_results(call)[0];
        b.ins().return_(&[result]);
        b.seal_all_blocks();
        b.finalize(m.target_config());
    }
    cranelift_codegen::verify_function(&ctx.func, m.isa()).map_err(|e| e.to_string())?;
    m.define_function(entry, &mut ctx)
        .map_err(|e| e.to_string())?;
    let object = m.finish().emit().map_err(|e| e.to_string())?;
    if object.is_empty() || object.len() > 1024 * 1024 {
        return Err("E_SEQUENCE_OBJECT_BUDGET".into());
    }
    Ok(object)
}
