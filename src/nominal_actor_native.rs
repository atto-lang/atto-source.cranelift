//! Stateless generic actor callbacks and frozen typed descriptors. The native
//! scheduler owns admission, DATA turns, correlated staging and retirement.
use super::*;
use crate::nominal_frontend::{
    ActorValueShape, CliOp, MAIL_SCHEMA, REPLY_ERROR_SCHEMA, REQUEST_ERROR_SCHEMA,
    SupervisorSelection,
};

pub(super) struct GenericActorImports<T> {
    spawn: T,
    spawn_workers: T,
    request: T,
    stage: T,
    pub(super) await_request: T,
    pub(super) request_result: T,
    stop: T,
    test_step: T,
    test_advance: T,
    test_probe: T,
    test_terminated: T,
    pub(super) await_done: T,
    pub(super) done_result: T,
}
impl GenericActorImports<FuncId> {
    pub(super) fn declare(module: &mut ObjectModule) -> Result<Self, String> {
        let mut import = |symbol, argc| declare(module, symbol, Linkage::Import, argc, &[I32]);
        Ok(Self {
            spawn: import("ores_source_cli_actor_spawn", 4)?,
            spawn_workers: import("ores_source_cli_actor_spawn_under_workers_v1", 4)?,
            request: import("ores_source_cli_actor_request", 3)?,
            stage: import("ores_source_cli_actor_stage_reply", 3)?,
            await_request: import("ores_source_cli_actor_await_request", 2)?,
            request_result: import("ores_source_cli_actor_request_result", 1)?,
            stop: import("ores_source_cli_actor_stop", 1)?,
            test_step: import("atto_test_step", 2)?,
            test_advance: import("atto_test_advance", 1)?,
            test_probe: import("atto_test_probe", 5)?,
            test_terminated: import("atto_test_terminated", 3)?,
            await_done: import("ores_source_cli_actor_await_done", 2)?,
            done_result: import("ores_source_cli_actor_done_result", 0)?,
        })
    }
    pub(super) fn references(
        &self,
        module: &mut ObjectModule,
        ctx: &mut cranelift_codegen::Context,
    ) -> GenericActorImports<FuncRef> {
        let mut r = |id| module.declare_func_in_func(id, &mut ctx.func);
        GenericActorImports {
            spawn: r(self.spawn),
            spawn_workers: r(self.spawn_workers),
            request: r(self.request),
            stage: r(self.stage),
            await_request: r(self.await_request),
            request_result: r(self.request_result),
            stop: r(self.stop),
            test_step: r(self.test_step),
            test_advance: r(self.test_advance),
            test_probe: r(self.test_probe),
            test_terminated: r(self.test_terminated),
            await_done: r(self.await_done),
            done_result: r(self.done_result),
        }
    }
}
impl Lower<'_, '_> {
    pub(super) fn generic_actor_operation(
        &mut self,
        op: CliOp,
        args: Vec<Value>,
    ) -> Result<Value, String> {
        let runtime = self
            .imports
            .generic_actor
            .as_ref()
            .ok_or("E_GENERIC_ACTOR_RUNTIME")?;
        match op {
            CliOp::ActorSpawn(index, selection) => {
                if !args.is_empty() {
                    return Err("E_GENERIC_ACTOR_SPAWN_ARITY".into());
                }
                let function = match selection {
                    SupervisorSelection::Workers => runtime.spawn_workers,
                    SupervisorSelection::InheritedLegacy => runtime.spawn,
                };
                let index = constant(self.builder, index as i64);
                let zero = constant(self.builder, 0);
                Ok(self.http_out(function, vec![index, zero, zero]))
            }
            CliOp::ActorRequest => Ok(self.http_out(runtime.request, args)),
            CliOp::ActorStageReply(schema) => {
                self.cli_checked(runtime.stage, args, schema, REPLY_ERROR_SCHEMA, false)
            }
            CliOp::TestStep { drain } => {
                let mode = constant(self.builder, i64::from(drain));
                Ok(self.http_out(runtime.test_step, vec![mode]))
            }
            CliOp::TestTerminated { required } => {
                let mode = constant(self.builder, i64::from(required));
                Ok(self.http_out(runtime.test_terminated, vec![args[0], mode]))
            }
            CliOp::TestProbe { operation, kind } => {
                let op = constant(self.builder, operation);
                let tag = constant(self.builder, kind);
                let zero = constant(self.builder, 0);
                let slot = args.first().copied().unwrap_or(zero);
                let value = args.get(1).copied().unwrap_or(zero);
                Ok(self.http_out(runtime.test_probe, vec![op, tag, slot, value]))
            }
            CliOp::TestAdvance => {
                let status = call(self.builder, runtime.test_advance, &args[1..]);
                self.cli_success(status);
                Ok(constant(self.builder, 0))
            }
            CliOp::ActorStop => {
                let status = call(self.builder, runtime.stop, &args);
                self.cli_success(status);
                Ok(constant(self.builder, 0))
            }
            _ => Err("E_GENERIC_ACTOR_OPERATION_REQUIRES_CONTINUATION".into()),
        }
    }
    pub(super) fn generic_request_result(&mut self, schema: i64) -> Result<Value, String> {
        let function = self
            .imports
            .generic_actor
            .as_ref()
            .ok_or("E_GENERIC_ACTOR_RUNTIME")?
            .request_result;
        let receipt = self.cli_stack(5);
        let status = call(self.builder, function, &[receipt]);
        self.cli_success(status);
        let kind = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), receipt, 0);
        let success = self.builder.create_block();
        let error = self.builder.create_block();
        let join = self.builder.create_block();
        self.builder.append_block_param(join, I64);
        let valid = self.builder.ins().icmp_imm_s(IntCC::Equal, kind, 1);
        self.builder.ins().brif(valid, success, &[], error, &[]);
        self.builder.switch_to_block(success);
        self.builder.seal_block(success);
        let value = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), receipt, 8);
        let result = self.allocate_record(schema, 0, &[kind, value])?;
        self.builder.ins().jump(join, &[BlockArg::Value(result)]);
        self.builder.switch_to_block(error);
        self.builder.seal_block(error);
        zero_guard(self.builder, kind, self.fail);
        let phase = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), receipt, 16);
        let valid_low = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::UnsignedGreaterThanOrEqual, phase, 1);
        let valid_high = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::UnsignedLessThanOrEqual, phase, 2);
        let valid = self.builder.ins().band(valid_low, valid_high);
        guard(self.builder, valid, self.fail);
        let code = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), receipt, 24);
        let message = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), receipt, 32);
        one_guard(self.builder, message, self.fail);
        let error = self.allocate_record(REQUEST_ERROR_SCHEMA, 0, &[phase, code, message])?;
        let result = self.allocate_record(schema, 0, &[kind, error])?;
        self.builder.ins().jump(join, &[BlockArg::Value(result)]);
        self.builder.switch_to_block(join);
        self.builder.seal_block(join);
        Ok(self.builder.block_params(join)[0])
    }
}

