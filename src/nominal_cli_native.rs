//! Native CLI provider calls. Source owns selection arms, typed sums, SQL,
//! data and output; the runtime owns checked descriptor capabilities.
use super::*;
use crate::nominal_frontend::{CliOp, DB_ERROR_SCHEMA, IO_ERROR_SCHEMA};

macro_rules! cli_imports {
    ($($field:ident: $symbol:literal, $argc:literal;)+) => {
        pub(super) struct CliImports<T> { $(pub(super) $field: T,)+ pub(super) get_text:T, pub(super) set_scalar:T }
        impl CliImports<FuncId> {
            pub(super) fn declare(module: &mut ObjectModule) -> Result<Self,String> {
                Ok(Self { $($field: declare(module, $symbol, Linkage::Import, $argc, &[I32])?,)+ get_text: declare(module,"ores_record_get_text",Linkage::Import,3,&[I64])?, set_scalar: declare(module,"ores_record_set_scalar",Linkage::Import,4,&[I64])? })
            }
            pub(super) fn references(&self, module: &mut ObjectModule, ctx: &mut cranelift_codegen::Context) -> CliImports<FuncRef> {
                CliImports { $($field: module.declare_func_in_func(self.$field, &mut ctx.func),)+ get_text:module.declare_func_in_func(self.get_text,&mut ctx.func), set_scalar:module.declare_func_in_func(self.set_scalar,&mut ctx.func) }
            }
        }
    }
}
cli_imports! {
    root_storage: "ores_source_root_storage", 4;
    set_exit_code: "ores_source_root_set_exit_code", 1;
    scratch_begin: "ores_source_root_scratch_begin", 1;
    scratch_end: "ores_source_root_scratch_end", 1;
    root_error: "ores_source_root_uncaught_error", 2;
    frame_push: "ores_source_cli_frame_push", 2;
    frame_pop: "ores_source_cli_frame_pop", 2;
    cleanup_state: "ores_source_cli_cleanup_state", 1;
    cleanup_running: "ores_source_cli_cleanup_running", 1;
    cleanup_failed: "ores_source_cli_cleanup_failed", 1;
    panicked: "ores_source_cli_panicked", 1;
    args_count: "ores_source_cli_args_count", 1;
    arg: "ores_source_cli_arg", 2;
    stdin: "ores_source_cli_stdin", 1;
    tail_open: "ores_source_cli_tail_open", 4;
    tail_initial_count: "ores_source_cli_tail_initial_count", 2;
    tail_initial_at: "ores_source_cli_tail_initial_at", 3;
    tail_initial_release: "ores_source_cli_tail_initial_release", 1;
    tail_close: "ores_source_cli_tail_close", 2;
    plan: "ores_source_cli_select_plan", 3;
    plan_close: "ores_source_cli_select_plan_close", 1;
    read: "ores_source_cli_read_line", 2;
    try_read: "ores_source_cli_try_read_line", 3;
    select: "ores_source_cli_select_line", 2;
    select_once: "ores_source_cli_select_once", 4;
    line_result: "ores_source_cli_line_result", 1;
    write: "ores_source_cli_write", 4;
    write_result: "ores_source_cli_write_result", 1;
    take_operation_failure: "ores_source_cli_take_operation_failure", 1;
    sqlite_open: "ores_source_cli_sqlite_open_readonly", 3;
    prepare: "ores_source_cli_sqlite_prepare", 4;
    bind_text: "ores_source_cli_sqlite_bind_text", 4;
    step: "ores_source_cli_sqlite_step", 3;
    column_text: "ores_source_cli_sqlite_column_text", 4;
    statement_close: "ores_source_cli_sqlite_statement_close", 2;
    connection_close: "ores_source_cli_sqlite_connection_close", 2;
    retain_flat: "ores_record_retain_flat", 5;
    retire_flat: "ores_record_region_retire_flat", 2;
}
impl Lower<'_, '_> {
    pub(super) fn begin_cli_iteration(&mut self) -> Result<Value, String> {
        let runtime = self.imports.cli.as_ref().ok_or("E_CLI_RUNTIME")?;
        let begin = runtime.scratch_begin;
        let arrays = self.array_context.ok_or("E_CLI_SNAPSHOT_ARRAY_CONTEXT")?;
        let context = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), arrays, ARRAY_CLI_ROOT);
        let flag = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), arrays, ARRAY_CLI_SCRATCH);
        one_guard(self.builder, context, self.fail);
        one_guard(self.builder, flag, self.fail);
        let active = self.builder.ins().load(I64, MemFlagsData::new(), flag, 0);
        let existing = self.builder.create_block();
        let fresh = self.builder.create_block();
        let merge = self.builder.create_block();
        self.builder.append_block_param(merge, I64);
        self.builder.ins().brif(active, existing, &[], fresh, &[]);
        self.builder.switch_to_block(existing);
        self.builder.seal_block(existing);
        let zero = constant(self.builder, 0);
        self.builder.ins().jump(merge, &[BlockArg::Value(zero)]);
        self.builder.switch_to_block(fresh);
        self.builder.seal_block(fresh);
        let status = call(self.builder, begin, &[context]);
        self.cli_success(status);
        http_program::begin_array_scratch(self.builder, arrays, self.fail);
        let one = constant(self.builder, 1);
        self.builder.ins().store(MemFlagsData::new(), one, flag, 0);
        self.builder.ins().jump(merge, &[BlockArg::Value(one)]);
        self.builder.switch_to_block(merge);
        self.builder.seal_block(merge);
        Ok(self.builder.block_params(merge)[0])
    }
    pub(super) fn end_cli_iteration(&mut self, owned: Value) -> Result<(), String> {
        let runtime = self.imports.cli.as_ref().ok_or("E_CLI_RUNTIME")?;
        let end = runtime.scratch_end;
        let arrays = self.array_context.ok_or("E_CLI_SNAPSHOT_ARRAY_CONTEXT")?;
        let retire = self.builder.create_block();
        let done = self.builder.create_block();
        self.builder.ins().brif(owned, retire, &[], done, &[]);
        self.builder.switch_to_block(retire);
        self.builder.seal_block(retire);
        let context = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), arrays, ARRAY_CLI_ROOT);
        let flag = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), arrays, ARRAY_CLI_SCRATCH);
        http_program::end_array_scratch(
            self.builder,
            self.imports.arrays.as_ref().ok_or("E_NOMINAL_ARRAY_ABI")?,
            arrays,
        );
        let status = call(self.builder, end, &[context]);
        self.cli_success(status);
        let zero = constant(self.builder, 0);
        self.builder.ins().store(MemFlagsData::new(), zero, flag, 0);
        self.builder.ins().jump(done, &[]);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        Ok(())
    }
    pub(super) fn flat_array_write(
        &mut self,
        shape: FlatShape,
        array: &Guest,
        index: Option<&Guest>,
        element: &Guest,
    ) -> Result<Value, String> {
        let array = self.expression(array)?;
        let index = index.map(|index| self.expression(index)).transpose()?;
        let element = self.expression(element)?;
        let (region, token) = self.array_handle(array)?;
        if let Some(index) = index {
            let count = self.array_size(array)?;
            let valid = self
                .builder
                .ins()
                .icmp(IntCC::UnsignedLessThan, index, count);
            guard(self.builder, valid, self.fail);
        }
        let arrays = self.imports.arrays.as_ref().ok_or("E_NOMINAL_ARRAY_ABI")?;
        let add = arrays.add;
        let set = arrays.set;
        let cli = self
            .imports
            .cli
            .as_ref()
            .map(|cli| (cli.retain_flat, cli.retire_flat));
        if let Some((retain, retire)) = cli {
            let context = self.array_context.ok_or("E_NOMINAL_ARRAY_CONTEXT")?;
            let active =
                self.builder
                    .ins()
                    .load(I64, MemFlagsData::new(), context, ARRAY_SCRATCH_ACTIVE);
            let generation = self.builder.ins().ushr_imm_s(array, ARRAY_SLOT_BITS);
            let first = self.builder.ins().load(
                I64,
                MemFlagsData::new(),
                context,
                ARRAY_SCRATCH_GENERATION,
            );
            let older = self
                .builder
                .ins()
                .icmp(IntCC::UnsignedLessThan, generation, first);
            let active = self.builder.ins().icmp_imm_s(IntCC::NotEqual, active, 0);
            let persistent = self.builder.ins().band(older, active);
            let promote = self.builder.create_block();
            let ordinary = self.builder.create_block();
            let done = self.builder.create_block();
            self.builder
                .ins()
                .brif(persistent, promote, &[], ordinary, &[]);
            self.builder.switch_to_block(promote);
            self.builder.seal_block(promote);
            let schema = constant(self.builder, shape.schema);
            let count = constant(self.builder, shape.fields as i64);
            let text = constant(self.builder, shape.text_mask as i64);
            let out = self.cli_stack(1);
            let status = call(self.builder, retain, &[element, schema, count, text, out]);
            self.cli_success(status);
            let retained = self.builder.ins().load(I64, MemFlagsData::new(), out, 0);
            if let Some(index) = index {
                let old = self.array_read(array, index)?;
                self.builder.ins().call(
                    set.ok_or("E_NOMINAL_ARRAY_SET_ABI")?,
                    &[region, token, index, retained],
                );
                let status = call(self.builder, retire, &[old, schema]);
                self.cli_success(status);
            } else {
                let status = call(self.builder, add, &[region, token, retained]);
                let success = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 0);
                let rollback = self.builder.create_block();
                let admitted = self.builder.create_block();
                self.builder
                    .ins()
                    .brif(success, admitted, &[], rollback, &[]);
                self.builder.switch_to_block(rollback);
                self.builder.seal_block(rollback);
                let status = call(self.builder, retire, &[retained, schema]);
                self.cli_success(status);
                self.builder.ins().jump(self.fail, &[]);
                self.builder.switch_to_block(admitted);
                self.builder.seal_block(admitted);
            }
            self.builder.ins().jump(done, &[]);
            self.builder.switch_to_block(ordinary);
            self.builder.seal_block(ordinary);
            self.write_flat_array_slot(region, token, index, element, add, set)?;
            self.builder.ins().jump(done, &[]);
            self.builder.switch_to_block(done);
            self.builder.seal_block(done);
        } else {
            self.writable_array(array)?;
            self.write_flat_array_slot(region, token, index, element, add, set)?;
        }
        Ok(constant(self.builder, 0))
    }
    fn write_flat_array_slot(
        &mut self,
        region: Value,
        token: Value,
        index: Option<Value>,
        element: Value,
        add: FuncRef,
        set: Option<FuncRef>,
    ) -> Result<(), String> {
        if let Some(index) = index {
            self.builder.ins().call(
                set.ok_or("E_NOMINAL_ARRAY_SET_ABI")?,
                &[region, token, index, element],
            );
        } else {
            let status = call(self.builder, add, &[region, token, element]);
            zero_guard(self.builder, status, self.fail);
        }
        Ok(())
    }
    pub(super) fn cli_success(&mut self, status: Value) {
        let ok = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 1);
        guard(self.builder, ok, self.fail);
    }
    pub(super) fn cli_stack(&mut self, words: usize) -> Value {
        let slot = self.builder.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            (words * 8) as u32,
            3,
        ));
        let address = self.builder.ins().stack_addr(I64, slot, 0);
        let zero = constant(self.builder, 0);
        for i in 0..words {
            self.builder
                .ins()
                .store(MemFlagsData::new(), zero, address, (i * 8) as i32);
        }
        address
    }
    pub(super) fn cli_stack_values(&mut self, values: &[Value]) -> Value {
        let ptr = self.cli_stack(values.len());
        for (i, value) in values.iter().enumerate() {
            self.builder
                .ins()
                .store(MemFlagsData::new(), *value, ptr, (i * 8) as i32);
        }
        ptr
    }
    pub(super) fn cli_error(
        &mut self,
        schema: i64,
        error: Value,
        offset: i32,
    ) -> Result<Value, String> {
        let code = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), error, offset);
        let msg = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), error, offset + 8);
        one_guard(self.builder, msg, self.fail);
        if schema == crate::nominal_frontend::ERROR_SCHEMA {
            return self.published_error(code, msg);
        }
        self.allocate_record(schema, 0, &[code, msg])
    }
    pub(super) fn cli_trapped_error(&mut self) -> Result<Value, String> {
        let function = self
            .imports
            .cli
            .as_ref()
            .ok_or("E_CLI_RUNTIME")?
            .take_operation_failure;
        let receipt = self.cli_stack(2);
        let status = call(self.builder, function, &[receipt]);
        let valid = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::UnsignedLessThanOrEqual, status, 1);
        guard(self.builder, valid, self.fail);
        let present = self.builder.create_block();
        let absent = self.builder.create_block();
        let join = self.builder.create_block();
        self.builder.append_block_param(join, I64);
        let has_error = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 1);
        self.builder
            .ins()
            .brif(has_error, present, &[], absent, &[]);
        self.builder.switch_to_block(present);
        self.builder.seal_block(present);
        let error = self.cli_error(crate::nominal_frontend::ERROR_SCHEMA, receipt, 0)?;
        self.builder.ins().jump(join, &[BlockArg::Value(error)]);
        self.builder.switch_to_block(absent);
        self.builder.seal_block(absent);
        let code = constant(self.builder, 1);
        let message = self.expression(&Guest::Text("source callable failed".into()))?;
        let error =
            self.allocate_record(crate::nominal_frontend::ERROR_SCHEMA, 0, &[code, message])?;
        self.builder.ins().jump(join, &[BlockArg::Value(error)]);
        self.builder.switch_to_block(join);
        self.builder.seal_block(join);
        Ok(self.builder.block_params(join)[0])
    }
    pub(super) fn cli_checked(
        &mut self,
        function: FuncRef,
        mut args: Vec<Value>,
        schema: i64,
        error_schema: i64,
        has_out: bool,
    ) -> Result<Value, String> {
        let out = self.cli_stack(1);
        let error = self.cli_stack(2);
        if has_out {
            args.push(out);
        }
        args.push(error);
        let status = call(self.builder, function, &args);
        let success = self.builder.create_block();
        let failure = self.builder.create_block();
        let join = self.builder.create_block();
        self.builder.append_block_param(join, I64);
        let valid = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 1);
        self.builder.ins().brif(valid, success, &[], failure, &[]);
        self.builder.switch_to_block(success);
        self.builder.seal_block(success);
        let tag = constant(self.builder, 1);
        let payload = if has_out {
            self.builder.ins().load(I64, MemFlagsData::new(), out, 0)
        } else {
            tag
        };
        let result = self.allocate_record(schema, 0, &[tag, payload])?;
        self.builder.ins().jump(join, &[BlockArg::Value(result)]);
        self.builder.switch_to_block(failure);
        self.builder.seal_block(failure);
        // `trap!` observes a thrown error only. A raised one keeps going.
        if error_schema == crate::nominal_frontend::ERROR_SCHEMA {
            let caught = self.builder.create_block();
            let other = self.builder.create_block();
            let admitted = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 2);
            self.builder.ins().brif(admitted, caught, &[], other, &[]);
            self.builder.switch_to_block(other);
            self.builder.seal_block(other);
            let raised = self.builder.create_block();
            let is_raised = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 3);
            self.builder
                .ins()
                .brif(is_raised, raised, &[], self.fail, &[]);
            self.builder.switch_to_block(raised);
            self.builder.seal_block(raised);
            let payload = self.cli_error(error_schema, error, 0)?;
            self.raise(payload);
            self.builder.switch_to_block(caught);
            self.builder.seal_block(caught);
        } else {
            let admitted = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 2);
            guard(self.builder, admitted, self.fail);
        }
        let payload = self.cli_error(error_schema, error, 0)?;
        let tag = constant(self.builder, 0);
        let result = self.allocate_record(schema, 0, &[tag, payload])?;
        self.builder.ins().jump(join, &[BlockArg::Value(result)]);
        self.builder.switch_to_block(join);
        self.builder.seal_block(join);
        Ok(self.builder.block_params(join)[0])
    }
    pub(super) fn cli_line_result(
        &mut self,
        result_schema: i64,
        option_schema: i64,
    ) -> Result<(Value, Value), String> {
        let function = self
            .imports
            .cli
            .as_ref()
            .ok_or("E_CLI_RUNTIME")?
            .line_result;
        let receipt = self.cli_stack(5);
        let status = call(self.builder, function, &[receipt]);
        self.cli_success(status);
        self.materialize_line_receipt(result_schema, option_schema, receipt)
    }
    fn materialize_line_receipt(
        &mut self,
        result_schema: i64,
        option_schema: i64,
        receipt: Value,
    ) -> Result<(Value, Value), String> {
        let ordinal = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), receipt, 0);
        let kind = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), receipt, 8);
        let good = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::UnsignedLessThanOrEqual, kind, 1);
        let success = self.builder.create_block();
        let failure = self.builder.create_block();
        let join = self.builder.create_block();
        self.builder.append_block_param(join, I64);
        self.builder.ins().brif(good, success, &[], failure, &[]);
        self.builder.switch_to_block(success);
        self.builder.seal_block(success);
        let text = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), receipt, 16);
        let option = self.allocate_record(option_schema, 0, &[kind, text])?;
        let tag = constant(self.builder, 1);
        let result = self.allocate_record(result_schema, 0, &[tag, option])?;
        self.builder.ins().jump(join, &[BlockArg::Value(result)]);
        self.builder.switch_to_block(failure);
        self.builder.seal_block(failure);
        let valid = self.builder.ins().icmp_imm_s(IntCC::Equal, kind, 2);
        guard(self.builder, valid, self.fail);
        let error = self.cli_error(IO_ERROR_SCHEMA, receipt, 24)?;
        let tag = constant(self.builder, 0);
        let result = self.allocate_record(result_schema, 0, &[tag, error])?;
        self.builder.ins().jump(join, &[BlockArg::Value(result)]);
        self.builder.switch_to_block(join);
        self.builder.seal_block(join);
        Ok((ordinal, self.builder.block_params(join)[0]))
    }
    pub(super) fn cli_operation(&mut self, op: CliOp, operands: &[Guest]) -> Result<Value, String> {
        let mut args = Vec::new();
        for operand in operands {
            args.push(self.expression(operand)?);
        }
        if let CliOp::ByteOptionNew(schema)
        | CliOp::ByteOptionTake(schema)
        | CliOp::ByteOptionSet(schema) = op
        {
            return self.byte_option_operation(op, schema, args);
        }
        if op == CliOp::TaskDiscard {
            let function = self
                .imports
                .nio
                .as_ref()
                .ok_or("E_NIO_RUNTIME")?
                .task_discard;
            let status = call(self.builder, function, &args);
            self.cli_success(status);
            return Ok(constant(self.builder, 0));
        }
        if op == CliOp::TaskKeep {
            let function = self.imports.keep.ok_or("E_TASK_RUNTIME")?;
            let status = call(self.builder, function, &args);
            self.cli_success(status);
            return Ok(args[0]);
        }
        if let CliOp::Bytes(op, release) = op {
            return self.bytes_operation(op, release, args);
        }
        if let CliOp::Nio(op) = op {
            return self.nio_operation(op, args);
        }
        if matches!(
            op,
            CliOp::ThreadCreate(..) | CliOp::ThreadRun | CliOp::ThreadRunResult(_)
        ) {
            return self.thread_operation(op, args);
        }
        if let CliOp::TryRead(result, option, outer) = op {
            let [stream] = args.as_slice() else {
                return Err("E_CLI_TRY_READ_ARITY".into());
            };
            let function = self.imports.cli.as_ref().ok_or("E_CLI_RUNTIME")?.try_read;
            let ready = self.cli_stack(1);
            let receipt = self.cli_stack(5);
            let status = call(self.builder, function, &[*stream, ready, receipt]);
            self.cli_success(status);
            let ready = self.builder.ins().load(I64, MemFlagsData::new(), ready, 0);
            let valid = self
                .builder
                .ins()
                .icmp_imm_s(IntCC::UnsignedLessThanOrEqual, ready, 1);
            guard(self.builder, valid, self.fail);
            let yes = self.builder.create_block();
            let no = self.builder.create_block();
            let join = self.builder.create_block();
            self.builder.append_block_param(join, I64);
            self.builder.ins().brif(ready, yes, &[], no, &[]);
            self.builder.switch_to_block(yes);
            self.builder.seal_block(yes);
            let (_, result) = self.materialize_line_receipt(result, option, receipt)?;
            let one = constant(self.builder, 1);
            let value = self.allocate_record(outer, 0, &[one, result])?;
            self.builder.ins().jump(join, &[BlockArg::Value(value)]);
            self.builder.switch_to_block(no);
            self.builder.seal_block(no);
            let zero = constant(self.builder, 0);
            let value = self.allocate_record(outer, 0, &[zero, zero])?;
            self.builder.ins().jump(join, &[BlockArg::Value(value)]);
            self.builder.switch_to_block(join);
            self.builder.seal_block(join);
            return Ok(self.builder.block_params(join)[0]);
        }
        if let CliOp::PipeSpawn(index, capacity, selection) = op {
            return self.pipe_spawn(index, capacity, selection, &args);
        }
        if matches!(
            op,
            CliOp::ChannelTryWrite(_)
                | CliOp::ChannelTryRead(_)
                | CliOp::ChannelTryReadResult(..)
                | CliOp::ChannelDepth
                | CliOp::ChannelClose
        ) {
            return self.channel_probe_operation(op, args);
        }
        if matches!(
            op,
            CliOp::FutureWatch(_)
                | CliOp::FutureState
                | CliOp::EndCancelled
                | CliOp::ChannelIsClosed
        ) {
            return self.future_operation(op, args);
        }
        if matches!(op, CliOp::ChannelStartRead | CliOp::ChannelStartWrite) {
            return self.start_channel_operation(op, args);
        }
        if matches!(
            op,
            CliOp::ActorSpawn(..)
                | CliOp::ActorRequest
                | CliOp::ActorStageReply(_)
                | CliOp::ActorStop
        ) {
            return self.generic_actor_operation(op, args);
        }
        if matches!(
            op,
            CliOp::ActorSpawnV2(..)
                | CliOp::ActorRequestV2(_)
                | CliOp::ActorStageReplyV2(_)
                | CliOp::ActorStateGet(..)
                | CliOp::ActorStateSet(..)
                | CliOp::ActorScalarStateSet(_)
                | CliOp::TaskCancel(_)
                | CliOp::TaskScopeOpen
        ) {
            return self.actor_v2_operation(op, args);
        }
        if matches!(
            op,
            CliOp::MailSpawn(..)
                | CliOp::MailSend(..)
                | CliOp::MailRequest(..)
                | CliOp::MailReply(..)
                | CliOp::MailReserve(_)
                | CliOp::MailRestarted
                | CliOp::MailStart(..)
                | CliOp::MailSlotDrop
                | CliOp::MailTargets
                | CliOp::MailBroadcast(..)
                | CliOp::MailReport
                | CliOp::MailOutput(_)
                | CliOp::MailStateGet(_)
                | CliOp::MailStateSet(_)
                | CliOp::MailStateArray(..)
                | CliOp::MailStateAssign(_)
        ) {
            return self.mail_operation(op, args);
        }
        match op {
            CliOp::StreamSubscribe => {
                let function = self
                    .imports
                    .v2
                    .as_ref()
                    .ok_or("E_STREAM_RUNTIME")?
                    .stream_subscribe;
                return Ok(self.http_out(function, args));
            }
            CliOp::StreamRequest(schema) => {
                let function = self
                    .imports
                    .v2
                    .as_ref()
                    .ok_or("E_STREAM_RUNTIME")?
                    .stream_request;
                return self.cli_checked(function, args, schema, IO_ERROR_SCHEMA, false);
            }
            CliOp::StreamClose => {
                let function = self
                    .imports
                    .v2
                    .as_ref()
                    .ok_or("E_STREAM_RUNTIME")?
                    .stream_close;
                let status = call(self.builder, function, &args);
                self.cli_success(status);
                return Ok(constant(self.builder, 0));
            }
            _ => {}
        }
        let runtime = self.imports.cli.as_ref().ok_or("E_CLI_RUNTIME")?;
        let (function, schema, error_schema, has_out) = match op {
            CliOp::TailOpen(s) => (runtime.tail_open, s, IO_ERROR_SCHEMA, true),
            CliOp::TailClose(s) => (runtime.tail_close, s, IO_ERROR_SCHEMA, false),
            CliOp::SqliteOpen(s) => (runtime.sqlite_open, s, DB_ERROR_SCHEMA, true),
            CliOp::Prepare(s) => (runtime.prepare, s, DB_ERROR_SCHEMA, true),
            CliOp::BindText(s) => (runtime.bind_text, s, DB_ERROR_SCHEMA, false),
            CliOp::Step(s) => (runtime.step, s, DB_ERROR_SCHEMA, true),
            CliOp::ColumnText(s) => (runtime.column_text, s, DB_ERROR_SCHEMA, true),
            CliOp::StatementClose(s) => (runtime.statement_close, s, DB_ERROR_SCHEMA, false),
            CliOp::ConnectionClose(s) => (runtime.connection_close, s, DB_ERROR_SCHEMA, false),
            CliOp::ArgsCount => return Ok(self.http_out(runtime.args_count, args)),
            CliOp::Arg => return Ok(self.http_out(runtime.arg, args)),
            CliOp::EnvState | CliOp::EnvText => {
                let env = self.imports.env.as_ref().ok_or("E_ENV_RUNTIME")?;
                let function = if op == CliOp::EnvState {
                    env.state
                } else {
                    env.text
                };
                return Ok(self.http_out(function, args));
            }
            CliOp::Stdin => return Ok(self.http_out(runtime.stdin, args)),
            CliOp::TailInitialCount => return Ok(self.http_out(runtime.tail_initial_count, args)),
            CliOp::TailInitialAt => return Ok(self.http_out(runtime.tail_initial_at, args)),
            CliOp::Plan => {
                let function = runtime.plan;
                let ptr = self.cli_stack_values(&args);
                let count = constant(self.builder, args.len() as i64);
                return Ok(self.http_out(function, vec![ptr, count]));
            }
            CliOp::TailInitialRelease | CliOp::PlanClose => {
                let function = if op == CliOp::PlanClose {
                    runtime.plan_close
                } else {
                    runtime.tail_initial_release
                };
                let status = call(self.builder, function, &args);
                self.cli_success(status);
                return Ok(constant(self.builder, 0));
            }
            CliOp::ByteOptionNew(_)
            | CliOp::ByteOptionTake(_)
            | CliOp::ByteOptionSet(_)
            | CliOp::Bytes(..)
            | CliOp::Nio(..)
            | CliOp::Read(..)
            | CliOp::Select(..)
            | CliOp::Write(..)
            | CliOp::ActorAwaitRequest(_)
            | CliOp::ActorAwaitDone
            | CliOp::TaskAwait
            | CliOp::ActorSpawnV2(..)
            | CliOp::ActorAwaitSpawn
            | CliOp::ActorRequestV2(_)
            | CliOp::ActorAwaitRequestV2(_)
            | CliOp::ActorStageReplyV2(_)
            | CliOp::TaskCancel(_)
            | CliOp::TaskDiscard
            | CliOp::TaskKeep
            | CliOp::TaskScopeOpen
            | CliOp::TaskScopeClose
            | CliOp::ActorStateGet(..)
            | CliOp::ActorStateSet(..)
            | CliOp::ActorScalarStateSet(_)
            | CliOp::ChannelRead
            | CliOp::ChannelWrite
            | CliOp::PipeAwaitDone(_)
            | CliOp::PipeEmit => {
                return Err("E_CLI_OPERATION_REQUIRES_CONTINUATION".into());
            }
            CliOp::TryRead(..)
            | CliOp::ActorSpawn(..)
            | CliOp::ActorRequest
            | CliOp::ActorStageReply(_)
            | CliOp::ActorStop
            | CliOp::StreamSubscribe
            | CliOp::StreamRequest(_)
            | CliOp::StreamClose
            | CliOp::ChannelTryWrite(_)
            | CliOp::ChannelTryRead(_)
            | CliOp::ChannelTryReadResult(..)
            | CliOp::FutureWatch(_)
            | CliOp::FutureState
            | CliOp::EndCancelled
            | CliOp::ChannelIsClosed
            | CliOp::ChannelStartRead
            | CliOp::ChannelStartWrite
            | CliOp::ChannelDepth
            | CliOp::ChannelClose
            | CliOp::PipeSpawn(..)
            | CliOp::MailSpawn(..)
            | CliOp::MailSend(..)
            | CliOp::MailRequest(..)
            | CliOp::MailReply(..)
            | CliOp::MailReserve(_)
            | CliOp::MailRestarted
            | CliOp::MailStart(..)
            | CliOp::MailSlotDrop
            | CliOp::MailTargets
            | CliOp::MailBroadcast(..)
            | CliOp::MailReport
            | CliOp::MailOutput(_)
            | CliOp::MailStateGet(_)
            | CliOp::MailStateSet(_)
            | CliOp::MailStateArray(..)
            | CliOp::MailStateAssign(_)
            | CliOp::ThreadCreate(..)
            | CliOp::ThreadRun
            | CliOp::ThreadRunResult(_) => unreachable!(),
            CliOp::StreamNext(..) => return Err("E_STREAM_NEXT_REQUIRES_CONTINUATION".into()),
        };
        self.cli_checked(function, args, schema, error_schema, has_out)
    }
}
