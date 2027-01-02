//! Native threads (atto-spec chapter 30). Each entry function gets code that
//! runs on the new thread: it opens the thread's own array table, takes the
//! argument, calls the function and hands over the result.
use super::*;
use crate::nominal_frontend::CliOp;
use cranelift_module::DataId;

const RETURNED: i64 = 0;
const PANICKED: i64 = 1;
/// `AttoSourceThreadDescriptorV1`: the code, then the two layouts.
const DESCRIPTOR_BYTES: usize = 88;
const ARGUMENT: usize = 8;
const RESULT: usize = 48;
/// A call is taken to need 4096 bytes, as a shift, when the depth limit is fitted
/// to a small stack. The thread's own frames need the reserved bytes.
const CALL_BYTES_LOG2: i64 = 12;
const RESERVED_BYTES: i64 = 64 * 1024;

pub(super) fn declare_descriptors(
    module: &mut ObjectModule,
    program: &Program,
) -> Result<Vec<DataId>, String> {
    (0..program.threads.len())
        .map(|index| {
            module
                .declare_data(
                    &format!("atto_thread_descriptor_{index}"),
                    Linkage::Local,
                    false,
                    false,
                )
                .map_err(|e| e.to_string())
        })
        .collect()
}
pub(super) fn emit_entries(
    module: &mut ObjectModule,
    imports: &Imports<FuncId>,
    graph: &FunctionGraph<'_>,
) -> Result<(), String> {
    for (index, thread) in graph.program.threads.iter().enumerate() {
        let guest = graph.ids[thread.function].ok_or("E_THREAD_ENTRY")?;
        let entry = emit_entry(module, imports, graph, index, guest)?;
        let mut bytes = vec![0; DESCRIPTOR_BYTES];
        let mut desc = DataDescription::new();
        for (offset, layout) in [(ARGUMENT, &thread.argument), (RESULT, &thread.result)] {
            actor_v2::fill_layout(&mut bytes, offset, layout);
        }
        desc.set_align(8);
        desc.define(bytes.into_boxed_slice());
        for (offset, layout) in [(ARGUMENT, &thread.argument), (RESULT, &thread.result)] {
            let data = *graph.layouts.get(layout).ok_or("E_THREAD_LAYOUT")?;
            actor_v2::reloc_layout(module, &mut desc, offset as u32, data);
        }
        let entry = module.declare_func_in_data(entry, &mut desc);
        desc.write_function_addr(0, entry);
        module
            .define_data(graph.threads[index], &desc)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
fn emit_entry(
    module: &mut ObjectModule,
    imports: &Imports<FuncId>,
    graph: &FunctionGraph<'_>,
    index: usize,
    guest: FuncId,
) -> Result<FuncId, String> {
    let id = declare(
        module,
        &format!("atto_thread_entry_{index}"),
        Linkage::Local,
        2,
        &[I32],
    )?;
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(id)
        .signature
        .clone();
    let refs = imports.references(module, &mut ctx);
    let access = graph
        .array_access
        .ok_or("E_THREAD_ARRAY_ACCESS")?
        .references(module, &mut ctx);
    let guest = module.declare_func_in_func(guest, &mut ctx.func);
    let runtime = refs.nio.as_ref().ok_or("E_THREAD_RUNTIME")?;
    let arrays = refs.arrays.as_ref().ok_or("E_THREAD_ARRAY_ABI")?;
    let mut fbctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = b.create_block();
    let close = b.create_block();
    b.append_block_param(close, I32);
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    b.seal_block(entry);
    let (thread, stack) = (b.block_params(entry)[0], b.block_params(entry)[1]);
    let mut words = |bytes: i32| {
        let slot = b.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            bytes as u32,
            3,
        ));
        b.ins().stack_addr(I64, slot, 0)
    };
    let context = words(ARRAY_CONTEXT_BYTES);
    let table = words(40);
    let out = words(8);
    init_array_context(&mut b, context);
    access.store(&mut b, context, table);
    // A small stack holds fewer calls, so the thread starts further down.
    let room = b.ins().iadd_imm_s(stack, -RESERVED_BYTES);
    let calls = b.ins().ushr_imm_u(room, CALL_BYTES_LOG2);
    let limit = constant(&mut b, MAX_NATIVE_CALL_DEPTH);
    let fits = b.ins().icmp(IntCC::UnsignedLessThan, calls, limit);
    let calls = b.ins().select(fits, calls, limit);
    let depth = b.ins().isub(limit, calls);

    let panicked = b.ins().iconst(I32, PANICKED);
    let next = |b: &mut FunctionBuilder<'_>, ok: Value, status: Value| {
        let following = b.create_block();
        b.ins()
            .brif(ok, following, &[], close, &[BlockArg::Value(status)]);
        b.switch_to_block(following);
        b.seal_block(following);
    };
    let status = call(&mut b, runtime.thread_argument, &[thread, table, out]);
    let taken = b.ins().icmp_imm_s(IntCC::Equal, status, 1);
    next(&mut b, taken, panicked);
    let argument = b.ins().load(I64, MemFlagsData::new(), out, 0);
    let invocation = b.ins().call(guest, &[depth, context, argument]);
    let value = b.inst_results(invocation)[0];
    let status = b.inst_results(invocation)[1];
    let returned = b.ins().icmp_imm_s(IntCC::Equal, status, RETURNED);
    next(&mut b, returned, status);
    let status = call(&mut b, runtime.thread_return, &[thread, table, value]);
    let kept = b.ins().icmp_imm_s(IntCC::Equal, status, 1);
    next(&mut b, kept, panicked);
    let returned = b.ins().iconst(I32, RETURNED);
    b.ins().jump(close, &[BlockArg::Value(returned)]);
    b.switch_to_block(close);
    b.seal_block(close);
    let status = b.block_params(close)[0];
    close_arrays(&mut b, arrays, context);
    b.ins().return_(&[status]);
    b.finalize(module.target_config());
    module
        .define_function(id, &mut ctx)
        .map_err(|e| e.to_string())?;
    Ok(id)
}
impl Lower<'_, '_> {
    pub(super) fn thread_operation(
        &mut self,
        op: CliOp,
        args: Vec<Value>,
    ) -> Result<Value, String> {
        let runtime = self.imports.nio.as_ref().ok_or("E_THREAD_RUNTIME")?;
        let (create, run) = (runtime.thread_create, runtime.thread_run);
        match op {
            CliOp::ThreadCreate(index, given) => {
                let descriptor = *self
                    .value_layouts
                    .threads
                    .get(index)
                    .ok_or("E_THREAD_DESCRIPTOR")?;
                let descriptor = self.builder.ins().symbol_value(I64, descriptor);
                let access = self.value_access()?;
                let zero = constant(self.builder, 0);
                let mut args = args.into_iter();
                let argument = args.next().ok_or("E_THREAD_CREATE_ARITY")?;
                let mut option = |bit| {
                    if given & bit == 0 {
                        Ok(zero)
                    } else {
                        args.next().ok_or("E_THREAD_CREATE_ARITY")
                    }
                };
                let (name, stack_size) = (option(1)?, option(2)?);
                let given = constant(self.builder, given);
                Ok(self.http_out(
                    create,
                    vec![descriptor, access, argument, given, name, stack_size],
                ))
            }
            CliOp::ThreadRun => {
                let out = self.cli_stack(1);
                let error = self.cli_stack(2);
                let args = [args.as_slice(), &[out, error]].concat();
                let status = call(self.builder, run, &args);
                self.receipt_status(status, error)?;
                Ok(self.builder.ins().load(I64, MemFlagsData::new(), out, 0))
            }
            CliOp::ThreadRunResult(schema) => self.cli_checked(
                run,
                args,
                schema,
                crate::nominal_frontend::ERROR_SCHEMA,
                true,
            ),
            _ => Err("E_THREAD_OPERATION".into()),
        }
    }
}