fn receive_wrapper(
    module: &mut ObjectModule,
    imports: &Imports<FuncId>,
    graph: &FunctionGraph<'_>,
    program: &Program,
    actor: usize,
) -> Result<FuncId, String> {
    let signature = &program.actors[actor];
    let function = graph.ids[signature.function].ok_or("E_GENERIC_ACTOR_BODY")?;
    let id = declare(
        module,
        &format!("atto_generic_actor_receive_{actor}"),
        Linkage::Local,
        4,
        &[I64],
    )?;
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(id)
        .signature
        .clone();
    let refs = imports.references(module, &mut ctx);
    let function = module.declare_func_in_func(function, &mut ctx.func);
    let mut fbctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = b.create_block();
    let fail = b.create_block();
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    b.seal_block(entry);
    let args = b.block_params(entry).to_vec();
    one_guard(&mut b, args[1], fail);
    one_guard(&mut b, args[2], fail);
    one_guard(&mut b, args[3], fail);
    let slot = b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 16, 3));
    let fields = b.ins().stack_addr(I64, slot, 0);
    b.ins().store(MemFlagsData::new(), args[1], fields, 0);
    b.ins().store(MemFlagsData::new(), args[2], fields, 8);
    let schema = constant(&mut b, MAIL_SCHEMA);
    let count = constant(&mut b, 2);
    let mail = call(&mut b, refs.new, &[schema, count, fields]);
    one_guard(&mut b, mail, fail);
    let depth = constant(&mut b, 0);
    let arrays = if refs.arrays.is_some() {
        let slot = b.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            ARRAY_CONTEXT_BYTES as u32,
            3,
        ));
        let context = b.ins().stack_addr(I64, slot, 0);
        init_array_context(&mut b, context);
        Some(context)
    } else {
        None
    };
    let mut actuals = vec![depth];
    actuals.extend(arrays);
    actuals.push(mail);
    let invocation = b.ins().call(function, &actuals);
    let result = b.inst_results(invocation)[0];
    let status = b.inst_results(invocation)[1];
    if let (Some(arrays), Some(context)) = (&refs.arrays, arrays) {
        close_arrays(&mut b, arrays, context);
    }
    zero_guard(&mut b, status, fail);
    if signature.unary {
        b.ins().store(MemFlagsData::new(), result, args[3], 0);
    }
    let completed = constant(&mut b, 2);
    b.ins().return_(&[completed]);
    b.switch_to_block(fail);
    b.seal_block(fail);
    let failed = constant(&mut b, 0);
    b.ins().return_(&[failed]);
    b.finalize(module.target_config());
    module
        .define_function(id, &mut ctx)
        .map_err(|e| e.to_string())?;
    Ok(id)
}
fn store_shape(b: &mut FunctionBuilder<'_>, out: Value, offset: i32, shape: ActorValueShape) {
    for (field, value) in [
        (0, shape.schema),
        (8, shape.fields as i64),
        (16, shape.text_mask as i64),
        (24, shape.bool_mask as i64),
    ] {
        let value = constant(b, value);
        b.ins()
            .store(MemFlagsData::new(), value, out, offset + field);
    }
    let kind = b.ins().iconst(I32, shape.kind as i64);
    let zero = b.ins().iconst(I32, 0);
    b.ins().store(MemFlagsData::new(), kind, out, offset + 32);
    b.ins().store(MemFlagsData::new(), zero, out, offset + 36);
}
pub(super) fn emit_descriptors(
    module: &mut ObjectModule,
    imports: &Imports<FuncId>,
    graph: &FunctionGraph<'_>,
    program: &Program,
) -> Result<(), String> {
    const SIZE: i64 = 152;
    if program.actors.is_empty() || program.actors.len() > 256 {
        return Err("E_GENERIC_ACTOR_DESCRIPTOR_LIMIT".into());
    }
    let mut descriptors = Vec::new();
    // General actors have a table of their own.
    for (index, actor) in program
        .actors
        .iter()
        .enumerate()
        .filter(|(_, actor)| actor.mail.is_none())
    {
        if actor.generic.is_none() {
            return Err("E_GENERIC_ACTOR_DESCRIPTOR".into());
        }
        let receive = receive_wrapper(module, imports, graph, program, index)?;
        let data = module
            .declare_data(
                &format!("atto_generic_actor_name_{index}"),
                Linkage::Local,
                false,
                false,
            )
            .map_err(|e| e.to_string())?;
        let mut description = DataDescription::new();
        description.define(actor.name.as_bytes().to_vec().into_boxed_slice());
        module
            .define_data(data, &description)
            .map_err(|e| e.to_string())?;
        descriptors.push((actor, data, receive));
    }
    let count = declare(
        module,
        "oreslang_source_actor_count_v1",
        Linkage::Export,
        0,
        &[I64],
    )?;
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(count)
        .signature
        .clone();
    let mut fbctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = b.create_block();
    b.switch_to_block(entry);
    b.seal_block(entry);
    let count_value = constant(&mut b, descriptors.len() as i64);
    b.ins().return_(&[count_value]);
    b.finalize(module.target_config());
    module
        .define_function(count, &mut ctx)
        .map_err(|e| e.to_string())?;
    let id = declare(
        module,
        "oreslang_source_actor_descriptor_v1",
        Linkage::Export,
        3,
        &[I32],
    )?;
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(id)
        .signature
        .clone();
    let refs = descriptors
        .iter()
        .map(|(_, data, receive)| {
            (
                module.declare_data_in_func(*data, &mut ctx.func),
                module.declare_func_in_func(*receive, &mut ctx.func),
            )
        })
        .collect::<Vec<_>>();
    let mut fbctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = b.create_block();
    let fail = b.create_block();
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    b.seal_block(entry);
    let args = b.block_params(entry).to_vec();
    let size = b.ins().icmp_imm_s(IntCC::Equal, args[1], SIZE);
    let out = b.ins().icmp_imm_s(IntCC::NotEqual, args[2], 0);
    let valid = b.ins().band(size, out);
    guard(&mut b, valid, fail);
    for (index, ((actor, _, _), (data, receive))) in descriptors.iter().zip(refs).enumerate() {
        let selected = b.ins().icmp_imm_s(IntCC::Equal, args[0], index as i64);
        let write = b.create_block();
        let next = b.create_block();
        b.ins().brif(selected, write, &[], next, &[]);
        b.switch_to_block(write);
        b.seal_block(write);
        for (off, value) in [
            (0, 1),
            (4, SIZE),
            (104, i64::from(actor.unary)),
            (108, i64::from(actor.serial)),
        ] {
            let value = b.ins().iconst(I32, value);
            b.ins().store(MemFlagsData::new(), value, args[2], off);
        }
        let name = b.ins().symbol_value(I64, data);
        let bytes = constant(&mut b, actor.name.len() as i64);
        let receive = b.ins().func_addr(I64, receive);
        let zero = constant(&mut b, 0);
        for (off, value) in [
            (8, name),
            (16, bytes),
            (112, zero),
            (120, zero),
            (128, receive),
            (136, zero),
            (144, zero),
        ] {
            b.ins().store(MemFlagsData::new(), value, args[2], off);
        }
        let shape = actor.generic.as_ref().unwrap();
        store_shape(
            &mut b,
            args[2],
            24,
            shape.payload_shape.ok_or("E_GENERIC_ACTOR_V2_REQUIRED")?,
        );
        store_shape(
            &mut b,
            args[2],
            64,
            shape.reply_shape.ok_or("E_GENERIC_ACTOR_V2_REQUIRED")?,
        );
        let success = b.ins().iconst(I32, 1);
        b.ins().return_(&[success]);
        b.switch_to_block(next);
        b.seal_block(next);
    }
    b.ins().jump(fail, &[]);
    b.switch_to_block(fail);
    b.seal_block(fail);
    let denied = b.ins().iconst(I32, 0);
    b.ins().return_(&[denied]);
    b.finalize(module.target_config());
    module
        .define_function(id, &mut ctx)
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) struct TaskImports<T> {
    spawn: T,
    pub(super) storage: T,
    pub(super) capture: T,
    pub(super) await_task: T,
    pub(super) result: T,
}
impl TaskImports<FuncId> {
    pub(super) fn declare(module: &mut ObjectModule) -> Result<Self, String> {
        let mut import = |symbol, argc| declare(module, symbol, Linkage::Import, argc, &[I32]);
        Ok(Self {
            spawn: import("ores_source_cli_task_spawn", 9)?,
            storage: import("ores_source_cli_task_storage", 4)?,
            capture: import("ores_source_cli_task_capture", 3)?,
            await_task: import("ores_source_cli_task_await", 2)?,
            result: import("ores_source_cli_task_result", 2)?,
        })
    }
    pub(super) fn references(
        &self,
        module: &mut ObjectModule,
        ctx: &mut cranelift_codegen::Context,
    ) -> TaskImports<FuncRef> {
        let mut r = |id| module.declare_func_in_func(id, &mut ctx.func);
        TaskImports {
            spawn: r(self.spawn),
            storage: r(self.storage),
            capture: r(self.capture),
            await_task: r(self.await_task),
            result: r(self.result),
        }
    }
}
impl Lower<'_, '_> {
    pub(super) fn task_spawn(
        &mut self,
        index: usize,
        shape: ActorValueShape,
        actor_mask: u64,
        text_mask: u64,
        captures: &[Guest],
    ) -> Result<Value, String> {
        let mut values = Vec::new();
        for capture in captures {
            values.push(self.expression(capture)?);
        }
        let (init, resume, retire) = *self.task_callbacks.get(&index).ok_or("E_TASK_CALLBACK")?;
        let function = self.imports.task.as_ref().ok_or("E_TASK_RUNTIME")?.spawn;
        let init = self.builder.ins().func_addr(I64, init);
        let resume = self.builder.ins().func_addr(I64, resume);
        let retire = self.builder.ins().func_addr(I64, retire);
        let operands = if values.is_empty() {
            constant(self.builder, 0)
        } else {
            self.cli_stack_values(&values)
        };
        let count = constant(self.builder, values.len() as i64);
        let actor_mask = constant(self.builder, actor_mask as i64);
        let text_mask = constant(self.builder, text_mask as i64);
        let shape_slot = self.cli_stack(5);
        store_shape(self.builder, shape_slot, 0, shape);
        Ok(self.http_out(
            function,
            vec![
                init, resume, retire, operands, count, actor_mask, text_mask, shape_slot,
            ],
        ))
    }
}
