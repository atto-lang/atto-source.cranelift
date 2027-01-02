//! Native provider calls for owned Bytes and asynchronous socket capabilities.
use super::*;
use crate::nominal_frontend::{BytesOp, CliOp, NIO_PAIR_SCHEMA, NioOp};

macro_rules! nio_imports {
    ($imports:ident; $($field:ident: $name:literal, $arity:literal;)+) => {
        pub(super) struct $imports<T> {$(pub(super) $field: T,)+}
        impl $imports<FuncId> {
            pub(super) fn declare(module: &mut ObjectModule) -> Result<Self, String> {
                Ok(Self { $($field: declare(module, $name, Linkage::Import, $arity, &[I32])?,)+ })
            }
            pub(super) fn references(&self, module: &mut ObjectModule, ctx: &mut cranelift_codegen::Context) -> $imports<FuncRef> {
                $imports { $($field: module.declare_func_in_func(self.$field, &mut ctx.func),)+ }
            }
        }
    };
}
// Only in a program that uses them, because the runtime links them in for that.
nio_imports! {
    FileImports;
    read_text: "atto_source_fs_read_text", 2;
    read_text_result: "atto_source_fs_read_text_result", 2;
    write_text: "atto_source_fs_write_text", 3;
    write_text_result: "atto_source_fs_write_text_result", 1;
}
nio_imports! {
    DurableCallImports;
    call: "atto_source_actors_call", 2;
    call_result: "atto_source_actors_call_result", 2;
}
nio_imports! {
    EnvImports;
    state: "atto_source_env_state", 2;
    text: "atto_source_env_text", 2;
}
nio_imports! {
    NioImports;
    empty: "ores_source_bytes_empty", 1;
    from_string: "ores_source_bytes_from_string", 2;
    from_list: "ores_source_bytes_from_list", 3;
    join: "ores_source_bytes_join", 3;
    take: "ores_source_bytes_take", 2;
    size: "ores_source_bytes_size", 2;
    at: "ores_source_bytes_byte_at", 3;
    index_of: "ores_source_bytes_index_of", 4;
    slice: "ores_source_bytes_slice", 4;
    concat: "ores_source_bytes_concat", 3;
    equals: "ores_source_bytes_equals", 3;
    copy: "ores_source_bytes_copy", 2;
    close_bytes: "ores_source_bytes_close", 1;
    listen: "ores_source_cli_net_listen", 3;
    listen_result: "ores_source_cli_net_listen_result", 2;
    local_port: "ores_source_cli_net_local_port", 2;
    local_port_result: "ores_source_cli_net_local_port_result", 2;
    accept: "ores_source_cli_net_accept", 2;
    accept_result: "ores_source_cli_net_accept_result", 2;
    split: "ores_source_cli_net_split", 4;
    read: "ores_source_cli_net_read", 3;
    read_result: "ores_source_cli_net_read_result", 2;
    write: "ores_source_cli_net_write", 3;
    write_result: "ores_source_cli_net_write_result", 1;
    close: "ores_source_cli_net_close", 2;
    close_result: "ores_source_cli_net_close_result", 1;
    sleep: "ores_source_cli_sleep", 2;
    sleep_result: "ores_source_cli_sleep_result", 1;
    thread_create: "atto_source_thread_create", 7;
    thread_run: "atto_source_thread_run", 3;
    thread_join: "atto_source_thread_join", 2;
    thread_join_result: "atto_source_thread_join_result", 3;
    thread_argument: "atto_source_thread_argument", 3;
    thread_return: "atto_source_thread_return", 3;
    task_spawn: "ores_source_cli_task_spawn_v3", 14;
    task_discard: "ores_source_cli_task_discard_result", 1;
}
impl Lower<'_, '_> {
    pub(super) fn bytes_operation(
        &mut self,
        op: BytesOp,
        release: u64,
        args: Vec<Value>,
    ) -> Result<Value, String> {
        let imports = self.imports.nio.as_ref().ok_or("E_NIO_RUNTIME")?;
        let function = match op {
            BytesOp::Empty => imports.empty,
            BytesOp::FromString => imports.from_string,
            BytesOp::Take => imports.take,
            BytesOp::FromList | BytesOp::Join => {
                let function = if op == BytesOp::FromList {
                    imports.from_list
                } else {
                    imports.join
                };
                let count = constant(self.builder, args.len() as i64);
                let ptr = if args.is_empty() {
                    constant(self.builder, 0)
                } else {
                    self.cli_stack_values(&args)
                };
                return Ok(self.http_out(function, vec![ptr, count]));
            }
            BytesOp::Size => imports.size,
            BytesOp::At => imports.at,
            BytesOp::IndexOf => imports.index_of,
            BytesOp::Slice => imports.slice,
            BytesOp::Concat => imports.concat,
            BytesOp::Equals => imports.equals,
            BytesOp::Copy => imports.copy,
            BytesOp::Close => {
                let status = call(self.builder, imports.close_bytes, &args);
                self.cli_success(status);
                return Ok(constant(self.builder, 0));
            }
        };
        let close = imports.close_bytes;
        let value = self.http_out(function, args.clone());
        for (index, argument) in args.into_iter().enumerate() {
            if release & (1 << index) != 0 {
                let status = call(self.builder, close, &[argument]);
                self.cli_success(status);
            }
        }
        Ok(value)
    }
    // A rebindable Option<Bytes> owns one fixed checked record slot. Its
    // payload is a byte-owner capability independent of record scratch.
    // A take materializes an immutable sum and empties the slot before the
    // caller can rebind; a subsequent assignment cannot alias the moved sum.
    pub(super) fn byte_option_operation(
        &mut self,
        op: CliOp,
        schema: i64,
        args: Vec<Value>,
    ) -> Result<Value, String> {
        let [slot, rest @ ..] = args.as_slice() else {
            return Err("E_BYTE_OPTION_ARITY".into());
        };
        let index = constant(self.builder, 1);
        let schema_value = constant(self.builder, schema);
        let tag = self.sum_tag(schema, *slot);
        let payload = call(
            self.builder,
            self.imports.get,
            &[*slot, schema_value, index],
        );
        let absent = self.builder.ins().icmp_imm_s(IntCC::Equal, tag, 0);
        let no_payload = self.builder.ins().icmp_imm_s(IntCC::Equal, payload, 0);
        let shape_valid = self.builder.ins().icmp(IntCC::Equal, absent, no_payload);
        guard(self.builder, shape_valid, self.fail);
        if matches!(op, CliOp::ByteOptionNew(_)) {
            if !rest.is_empty() {
                return Err("E_BYTE_OPTION_ARITY".into());
            }
            return self.allocate_record(schema, 3, &[tag, payload]);
        }
        let (new_tag, new_payload, result) = if matches!(op, CliOp::ByteOptionTake(_)) {
            if !rest.is_empty() {
                return Err("E_BYTE_OPTION_ARITY".into());
            }
            let result = self.allocate_record(schema, 0, &[tag, payload])?;
            let zero = constant(self.builder, 0);
            (zero, zero, result)
        } else {
            let [new] = rest else {
                return Err("E_BYTE_OPTION_ARITY".into());
            };
            let new_tag = self.sum_tag(schema, *new);
            let new_payload = call(self.builder, self.imports.get, &[*new, schema_value, index]);
            let absent = self.builder.ins().icmp_imm_s(IntCC::Equal, new_tag, 0);
            let no_payload = self.builder.ins().icmp_imm_s(IntCC::Equal, new_payload, 0);
            let shape_valid = self.builder.ins().icmp(IntCC::Equal, absent, no_payload);
            guard(self.builder, shape_valid, self.fail);
            let retire = self.builder.create_block();
            let continuation = self.builder.create_block();
            self.builder.ins().brif(tag, retire, &[], continuation, &[]);
            self.builder.switch_to_block(retire);
            self.builder.seal_block(retire);
            let distinct = self
                .builder
                .ins()
                .icmp(IntCC::NotEqual, payload, new_payload);
            guard(self.builder, distinct, self.fail);
            let close = self
                .imports
                .nio
                .as_ref()
                .ok_or("E_NIO_RUNTIME")?
                .close_bytes;
            let status = call(self.builder, close, &[payload]);
            self.cli_success(status);
            self.builder.ins().jump(continuation, &[]);
            self.builder.switch_to_block(continuation);
            self.builder.seal_block(continuation);
            (new_tag, new_payload, constant(self.builder, 0))
        };
        let setter = self.imports.cli.as_ref().ok_or("E_CLI_RUNTIME")?.set_scalar;
        let status = call(
            self.builder,
            setter,
            &[*slot, schema_value, index, new_payload],
        );
        zero_guard(self.builder, status, self.fail);
        let zero = constant(self.builder, 0);
        let status = call(self.builder, setter, &[*slot, schema_value, zero, new_tag]);
        zero_guard(self.builder, status, self.fail);
        Ok(result)
    }

    pub(super) fn nio_operation(&mut self, op: NioOp, args: Vec<Value>) -> Result<Value, String> {
        if op != NioOp::Split {
            return Err("E_NIO_OPERATION_REQUIRES_CONTINUATION".into());
        }
        let [conn] = args.as_slice() else {
            return Err("E_NIO_SPLIT_ARITY".into());
        };
        let function = self.imports.nio.as_ref().ok_or("E_NIO_RUNTIME")?.split;
        let reader = self.cli_stack(1);
        let writer = self.cli_stack(1);
        let error = self.cli_stack(2);
        let status = call(self.builder, function, &[*conn, reader, writer, error]);
        self.receipt_status(status, error)?;
        let reader = self.builder.ins().load(I64, MemFlagsData::new(), reader, 0);
        let writer = self.builder.ins().load(I64, MemFlagsData::new(), writer, 0);
        self.allocate_record(NIO_PAIR_SCHEMA, 0, &[reader, writer])
    }
}
