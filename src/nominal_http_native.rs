//! Lower typed HTTP capability operations to the shared source runtime ABI.
use super::*;
use crate::nominal_frontend::HttpOp;
use std::collections::{BTreeMap, BTreeSet};
const CLIENT_HEADER_LIMIT: i64 = 128;

#[derive(Clone, Copy)]
struct Binding<T> {
    function: T,
    output: bool,
}
pub(super) struct HttpImports<T> {
    operations: BTreeMap<HttpOp, Binding<T>>,
    pub(super) client: Option<ClientImports<T>>,
    pub(super) root_storage: T,
    pub(super) root_parent_storage: T,
    pub(super) set_exit_code: T,
    pub(super) serve: T,
    pub(super) request_begin: T,
    pub(super) request_end: T,
    pub(super) accept: T,
    pub(super) accept_result: T,
    pub(super) shutdown: T,
    pub(super) shutdown_result: T,
    pub(super) println: T,
    pub(super) log: T,
    pub(super) actor_println: T,
    pub(super) actor_log: T,
    pub(super) actor_println_result: T,
    pub(super) println_result: T,
    pub(super) await_future: T,
    pub(super) take_void: T,
    pub(super) take_string: T,
    pub(super) take_bytes: T,
    pub(super) byte_count: T,
    pub(super) unary_return: T,
    pub(super) actor_request: T,
    pub(super) frame_push: T,
    pub(super) frame_pop: T,
    pub(super) frame_store_string: T,
    pub(super) frame_load_string: T,
    pub(super) actor_store: T,
    pub(super) actor_load: T,
    pub(super) timer_suspend: T,
    pub(super) cooperate_suspend: T,
    pub(super) state_init_scalar: T,
    pub(super) state_init_text: T,
}
#[derive(Clone, Copy)]
pub(super) struct ClientImports<T> {
    pub(super) invocation_storage: T,
    pub(super) byte_buffer: T,
    pub(super) result_status: T,
    pub(super) take_error: T,
    pub(super) take_response: T,
}

fn operation_spec(op: HttpOp) -> Option<(&'static str, usize, bool)> {
    use HttpOp::*;
    Some(match op {
        Handler => ("ores_source_http_handler", 1, true),
        HandlerPooled => ("ores_source_http_handler_pooled", 2, true),
        HandlerDispatch => ("ores_source_http_handler_dispatch", 2, false),
        HandlerIsolated => ("ores_source_http_handler_isolated", 1, true),
        HandlerCreated => ("ores_source_http_handler_created", 1, true),
        HandlerReused => ("ores_source_http_handler_reused", 1, true),
        Listen => ("ores_source_http_listen", 5, true),
        ListenProxy => ("ores_source_http_listen_proxy", 5, true),
        ServerPort => ("ores_source_http_server_port", 1, true),
        ServerActive => ("ores_source_http_server_active", 1, true),
        ServerAccepted => ("ores_source_http_server_accepted", 1, true),
        ServerRejected => ("ores_source_http_server_rejected", 1, true),
        ServerCompleted => ("ores_source_http_server_completed", 1, true),
        ServerPeakActive => ("ores_source_http_server_peak_active", 1, true),
        Claim => ("ores_source_http_actor_claim", 1, true),
        UnaryResponse => ("ores_source_http_unary_response", 3, true),
        ActorEnd => ("ores_source_http_actor_end", 0, false),
        StateReadScalar => ("ores_actor_i64_heap_field_try_read", 4, true),
        StateReadText => ("ores_actor_i64_heap_string_field_try_read", 4, true),
        StateWriteScalar => ("ores_actor_i64_heap_field_try_write", 5, false),
        StateWriteText => ("ores_actor_i64_heap_string_field_try_write", 5, false),
        Method => ("ores_source_http_exchange_method", 1, true),
        Target => ("ores_source_http_exchange_target", 1, true),
        OperationId => ("ores_source_http_exchange_operation_id", 1, true),
        RequestId => ("ores_source_http_exchange_request_id", 1, true),
        ServerTiming => ("ores_source_http_exchange_server_timing", 1, true),
        AdmittedNs => ("ores_source_http_exchange_admitted_ns", 1, true),
        MoveToClaimNs => ("ores_source_http_exchange_move_to_claim_ns", 1, true),
        HttpQueuedNs => ("ores_source_http_exchange_http_queued_ns", 1, true),
        AcceptReadyNs => ("ores_source_http_exchange_accept_ready_ns", 1, true),
        PipelineId => ("ores_source_http_exchange_pipeline_id", 1, true),
        ContractId => ("ores_source_http_exchange_contract_id", 1, true),
        PathSize => ("ores_source_http_exchange_path_size", 1, true),
        PathAt => ("ores_source_http_exchange_path_at", 2, true),
        CanRespond => ("ores_source_http_exchange_can_respond", 1, true),
        Param => ("ores_source_http_exchange_param", 2, true),
        ParamAt => ("ores_source_http_exchange_param_at", 3, true),
        ParamSize => ("ores_source_http_exchange_param_size", 2, true),
        Query => ("ores_source_http_exchange_query", 2, true),
        Header => ("ores_source_http_exchange_header", 2, true),
        Cookie => ("ores_source_http_exchange_cookie", 2, true),
        SetRoute => ("ores_source_http_exchange_set_route", 4, false),
        AddParam => ("ores_source_http_exchange_add_param", 3, false),
        SetHeader => ("ores_source_http_exchange_set_header", 3, false),
        Respond => ("ores_source_http_exchange_respond", 4, true),
        RespondBytes => ("ores_source_http_exchange_respond_bytes", 5, true),
        ClientConfigurePool(_) => ("ores_source_http_client_configure_pool", 8, false),
        ClientRequest(_) => ("ores_source_http_client_request", 4, true),
        ClientForward(_) => ("ores_source_http_client_forward", 6, true),
        Relay => ("ores_source_http_exchange_relay", 5, true),
        RelayResponse => ("ores_source_http_exchange_relay_response", 3, true),
        Tunnel => ("ores_source_http_exchange_tunnel", 3, true),
        ClientStatus => ("ores_source_http_client_response_status", 1, true),
        ClientHeaderValues => ("ores_source_http_client_response_header_count", 2, true),
        ClientHeaderValueAt => ("ores_source_http_client_response_header_at", 3, true),
        ClientTakeBody | ClientTakeBodyResult(_) => {
            ("ores_source_http_client_response_take_body", 4, false)
        }
        ClientReadChunk => ("ores_source_http_client_body_read_chunk", 2, true),
        ClientBodyClose => ("ores_source_http_client_body_close", 1, true),
        ClientResponseClose => ("ores_source_http_client_response_close", 1, true),
        BodyText => ("ores_source_http_exchange_body_text", 1, true),
        Start => ("ores_source_http_exchange_start", 3, true),
        ReadChunk => ("ores_source_http_exchange_read_chunk", 2, true),
        WriteBytes => ("ores_source_http_exchange_write_bytes", 3, true),
        FutureDiscard => ("ores_source_http_future_discard", 1, false),
        WriteText => ("ores_source_http_exchange_write_text", 2, true),
        Finish => ("ores_source_http_exchange_finish", 1, true),
        Abort => ("ores_source_http_exchange_abort", 1, false),
        Shutdown => ("ores_source_http_server_shutdown_future", 2, true),
        MailValue | Accept | Sleep | Cooperate => return None,
    })
}
impl HttpImports<FuncId> {
    pub(super) fn declare(
        module: &mut ObjectModule,
        used: &BTreeSet<HttpOp>,
        program: &Program,
    ) -> Result<Self, String> {
        let mut state_init_signature = module.make_signature();
        state_init_signature
            .params
            .extend([I64, I64, I64, I64, I64, I32].map(AbiParam::new));
        state_init_signature.returns.push(AbiParam::new(I32));
        let state_init_scalar = module
            .declare_function(
                "ores_actor_i64_heap_field_try_init",
                Linkage::Import,
                &state_init_signature,
            )
            .map_err(|error| error.to_string())?;
        let state_init_text = module
            .declare_function(
                "ores_actor_i64_heap_string_field_try_init",
                Linkage::Import,
                &state_init_signature,
            )
            .map_err(|error| error.to_string())?;
        let mut import = |name, count| super::declare(module, name, Linkage::Import, count, &[I32]);
        let mut operations = BTreeMap::new();
        let mut used = used.clone();
        if used.contains(&HttpOp::ClientHeaderValues) {
            used.insert(HttpOp::ClientHeaderValueAt);
        }
        let client = (http_program::handles_failures(program)
            || used.iter().any(|op| {
                matches!(
                    op,
                    HttpOp::ClientRequest(_)
                        | HttpOp::ClientForward(_)
                        | HttpOp::Relay
                        | HttpOp::RelayResponse
                        | HttpOp::Tunnel
                        | HttpOp::ClientConfigurePool(_)
                        | HttpOp::ClientStatus
                        | HttpOp::ClientHeaderValues
                        | HttpOp::ClientTakeBody
                        | HttpOp::ClientTakeBodyResult(_)
                        | HttpOp::ClientReadChunk
                        | HttpOp::ClientBodyClose
                        | HttpOp::ClientResponseClose
                        | HttpOp::RespondBytes
                )
            }))
        .then(|| -> Result<ClientImports<FuncId>, String> {
            Ok(ClientImports {
                invocation_storage: import("ores_source_http_actor_invocation_storage_v2", 5)?,
                byte_buffer: import("ores_source_http_actor_byte_buffer", 2)?,
                result_status: import("ores_source_http_future_result_status", 1)?,
                take_error: import("ores_source_http_future_take_error", 3)?,
                take_response: import("ores_source_http_future_take_client_response", 2)?,
            })
        })
        .transpose()?;
        for op in &used {
            if let Some((name, arity, output)) = operation_spec(*op) {
                operations.insert(
                    *op,
                    Binding {
                        function: import(name, arity + usize::from(output))?,
                        output,
                    },
                );
            }
        }
        Ok(Self {
            operations,
            client,
            root_storage: import("ores_source_http_root_storage", 4)?,
            root_parent_storage: import("ores_source_http_root_parent_storage", 4)?,
            set_exit_code: import("ores_source_http_root_set_exit_code", 1)?,
            serve: import("ores_source_http_server_serve", 6)?,
            request_begin: import("ores_source_http_root_request_begin", 1)?,
            request_end: import("ores_source_http_root_request_end", 1)?,
            accept: import("ores_source_http_server_accept", 2)?,
            accept_result: import("ores_source_http_accept_result", 2)?,
            shutdown: import("ores_source_http_server_shutdown", 3)?,
            shutdown_result: import("ores_source_http_shutdown_result", 1)?,
            println: import("ores_source_http_root_println", 2)?,
            log: import("ores_source_http_root_log", 2)?,
            actor_println: import("ores_source_http_actor_println", 2)?,
            actor_log: import("ores_source_http_actor_log", 2)?,
            actor_println_result: import("ores_source_http_actor_println_result", 0)?,
            println_result: import("ores_source_http_root_println_result", 0)?,
            await_future: import("ores_source_http_future_await", 2)?,
            take_void: import("ores_source_http_future_take_void", 1)?,
            take_string: import("ores_source_http_future_take_string", 2)?,
            take_bytes: import("ores_source_http_future_take_bytes", 4)?,
            byte_count: import("ores_source_http_future_byte_count", 2)?,
            unary_return: import("ores_source_http_unary_return", 1)?,
            actor_request: import("ores_source_http_actor_request", 1)?,
            frame_push: import("oreslang_source_actor_frame_push", 0)?,
            frame_pop: import("oreslang_source_actor_frame_pop", 0)?,
            frame_store_string: import("oreslang_source_actor_frame_store_string", 1)?,
            frame_load_string: import("oreslang_source_actor_frame_load_string", 1)?,
            actor_store: import("oreslang_source_actor_frame_http_store_local", 2)?,
            actor_load: import("oreslang_source_actor_frame_http_load_local", 2)?,
            timer_suspend: import("oreslang_source_actor_frame_http_suspend_timer", 2)?,
            cooperate_suspend: import("oreslang_source_actor_frame_http_suspend_cooperate", 1)?,
            state_init_scalar,
            state_init_text,
        })
    }
    pub(super) fn references(
        &self,
        module: &mut ObjectModule,
        ctx: &mut cranelift_codegen::Context,
    ) -> HttpImports<FuncRef> {
        let mut reference = |id| module.declare_func_in_func(id, &mut ctx.func);
        HttpImports {
            client: self.client.map(|client| ClientImports {
                invocation_storage: reference(client.invocation_storage),
                byte_buffer: reference(client.byte_buffer),
                result_status: reference(client.result_status),
                take_error: reference(client.take_error),
                take_response: reference(client.take_response),
            }),
            operations: self
                .operations
                .iter()
                .map(|(op, binding)| {
                    (
                        *op,
                        Binding {
                            function: reference(binding.function),
                            output: binding.output,
                        },
                    )
                })
                .collect(),
            root_storage: reference(self.root_storage),
            root_parent_storage: reference(self.root_parent_storage),
            set_exit_code: reference(self.set_exit_code),
            serve: reference(self.serve),
            request_begin: reference(self.request_begin),
            request_end: reference(self.request_end),
            accept: reference(self.accept),
            accept_result: reference(self.accept_result),
            shutdown: reference(self.shutdown),
            shutdown_result: reference(self.shutdown_result),
            println: reference(self.println),
            log: reference(self.log),
            actor_println: reference(self.actor_println),
            actor_log: reference(self.actor_log),
            actor_println_result: reference(self.actor_println_result),
            println_result: reference(self.println_result),
            await_future: reference(self.await_future),
            take_void: reference(self.take_void),
            take_string: reference(self.take_string),
            take_bytes: reference(self.take_bytes),
            byte_count: reference(self.byte_count),
            unary_return: reference(self.unary_return),
            actor_request: reference(self.actor_request),
            frame_push: reference(self.frame_push),
            frame_pop: reference(self.frame_pop),
            frame_store_string: reference(self.frame_store_string),
            frame_load_string: reference(self.frame_load_string),
            actor_store: reference(self.actor_store),
            actor_load: reference(self.actor_load),
            timer_suspend: reference(self.timer_suspend),
            cooperate_suspend: reference(self.cooperate_suspend),
            state_init_scalar: reference(self.state_init_scalar),
            state_init_text: reference(self.state_init_text),
        }
    }
}
impl Lower<'_, '_> {
    fn client_header_values(
        &mut self,
        count_function: FuncRef,
        args: Vec<Value>,
    ) -> Result<Value, String> {
        let [response, name] = args.as_slice() else {
            return Err("E_HTTP_CLIENT_HEADER_ARITY".into());
        };
        let count = self.http_out(count_function, args.clone());
        let admitted = self.builder.ins().icmp_imm_s(
            IntCC::UnsignedLessThanOrEqual,
            count,
            CLIENT_HEADER_LIMIT,
        );
        guard(self.builder, admitted, self.fail);
        let at = self
            .imports
            .http
            .as_ref()
            .and_then(|runtime| runtime.operations.get(&HttpOp::ClientHeaderValueAt))
            .ok_or("E_HTTP_CLIENT_HEADER_AT")?
            .function;
        let array = self.array_allocate(&[])?;
        let (region, token) = self.writable_array(array)?;
        let add = self
            .imports
            .arrays
            .as_ref()
            .ok_or("E_NOMINAL_ARRAY_ABI")?
            .add;
        let header = self.builder.create_block();
        let body = self.builder.create_block();
        let done = self.builder.create_block();
        self.builder.append_block_param(header, I64);
        let zero = constant(self.builder, 0);
        self.builder.ins().jump(header, &[BlockArg::Value(zero)]);
        self.builder.switch_to_block(header);
        let index = self.builder.block_params(header)[0];
        let remaining = self
            .builder
            .ins()
            .icmp(IntCC::UnsignedLessThan, index, count);
        self.builder.ins().brif(remaining, body, &[], done, &[]);
        self.builder.switch_to_block(body);
        self.builder.seal_block(body);
        let value = self.http_out(at, vec![*response, *name, index]);
        let status = call(self.builder, add, &[region, token, value]);
        zero_guard(self.builder, status, self.fail);
        let next = self.builder.ins().iadd_imm_s(index, 1);
        self.builder.ins().jump(header, &[BlockArg::Value(next)]);
        self.builder.seal_block(header);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        Ok(array)
    }
    fn client_header_pairs(&mut self, array: Value, schema: i64) -> Result<(Value, Value), String> {
        let count = self.array_size(array)?;
        let admitted = self.builder.ins().icmp_imm_s(
            IntCC::UnsignedLessThanOrEqual,
            count,
            CLIENT_HEADER_LIMIT,
        );
        guard(self.builder, admitted, self.fail);
        let buffer = self.cli_stack((CLIENT_HEADER_LIMIT * 2) as usize);
        let header = self.builder.create_block();
        let body = self.builder.create_block();
        let done = self.builder.create_block();
        self.builder.append_block_param(header, I64);
        let zero = constant(self.builder, 0);
        self.builder.ins().jump(header, &[BlockArg::Value(zero)]);
        self.builder.switch_to_block(header);
        let index = self.builder.block_params(header)[0];
        let remaining = self
            .builder
            .ins()
            .icmp(IntCC::UnsignedLessThan, index, count);
        self.builder.ins().brif(remaining, body, &[], done, &[]);
        self.builder.switch_to_block(body);
        self.builder.seal_block(body);
        let tuple = self.array_read(array, index)?;
        let schema = constant(self.builder, schema);
        let fields = constant(self.builder, 2);
        let checked = call(
            self.builder,
            self.imports.check_shape,
            &[tuple, schema, fields],
        );
        zero_guard(self.builder, checked, self.fail);
        let name = constant(self.builder, 0);
        let name = call(self.builder, self.imports.get, &[tuple, schema, name]);
        let value = constant(self.builder, 1);
        let value = call(self.builder, self.imports.get, &[tuple, schema, value]);
        let offset = self.builder.ins().imul_imm_s(index, 16);
        let address = self.builder.ins().iadd(buffer, offset);
        self.builder
            .ins()
            .store(MemFlagsData::new(), name, address, 0);
        self.builder
            .ins()
            .store(MemFlagsData::new(), value, address, 8);
        let next = self.builder.ins().iadd_imm_s(index, 1);
        self.builder.ins().jump(header, &[BlockArg::Value(next)]);
        self.builder.seal_block(header);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        Ok((buffer, count))
    }
    fn client_checked_receipt(
        &mut self,
        function: FuncRef,
        mut args: Vec<Value>,
        schema: i64,
        has_value: bool,
    ) -> Result<Value, String> {
        let code = self.cli_stack(1);
        let message = self.cli_stack(1);
        let out = self.cli_stack(1);
        if has_value {
            args.push(out);
        }
        args.extend([code, message]);
        let status = call(self.builder, function, &args);
        let yes = self.builder.create_block();
        let no = self.builder.create_block();
        let join = self.builder.create_block();
        self.builder.append_block_param(join, I64);
        let success = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 1);
        self.builder.ins().brif(success, yes, &[], no, &[]);
        self.builder.switch_to_block(yes);
        self.builder.seal_block(yes);
        let tag = constant(self.builder, 1);
        let value = if has_value {
            self.builder.ins().load(I64, MemFlagsData::new(), out, 0)
        } else {
            constant(self.builder, 0)
        };
        let result = self.allocate_record(schema, 0, &[tag, value])?;
        self.builder.ins().jump(join, &[BlockArg::Value(result)]);
        self.builder.switch_to_block(no);
        self.builder.seal_block(no);
        let error = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 2);
        guard(self.builder, error, self.fail);
        let code = self.builder.ins().load(I64, MemFlagsData::new(), code, 0);
        let message = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), message, 0);
        let error =
            self.allocate_record(crate::nominal_frontend::ERROR_SCHEMA, 0, &[code, message])?;
        let tag = constant(self.builder, 0);
        let result = self.allocate_record(schema, 0, &[tag, error])?;
        self.builder.ins().jump(join, &[BlockArg::Value(result)]);
        self.builder.switch_to_block(join);
        self.builder.seal_block(join);
        Ok(self.builder.block_params(join)[0])
    }
    pub(super) fn http_status(&mut self, status: Value) {
        // Shared ABI: 2 is a recoverable provider exception; 1 success;
        // authority/cancellation/invariant rejection follows the failure path.
        let success = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 1);
        let normal = self.builder.create_block();
        let failed = self.builder.create_block();
        self.builder.ins().brif(success, normal, &[], failed, &[]);
        self.builder.switch_to_block(failed);
        self.builder.seal_block(failed);
        self.failure(control::Reason::Other);
        let thrown = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 2);
        let error = constant(self.builder, control::HOST_FAILURE);
        let (target, args) = self.edge(self.exception, error);
        self.builder
            .ins()
            .brif(thrown, target, &args, self.fail, &[]);
        self.builder.switch_to_block(normal);
        self.builder.seal_block(normal);
    }
    /// Like `http_status` for an operation that describes its own failure.
    /// Status 3 is an error that a child task raised.
    pub(super) fn receipt_status(&mut self, status: Value, receipt: Value) -> Result<(), String> {
        let success = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 1);
        let normal = self.builder.create_block();
        let failed = self.builder.create_block();
        let described = self.builder.create_block();
        self.builder.ins().brif(success, normal, &[], failed, &[]);
        self.builder.switch_to_block(failed);
        self.builder.seal_block(failed);
        self.failure(control::Reason::Other);
        let known = self.builder.ins().iadd_imm_s(status, -2);
        let known = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::UnsignedLessThanOrEqual, known, 1);
        self.builder
            .ins()
            .brif(known, described, &[], self.fail, &[]);
        self.builder.switch_to_block(described);
        self.builder.seal_block(described);
        let error = self.cli_error(crate::nominal_frontend::ERROR_SCHEMA, receipt, 0)?;
        let thrown = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 2);
        let (catch, catch_args) = self.edge(self.exception, error);
        let (raise, raise_args) = self.edge(self.raised, error);
        self.builder
            .ins()
            .brif(thrown, catch, &catch_args, raise, &raise_args);
        self.builder.switch_to_block(normal);
        self.builder.seal_block(normal);
        Ok(())
    }
    pub(super) fn http_out(&mut self, function: FuncRef, mut args: Vec<Value>) -> Value {
        let slot = self.builder.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            8,
            3,
        ));
        let address = self.builder.ins().stack_addr(I64, slot, 0);
        args.push(address);
        let status = call(self.builder, function, &args);
        self.http_status(status);
        self.builder
            .ins()
            .load(I64, MemFlagsData::new(), address, 0)
    }
    // Runtime transport copies staged bytes before returning. These buffers
    // never become source references and cannot survive a continuation.
    const BYTE_CHUNK_LIMIT: i64 = 65536;

    fn byte_buffer(&mut self, count: Value) -> Value {
        let admitted = self.builder.ins().icmp_imm_s(
            IntCC::UnsignedLessThanOrEqual,
            count,
            Self::BYTE_CHUNK_LIMIT,
        );
        guard(self.builder, admitted, self.fail);
        let slot = self.builder.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            Self::BYTE_CHUNK_LIMIT as u32,
            3,
        ));
        self.builder.ins().stack_addr(I64, slot, 0)
    }

    fn http_byte_buffer(&mut self, array: Value, wide: bool) -> Result<(Value, Value), String> {
        let count = self.array_size(array)?;
        let buffer = if wide {
            let function = self
                .imports
                .http
                .as_ref()
                .and_then(|http| http.client)
                .ok_or("E_HTTP_CLIENT_RUNTIME")?
                .byte_buffer;
            let admitted =
                self.builder
                    .ins()
                    .icmp_imm_s(IntCC::UnsignedLessThanOrEqual, count, 1048576);
            guard(self.builder, admitted, self.fail);
            self.http_out(function, vec![count])
        } else {
            self.byte_buffer(count)
        };
        let header = self.builder.create_block();
        let body = self.builder.create_block();
        let done = self.builder.create_block();
        self.builder.append_block_param(header, I64);
        let zero = constant(self.builder, 0);
        self.builder.ins().jump(header, &[BlockArg::Value(zero)]);
        self.builder.switch_to_block(header);
        let index = self.builder.block_params(header)[0];
        let remaining = self
            .builder
            .ins()
            .icmp(IntCC::UnsignedLessThan, index, count);
        self.builder.ins().brif(remaining, body, &[], done, &[]);
        self.builder.switch_to_block(body);
        self.builder.seal_block(body);
        let element = self.array_read(array, index)?;
        let valid = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::UnsignedLessThanOrEqual, element, 255);
        guard(self.builder, valid, self.fail);
        let byte = self.builder.ins().ireduce(types::I8, element);
        let address = self.builder.ins().iadd(buffer, index);
        self.builder
            .ins()
            .store(MemFlagsData::new(), byte, address, 0);
        let next = self.builder.ins().iadd_imm_s(index, 1);
        self.builder.ins().jump(header, &[BlockArg::Value(next)]);
        self.builder.seal_block(header);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        Ok((buffer, count))
    }

    pub(super) fn http_take_bytes(&mut self, future: Value) -> Result<Value, String> {
        let http = self.imports.http.as_ref().ok_or("E_HTTP_ACTOR_RUNTIME")?;
        let count_callback = http.byte_count;
        let take_callback = http.take_bytes;
        let count = self.http_out(count_callback, vec![future]);
        let buffer = self.byte_buffer(count);
        let capacity = constant(self.builder, Self::BYTE_CHUNK_LIMIT);
        let written = self.http_out(take_callback, vec![future, buffer, capacity]);
        let exact = self.builder.ins().icmp(IntCC::Equal, count, written);
        guard(self.builder, exact, self.fail);
        let array = self.array_allocate(&[])?;
        let (region, token) = self.writable_array(array)?;
        let add = self
            .imports
            .arrays
            .as_ref()
            .ok_or("E_NOMINAL_ARRAY_ABI")?
            .add;
        let header = self.builder.create_block();
        let body = self.builder.create_block();
        let done = self.builder.create_block();
        self.builder.append_block_param(header, I64);
        let zero = constant(self.builder, 0);
        self.builder.ins().jump(header, &[BlockArg::Value(zero)]);
        self.builder.switch_to_block(header);
        let index = self.builder.block_params(header)[0];
        let remaining = self
            .builder
            .ins()
            .icmp(IntCC::UnsignedLessThan, index, count);
        self.builder.ins().brif(remaining, body, &[], done, &[]);
        self.builder.switch_to_block(body);
        self.builder.seal_block(body);
        let address = self.builder.ins().iadd(buffer, index);
        let byte = self
            .builder
            .ins()
            .load(types::I8, MemFlagsData::new(), address, 0);
        let element = self.builder.ins().uextend(I64, byte);
        let status = call(self.builder, add, &[region, token, element]);
        zero_guard(self.builder, status, self.fail);
        let next = self.builder.ins().iadd_imm_s(index, 1);
        self.builder.ins().jump(header, &[BlockArg::Value(next)]);
        self.builder.seal_block(header);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        Ok(array)
    }

    pub(super) fn http_operation(
        &mut self,
        op: HttpOp,
        operands: &[Guest],
    ) -> Result<Value, String> {
        let mut args = if matches!(
            op,
            HttpOp::StateReadScalar
                | HttpOp::StateReadText
                | HttpOp::StateWriteScalar
                | HttpOp::StateWriteText
        ) {
            self.actor_heap
                .ok_or("E_HTTP_ACTOR_STATE_CONTEXT")?
                .to_vec()
        } else {
            Vec::new()
        };
        for operand in operands {
            args.push(self.expression(operand)?);
        }
        if op == HttpOp::MailValue {
            return args
                .first()
                .copied()
                .ok_or_else(|| "E_HTTP_MAIL_VALUE".into());
        }
        if op == HttpOp::WriteBytes {
            let [exchange, array] = args.as_slice() else {
                return Err("E_HTTP_WRITE_BYTES_ARITY".into());
            };
            let (buffer, count) = self.http_byte_buffer(*array, false)?;
            args = vec![*exchange, buffer, count];
        }
        if op == HttpOp::RespondBytes {
            let [exchange, status, media, array] = args.as_slice() else {
                return Err("E_HTTP_RESPOND_BYTES_ARITY".into());
            };
            let (buffer, count) = self.http_byte_buffer(*array, true)?;
            args = vec![*exchange, *status, *media, buffer, count];
        }
        if let HttpOp::ClientRequest(schema) = op {
            let [method, url, headers] = args.as_slice() else {
                return Err("E_HTTP_CLIENT_REQUEST_ARITY".into());
            };
            let (pairs, count) = self.client_header_pairs(*headers, schema)?;
            args = vec![*method, *url, pairs, count];
        }
        if let HttpOp::ClientForward(schema) = op {
            let [exchange, method, url, headers, max_body] = args.as_slice() else {
                return Err("E_HTTP_CLIENT_FORWARD_ARITY".into());
            };
            let (pairs, count) = self.client_header_pairs(*headers, schema)?;
            args = vec![*exchange, *method, *url, pairs, count, *max_body];
        }
        let binding = self
            .imports
            .http
            .as_ref()
            .and_then(|http| http.operations.get(&op))
            .copied()
            .ok_or_else(|| format!("E_HTTP_OPERATION_REQUIRES_CONTINUATION {op:?}"))?;
        if let HttpOp::ClientConfigurePool(schema) | HttpOp::ClientTakeBodyResult(schema) = op {
            return self.client_checked_receipt(
                binding.function,
                args,
                schema,
                matches!(op, HttpOp::ClientTakeBodyResult(_)),
            );
        }
        if op == HttpOp::ClientHeaderValues {
            return self.client_header_values(binding.function, args);
        }
        if op == HttpOp::ClientTakeBody {
            let out = self.cli_stack(1);
            let code = self.cli_stack(1);
            let message = self.cli_stack(1);
            args.extend([out, code, message]);
            let status = call(self.builder, binding.function, &args);
            self.http_status(status);
            return Ok(self.builder.ins().load(I64, MemFlagsData::new(), out, 0));
        }
        if binding.output {
            Ok(self.http_out(binding.function, args))
        } else {
            let status = call(self.builder, binding.function, &args);
            self.http_status(status);
            Ok(constant(self.builder, 0))
        }
    }
}
