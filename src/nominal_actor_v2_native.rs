//! Recursive typed ownership transfer. Layouts and checked array veneers are
//! compiler-owned; the scheduler copies and materializes domain-owned data.
use super::*;
use crate::nominal_frontend::{
    ActorSignature, ActorValueLayout, CliOp, MAIL_SCHEMA, REPLY_ERROR_SCHEMA, REQUEST_ERROR_SCHEMA,
    SupervisorSelection,
};
use cranelift_module::DataId;

macro_rules! v2_imports{($($field:ident:$symbol:literal,$argc:literal;)+)=>{
    pub(super) struct V2Imports<T>{$(pub(super) $field:T,)+}
    impl V2Imports<FuncId>{pub(super) fn declare(module:&mut ObjectModule)->Result<Self,String>{Ok(Self{$($field:declare(module,$symbol,Linkage::Import,$argc,&[I32])?,)+})}
    pub(super) fn references(&self,module:&mut ObjectModule,ctx:&mut cranelift_codegen::Context)->V2Imports<FuncRef>{V2Imports{$($field:module.declare_func_in_func(self.$field,&mut ctx.func),)+}}}
};}
v2_imports! {
    spawn:"ores_source_cli_actor_spawn_v2",5;
    spawn_workers:"ores_source_cli_actor_spawn_under_workers_v2",5;
    await_spawn:"ores_source_cli_actor_await_spawn_v2",2;
    spawn_result:"ores_source_cli_actor_spawn_result_v2",2;
    request:"ores_source_cli_actor_request_v2",5;
    ask:"ores_source_cli_actor_ask_v2",6;
    stage:"ores_source_cli_actor_stage_reply_v2",3;
    request_result:"ores_source_cli_actor_request_result_v2",2;
    actor_storage:"ores_source_cli_actor_storage_v2",4;
    task_spawn:"ores_source_cli_task_spawn_v2",11;
    task_result:"ores_source_cli_task_result_v2",3;
    task_cancel:"ores_source_cli_task_cancel",1;
    scope_begin:"ores_source_cli_task_scope_begin",1;
    scope_finish:"ores_source_cli_task_scope_finish",2;
    scope_open:"ores_source_cli_task_scope_open",1;
    scope_close:"ores_source_cli_task_scope_close",3;
    scope_result:"ores_source_cli_task_scope_result",0;
    stream_subscribe:"ores_source_cli_stream_subscribe",3;
    stream_request:"ores_source_cli_stream_request",3;
    stream_next:"ores_source_cli_stream_next",2;
    stream_close:"ores_source_cli_stream_close",1;
    task_begin:"ores_source_cli_task_scratch_begin_v2",1;
    task_end:"ores_source_cli_task_scratch_end_v2",1;
    channel_new:"ores_source_cli_channel_new_v2",3;
    channel_write:"ores_source_cli_channel_write_v2",4;
    channel_write_result:"ores_source_cli_channel_write_result_v2",0;
    channel_read:"ores_source_cli_channel_read_v2",2;
    channel_read_result:"ores_source_cli_channel_read_result_v2",2;
    mixed_select:"ores_source_cli_select_mixed_v2",4;
    mixed_result:"ores_source_cli_select_mixed_result_v2",2;
}
#[derive(Clone)]
pub(super) struct PipeImports<T> {
    spawn_workers: T,
    pub(super) spawn: T,
    pub(super) open: T,
    pub(super) await_done: T,
    pub(super) done_result: T,
    pub(super) emit: T,
    pub(super) emit_result: T,
}
#[derive(Clone, Copy)]
pub(super) struct ChannelProbeImports<T> {
    pub(super) try_write: T,
    pub(super) try_read: T,
    pub(super) depth: T,
    pub(super) close: T,
    pub(super) read_result: T,
    pub(super) write_result: T,
}
impl ChannelProbeImports<FuncId> {
    pub(super) fn declare(module: &mut ObjectModule) -> Result<Self, String> {
        let mut import = |name, count| declare(module, name, Linkage::Import, count, &[I32]);
        Ok(Self {
            try_write: import("ores_source_cli_channel_try_write_v2", 4)?,
            try_read: import("ores_source_cli_channel_try_read_v2", 5)?,
            depth: import("ores_source_cli_channel_depth_v2", 2)?,
            close: import("ores_source_cli_channel_close_v2", 1)?,
            read_result: import("ores_source_cli_channel_read_checked_result_v2", 3)?,
            write_result: import("ores_source_cli_channel_write_checked_result_v2", 1)?,
        })
    }
    pub(super) fn references(
        self,
        module: &mut ObjectModule,
        ctx: &mut cranelift_codegen::Context,
    ) -> ChannelProbeImports<FuncRef> {
        let mut r = |id| module.declare_func_in_func(id, &mut ctx.func);
        ChannelProbeImports {
            try_write: r(self.try_write),
            try_read: r(self.try_read),
            depth: r(self.depth),
            close: r(self.close),
            read_result: r(self.read_result),
            write_result: r(self.write_result),
        }
    }
}
/// Starting a channel operation for `nb`. Only a program that does it needs a runtime
/// which has this.
#[derive(Clone, Copy)]
pub(super) struct ChannelStartImports<T> {
    read: T,
    write: T,
}
impl ChannelStartImports<FuncId> {
    pub(super) fn declare(module: &mut ObjectModule) -> Result<Self, String> {
        let mut import = |name, count| declare(module, name, Linkage::Import, count, &[I32]);
        Ok(Self {
            read: import("atto_source_channel_start_read_v1", 2)?,
            write: import("atto_source_channel_start_write_v1", 4)?,
        })
    }
    pub(super) fn references(
        self,
        module: &mut ObjectModule,
        ctx: &mut cranelift_codegen::Context,
    ) -> ChannelStartImports<FuncRef> {
        let mut r = |id| module.declare_func_in_func(id, &mut ctx.func);
        ChannelStartImports {
            read: r(self.read),
            write: r(self.write),
        }
    }
}
impl PipeImports<FuncId> {
    pub(super) fn declare(module: &mut ObjectModule) -> Result<Self, String> {
        let mut import = |name, count| declare(module, name, Linkage::Import, count, &[I32]);
        Ok(Self {
            spawn: import("ores_source_cli_pipe_spawn", 6)?,
            spawn_workers: import("ores_source_cli_pipe_spawn_under_workers_v1", 6)?,
            open: import("ores_source_cli_pipe_open", 7)?,
            await_done: import("ores_source_cli_pipe_await_done", 2)?,
            done_result: import("ores_source_cli_pipe_done_result", 1)?,
            emit: import("ores_source_cli_pipe_emit", 3)?,
            emit_result: import("ores_source_cli_pipe_emit_result", 0)?,
        })
    }
    pub(super) fn references(
        &self,
        module: &mut ObjectModule,
        ctx: &mut cranelift_codegen::Context,
    ) -> PipeImports<FuncRef> {
        let mut r = |id| module.declare_func_in_func(id, &mut ctx.func);
        PipeImports {
            spawn: r(self.spawn),
            spawn_workers: r(self.spawn_workers),
            open: r(self.open),
            await_done: r(self.await_done),
            done_result: r(self.done_result),
            emit: r(self.emit),
            emit_result: r(self.emit_result),
        }
    }
}
#[derive(Clone, Copy)]
pub(super) struct LayoutData {
    pub(super) nodes: DataId,
    pub(super) edges: DataId,
    pub(super) layout: DataId,
}
pub(super) fn data(
    module: &mut ObjectModule,
    name: &str,
    bytes: Vec<u8>,
) -> Result<DataId, String> {
    let id = module
        .declare_data(name, Linkage::Local, false, false)
        .map_err(|e| e.to_string())?;
    let mut desc = DataDescription::new();
    desc.set_align(8);
    desc.define(bytes.into_boxed_slice());
    module.define_data(id, &desc).map_err(|e| e.to_string())?;
    Ok(id)
}
pub(super) fn put64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_ne_bytes());
}
pub(super) fn put32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_ne_bytes());
}
pub(super) fn fill_layout(bytes: &mut [u8], offset: usize, layout: &ActorValueLayout) {
    put64(bytes, offset + 8, layout.nodes.len() as u64);
    put64(bytes, offset + 24, layout.edges.len() as u64);
    put64(bytes, offset + 32, layout.root);
}
pub(super) fn reloc_layout(
    module: &ObjectModule,
    desc: &mut DataDescription,
    offset: u32,
    data: LayoutData,
) {
    let nodes = module.declare_data_in_data(data.nodes, desc);
    let edges = module.declare_data_in_data(data.edges, desc);
    desc.write_data_addr(offset, nodes, 0);
    desc.write_data_addr(offset + 16, edges, 0);
}
pub(super) fn declare_layouts(
    module: &mut ObjectModule,
    program: &Program,
) -> Result<BTreeMap<ActorValueLayout, LayoutData>, String> {
    let mut shapes = BTreeSet::new();
    for actor in &program.actors {
        if let Some(pipe) = &actor.pipe {
            shapes.insert(pipe.input_layout.clone());
            shapes.insert(pipe.output_layout.clone());
            shapes.extend(pipe.init_layouts.iter().cloned());
        }
        if let Some(generic) = &actor.generic
            && generic.v2
        {
            for protocol in &generic.protocols {
                shapes.insert(protocol.payload_layout.clone());
                shapes.insert(protocol.reply_layout.clone());
            }
            shapes.extend(generic.init_layouts.iter().cloned());
        }
    }
    for task in &program.tasks {
        shapes.extend(task.layout.iter().cloned());
    }
    shapes.extend(program.channels.iter().cloned());
    for thread in &program.threads {
        shapes.extend([thread.argument.clone(), thread.result.clone()]);
    }
    for actor in &program.mail_actors {
        let values = actor.messages.iter().chain(&actor.init);
        shapes.extend(values.chain(&actor.answers).cloned());
    }
    let mut layouts = BTreeMap::new();
    for (index, layout) in shapes.into_iter().enumerate() {
        let mut nodes = vec![0; layout.nodes.len() * 40];
        for (i, node) in layout.nodes.iter().enumerate() {
            let offset = i * 40;
            put32(&mut nodes, offset, node.kind);
            put64(&mut nodes, offset + 8, node.schema as u64);
            put64(&mut nodes, offset + 16, node.child_begin);
            put64(&mut nodes, offset + 24, node.child_count);
            put64(&mut nodes, offset + 32, node.writable_fields);
        }
        let edges = if layout.edges.is_empty() {
            vec![0; 8]
        } else {
            layout.edges.iter().flat_map(|n| n.to_ne_bytes()).collect()
        };
        let nodes = data(module, &format!("atto_v2_nodes_{index}"), nodes)?;
        let edges = data(module, &format!("atto_v2_edges_{index}"), edges)?;
        let id = module
            .declare_data(
                &format!("atto_v2_layout_{index}"),
                Linkage::Local,
                false,
                false,
            )
            .map_err(|e| e.to_string())?;
        let mut bytes = vec![0; 40];
        fill_layout(&mut bytes, 0, &layout);
        let mut desc = DataDescription::new();
        desc.set_align(8);
        desc.define(bytes.into_boxed_slice());
        let ids = LayoutData {
            nodes,
            edges,
            layout: id,
        };
        reloc_layout(module, &mut desc, 0, ids);
        module.define_data(id, &desc).map_err(|e| e.to_string())?;
        layouts.insert(layout, ids);
    }
    Ok(layouts)
}
#[derive(Clone, Copy)]
pub(super) struct AccessIds<T> {
    size: T,
    get: T,
    new_array: T,
    add: T,
}
impl AccessIds<FuncId> {
    pub(super) fn declare(module: &mut ObjectModule) -> Result<Self, String> {
        Ok(Self {
            size: declare(module, "atto_v2_array_size", Linkage::Local, 3, &[I32])?,
            get: declare(module, "atto_v2_array_get", Linkage::Local, 4, &[I32])?,
            new_array: declare(module, "atto_v2_array_new", Linkage::Local, 2, &[I32])?,
            add: declare(module, "atto_v2_array_add", Linkage::Local, 3, &[I32])?,
        })
    }
    pub(super) fn references(
        self,
        module: &mut ObjectModule,
        ctx: &mut cranelift_codegen::Context,
    ) -> AccessIds<FuncRef> {
        let mut r = |id| module.declare_func_in_func(id, &mut ctx.func);
        AccessIds {
            size: r(self.size),
            get: r(self.get),
            new_array: r(self.new_array),
            add: r(self.add),
        }
    }
    pub(super) fn emit(
        self,
        module: &mut ObjectModule,
        imports: &Imports<FuncId>,
    ) -> Result<(), String> {
        for (kind, id) in [
            (0, self.size),
            (1, self.get),
            (2, self.new_array),
            (3, self.add),
        ] {
            let mut ctx = module.make_context();
            ctx.func.signature = module
                .declarations()
                .get_function_decl(id)
                .signature
                .clone();
            let refs = imports.references(module, &mut ctx);
            let mut fbctx = FunctionBuilderContext::new();
            let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
            let entry = b.create_block();
            let fail = b.create_block();
            b.append_block_params_for_function_params(entry);
            b.switch_to_block(entry);
            b.seal_block(entry);
            let args = b.block_params(entry).to_vec();
            one_guard(&mut b, args[0], fail);
            let depth = constant(&mut b, 0);
            let mut lower = Lower {
                builder: &mut b,
                imports: refs,
                functions: vec![],
                prepared_outputs: vec![],
                serve_callbacks: BTreeMap::new(),
                task_callbacks: BTreeMap::new(),
                task_v2_prepare: BTreeMap::new(),
                value_layouts: ValueLayouts::default(),
                array_access: None,
                texts: BTreeMap::new(),
                locals: LocalStorage::Ssa(vec![]),
                array_context: Some(args[0]),
                array_frame: None,
                actor_heap: None,
                counters: Counters::Refused,
                row: None,
                entered: None,
                statement: Default::default(),
                frames: Default::default(),
                depth,
                breaks: vec![],
                continues: vec![],
                fail,
                exception: None,
                raised: None,
                protects: Vec::new(),
            };
            match kind {
                0 => {
                    one_guard(lower.builder, args[2], fail);
                    let size = lower.array_size(args[1])?;
                    lower
                        .builder
                        .ins()
                        .store(MemFlagsData::new(), size, args[2], 0);
                }
                1 => {
                    one_guard(lower.builder, args[3], fail);
                    let value = lower.array_read(args[1], args[2])?;
                    lower
                        .builder
                        .ins()
                        .store(MemFlagsData::new(), value, args[3], 0);
                }
                2 => {
                    one_guard(lower.builder, args[1], fail);
                    let array = lower.array_allocate(&[])?;
                    lower
                        .builder
                        .ins()
                        .store(MemFlagsData::new(), array, args[1], 0);
                }
                _ => {
                    let (region, token) = lower.writable_array(args[1])?;
                    let add = lower
                        .imports
                        .arrays
                        .as_ref()
                        .ok_or("E_V2_ARRAY_ACCESS")?
                        .add;
                    let status = call(lower.builder, add, &[region, token, args[2]]);
                    zero_guard(lower.builder, status, fail);
                }
            }
            let success = lower.builder.ins().iconst(I32, 1);
            lower.builder.ins().return_(&[success]);
            b.switch_to_block(fail);
            b.seal_block(fail);
            let denied = b.ins().iconst(I32, 0);
            b.ins().return_(&[denied]);
            b.finalize(module.target_config());
            module
                .define_function(id, &mut ctx)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}
impl AccessIds<FuncRef> {
    pub(super) fn store(self, b: &mut FunctionBuilder<'_>, context: Value, out: Value) {
        b.ins().store(MemFlagsData::new(), context, out, 0);
        for (offset, function) in [
            (8, self.size),
            (16, self.get),
            (24, self.new_array),
            (32, self.add),
        ] {
            let address = b.ins().func_addr(I64, function);
            b.ins().store(MemFlagsData::new(), address, out, offset);
        }
    }
}
impl Lower<'_, '_> {
    /// The handle of an operation that `nb` starts. The runtime copies the value here.
    pub(super) fn start_channel_operation(
        &mut self,
        op: CliOp,
        mut args: Vec<Value>,
    ) -> Result<Value, String> {
        let runtime = self
            .imports
            .channel_start
            .ok_or("E_CHANNEL_START_RUNTIME")?;
        let function = if op == CliOp::ChannelStartRead {
            runtime.read
        } else {
            args.push(self.value_access()?);
            runtime.write
        };
        Ok(self.http_out(function, args))
    }
    pub(super) fn future_operation(
        &mut self,
        op: CliOp,
        mut args: Vec<Value>,
    ) -> Result<Value, String> {
        let [watch, state, end, is_closed] = self.imports.futures.ok_or("E_FUTURE_RUNTIME")?;
        Ok(match op {
            CliOp::FutureWatch(many) => {
                let access = match many {
                    true => self.value_access()?,
                    false => constant(self.builder, 0),
                };
                args.insert(0, access);
                self.http_out(watch, args)
            }
            CliOp::FutureState => self.http_out(state, args),
            CliOp::ChannelIsClosed => self.http_out(is_closed, args),
            _ => {
                let status = call(self.builder, end, &[]);
                self.http_status(status);
                // The task is over: it leaves as one that failed, and ends cancelled.
                let leave = self.builder.ins().iconst(I32, 1);
                self.http_status(leave);
                constant(self.builder, 0)
            }
        })
    }
    pub(super) fn channel_probe_operation(
        &mut self,
        op: CliOp,
        args: Vec<Value>,
    ) -> Result<Value, String> {
        let runtime = self
            .imports
            .channel_probe
            .ok_or("E_CHANNEL_PROBE_RUNTIME")?;
        match op {
            CliOp::ChannelTryWrite(schema) => {
                let [channel, payload] = args.as_slice() else {
                    return Err("E_CHANNEL_PROBE_WRITE_ARITY".into());
                };
                let access = self.value_access()?;
                let outcome = self.http_out(runtime.try_write, vec![*channel, *payload, access]);
                let valid =
                    self.builder
                        .ins()
                        .icmp_imm_s(IntCC::UnsignedLessThanOrEqual, outcome, 3);
                let nonzero = self.builder.ins().icmp_imm_s(IntCC::NotEqual, outcome, 0);
                let valid = self.builder.ins().band(valid, nonzero);
                guard(self.builder, valid, self.fail);
                let accepted = self.builder.ins().icmp_imm_s(IntCC::Equal, outcome, 1);
                let absent = constant(self.builder, 0);
                // A failed atomic probe retains exactly the already-evaluated sender owner.
                let returned = self.builder.ins().select(accepted, absent, *payload);
                self.allocate_record(schema, 0, &[outcome, returned])
            }
            CliOp::ChannelTryRead(schema) | CliOp::ChannelTryReadResult(schema, _) => {
                let [channel] = args.as_slice() else {
                    return Err("E_CHANNEL_PROBE_READ_ARITY".into());
                };
                let access = self.value_access()?;
                let ready = self.cli_stack(1);
                let out = self.cli_stack(1);
                let error = self.cli_stack(2);
                let status = call(
                    self.builder,
                    runtime.try_read,
                    &[*channel, access, ready, out, error],
                );
                let trapped = if let CliOp::ChannelTryReadResult(_, result) = op {
                    Some(result)
                } else {
                    None
                };
                let branches = if trapped.is_some() {
                    let yes = self.builder.create_block();
                    let no = self.builder.create_block();
                    let join = self.builder.create_block();
                    self.builder.append_block_param(join, I64);
                    let success = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 1);
                    self.builder.ins().brif(success, yes, &[], no, &[]);
                    self.builder.switch_to_block(yes);
                    self.builder.seal_block(yes);
                    Some((no, join))
                } else {
                    self.http_status(status);
                    None
                };
                let tag = self.builder.ins().load(I64, MemFlagsData::new(), ready, 0);
                let valid = self
                    .builder
                    .ins()
                    .icmp_imm_s(IntCC::UnsignedLessThanOrEqual, tag, 1);
                guard(self.builder, valid, self.fail);
                let value = self.builder.ins().load(I64, MemFlagsData::new(), out, 0);
                let zero = constant(self.builder, 0);
                let value = self.builder.ins().select(tag, value, zero);
                let option = self.allocate_record(schema, 0, &[tag, value])?;
                if let (Some(result_schema), Some((no, join))) = (trapped, branches) {
                    let tag = constant(self.builder, 1);
                    let result = self.allocate_record(result_schema, 0, &[tag, option])?;
                    self.builder.ins().jump(join, &[BlockArg::Value(result)]);
                    self.builder.switch_to_block(no);
                    self.builder.seal_block(no);
                    let ordinary = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 2);
                    guard(self.builder, ordinary, self.fail);
                    let code = self.builder.ins().load(I64, MemFlagsData::new(), error, 0);
                    let message = self.builder.ins().load(I64, MemFlagsData::new(), error, 8);
                    let error = self.allocate_record(
                        crate::nominal_frontend::ERROR_SCHEMA,
                        0,
                        &[code, message],
                    )?;
                    let tag = constant(self.builder, 0);
                    let result = self.allocate_record(result_schema, 0, &[tag, error])?;
                    self.builder.ins().jump(join, &[BlockArg::Value(result)]);
                    self.builder.switch_to_block(join);
                    self.builder.seal_block(join);
                    Ok(self.builder.block_params(join)[0])
                } else {
                    Ok(option)
                }
            }
            CliOp::ChannelDepth => Ok(self.http_out(runtime.depth, args)),
            CliOp::ChannelClose => {
                let status = call(self.builder, runtime.close, &args);
                self.http_status(status);
                Ok(constant(self.builder, 0))
            }
            _ => Err("E_CHANNEL_PROBE_OPERATION".into()),
        }
    }
    pub(super) fn pipe_spawn(
        &mut self,
        index: usize,
        capacity: i64,
        selection: SupervisorSelection,
        args: &[Value],
    ) -> Result<Value, String> {
        let pipe = self.imports.pipe.as_ref().ok_or("E_PIPE_RUNTIME")?;
        let function = match selection {
            SupervisorSelection::Workers => pipe.spawn_workers,
            SupervisorSelection::InheritedLegacy => pipe.spawn,
        };
        let count = constant(self.builder, args.len() as i64);
        let ptr = if args.is_empty() {
            constant(self.builder, 0)
        } else {
            self.cli_stack_values(args)
        };
        let index = constant(self.builder, index as i64);
        let capacity = constant(self.builder, capacity);
        let access = self.value_access()?;
        Ok(self.http_out(function, vec![index, ptr, count, access, capacity]))
    }
    pub(super) fn pipe_open(
        &mut self,
        source: &Guest,
        actors: &[Guest],
        capacities: &[i64],
        schema: i64,
    ) -> Result<Value, String> {
        let source = self.expression(source)?;
        let mut refs = vec![];
        for actor in actors {
            refs.push(self.expression(actor)?);
        }
        let count = constant(self.builder, refs.len() as i64);
        let actors = self.cli_stack_values(&refs);
        let caps = capacities
            .iter()
            .map(|cap| constant(self.builder, *cap))
            .collect::<Vec<_>>();
        let cap_count = constant(self.builder, caps.len() as i64);
        let caps = self.cli_stack_values(&caps);
        let function = self.imports.pipe.as_ref().ok_or("E_PIPE_RUNTIME")?.open;
        self.cli_checked(
            function,
            vec![source, actors, count, caps, cap_count],
            schema,
            crate::nominal_frontend::PIPE_ERROR_SCHEMA,
            true,
        )
    }
    pub(super) fn value_access(&mut self) -> Result<Value, String> {
        let access = self.array_access.ok_or("E_V2_ARRAY_ACCESS")?;
        let context = self.array_context.ok_or("E_V2_ARRAY_OWNER")?;
        let out = self.cli_stack(5);
        access.store(self.builder, context, out);
        Ok(out)
    }
    pub(super) fn layout_pointer(&mut self, layout: &ActorValueLayout) -> Result<Value, String> {
        let global = *self
            .value_layouts
            .layouts
            .get(layout)
            .ok_or("E_V2_TRANSFER_LAYOUT")?;
        Ok(self.builder.ins().symbol_value(I64, global))
    }
    pub(super) fn channel_new(
        &mut self,
        layout: &ActorValueLayout,
        capacity: &Guest,
    ) -> Result<Value, String> {
        let capacity = self.expression(capacity)?;
        let layout = self.layout_pointer(layout)?;
        let function = self.imports.v2.as_ref().ok_or("E_V2_RUNTIME")?.channel_new;
        Ok(self.http_out(function, vec![capacity, layout]))
    }
    pub(super) fn task_spawn_v2(
        &mut self,
        index: usize,
        layout: &ActorValueLayout,
        actor_mask: u64,
        text_mask: u64,
        channel_mask: u64,
        captures: &[Guest],
    ) -> Result<Value, String> {
        let mut values = Vec::new();
        for capture in captures {
            values.push(self.expression(capture)?);
        }
        let (init, resume, retire) = *self.task_callbacks.get(&index).ok_or("E_TASK_CALLBACK")?;
        let (prepare, handed) = *self.task_v2_prepare.get(&index).ok_or("E_TASK_PREPARE")?;
        let task = self.imports.v2.as_ref().ok_or("E_V2_RUNTIME")?.task_spawn;
        let prepare = self.builder.ins().func_addr(I64, prepare);
        let init = self.builder.ins().func_addr(I64, init);
        let resume = self.builder.ins().func_addr(I64, resume);
        let retire = self.builder.ins().func_addr(I64, retire);
        let capture = if values.is_empty() {
            constant(self.builder, 0)
        } else {
            self.cli_stack_values(&values)
        };
        let count = constant(self.builder, values.len() as i64);
        let actor = constant(self.builder, actor_mask as i64);
        let text = constant(self.builder, text_mask as i64);
        let channel = constant(self.builder, channel_mask as i64);
        let layout = self.layout_pointer(layout)?;
        let task = self.http_out(
            task,
            vec![
                prepare, init, resume, retire, capture, count, actor, text, channel, layout,
            ],
        );
        self.hand_channels(task, handed, &values)
    }
    /// The channels that only bring a value to this task go away with the value.
    fn hand_channels(
        &mut self,
        task: Value,
        handed: u64,
        captures: &[Value],
    ) -> Result<Value, String> {
        for (bit, channel) in captures.iter().enumerate() {
            if handed >> bit & 1 == 1 {
                let hand = self.imports.hand_channel.ok_or("E_CHANNEL_RUNTIME")?;
                let status = call(self.builder, hand, &[*channel, task]);
                self.http_status(status);
            }
        }
        Ok(task)
    }
    pub(super) fn task_spawn_v3(
        &mut self,
        index: usize,
        layout: &ActorValueLayout,
        masks: [u64; 6],
        captures: &[Guest],
    ) -> Result<Value, String> {
        let mut values = Vec::new();
        for capture in captures {
            values.push(self.expression(capture)?);
        }
        let (init, resume, retire) = *self.task_callbacks.get(&index).ok_or("E_TASK_CALLBACK")?;
        let (prepare, handed) = *self.task_v2_prepare.get(&index).ok_or("E_TASK_PREPARE")?;
        let function = self.imports.nio.as_ref().ok_or("E_NIO_RUNTIME")?.task_spawn;
        let prepare = self.builder.ins().func_addr(I64, prepare);
        let init = self.builder.ins().func_addr(I64, init);
        let resume = self.builder.ins().func_addr(I64, resume);
        let retire = self.builder.ins().func_addr(I64, retire);
        let capture = self.cli_stack_values(&values);
        let count = constant(self.builder, values.len() as i64);
        let mut args = vec![prepare, init, resume, retire, capture, count];
        args.extend(
            masks
                .iter()
                .map(|mask| constant(self.builder, *mask as i64)),
        );
        args.push(self.layout_pointer(layout)?);
        let task = self.http_out(function, args);
        self.hand_channels(task, handed, &values)
    }
    pub(super) fn actor_v2_operation(
        &mut self,
        op: CliOp,
        mut args: Vec<Value>,
    ) -> Result<Value, String> {
        match op {
            CliOp::ActorStateGet(index, schema, take) => self.actor_state_get(index, schema, take),
            CliOp::ActorScalarStateSet(index) => {
                let [value] = args.as_slice() else {
                    return Err("E_STATE_SET_ARITY".into());
                };
                let slot = self.actor_state_slot(index)?;
                self.builder
                    .ins()
                    .store(MemFlagsData::new(), *value, slot, 0);
                Ok(constant(self.builder, 0))
            }
            CliOp::ActorStateSet(index, schema) => {
                let [value] = args.as_slice() else {
                    return Err("E_STATE_SET_ARITY".into());
                };
                self.actor_state_set(index, schema, *value)
            }
            CliOp::ActorSpawnV2(index, selection) => {
                let runtime = self.imports.v2.as_ref().ok_or("E_V2_RUNTIME")?;
                let function = match selection {
                    SupervisorSelection::Workers => runtime.spawn_workers,
                    SupervisorSelection::InheritedLegacy => runtime.spawn,
                };
                let access = self.value_access()?;
                let ptr = if args.is_empty() {
                    constant(self.builder, 0)
                } else {
                    self.cli_stack_values(&args)
                };
                let count = constant(self.builder, args.len() as i64);
                let index = constant(self.builder, index as i64);
                Ok(self.http_out(function, vec![index, ptr, count, access]))
            }
            CliOp::ActorRequestV2(protocol) => {
                let imports = self.imports.v2.as_ref().ok_or("E_V2_RUNTIME")?;
                let function = if args.len() == 3 {
                    imports.ask
                } else {
                    imports.request
                };
                let access = self.value_access()?;
                args.insert(1, constant(self.builder, protocol as i64));
                args.push(access);
                Ok(self.http_out(function, args))
            }
            CliOp::ActorStageReplyV2(schema) => {
                let function = self.imports.v2.as_ref().ok_or("E_V2_RUNTIME")?.stage;
                self.cli_checked(function, args, schema, REPLY_ERROR_SCHEMA, false)
            }
            CliOp::TaskScopeOpen => {
                let function = self.imports.v2.as_ref().ok_or("E_V2_RUNTIME")?.scope_open;
                Ok(self.http_out(function, args))
            }
            CliOp::TaskCancel(_) => {
                let function = self.imports.v2.as_ref().ok_or("E_V2_RUNTIME")?.task_cancel;
                let status = call(self.builder, function, &args);
                self.cli_success(status);
                Ok(constant(self.builder, 0))
            }
            _ => Err("E_V2_OPERATION_REQUIRES_CONTINUATION".into()),
        }
    }
    fn actor_state_slot(&mut self, index: usize) -> Result<Value, String> {
        let context = self.array_context.ok_or("E_ACTOR_STATE_CONTEXT")?;
        let state = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), context, ARRAY_ACTOR_STATE);
        one_guard(self.builder, state, self.fail);
        Ok(self.builder.ins().iadd_imm_s(state, (index * 16) as i64))
    }
    fn actor_state_get(&mut self, index: usize, schema: i64, take: bool) -> Result<Value, String> {
        let slot = self.actor_state_slot(index)?;
        let raw = self.builder.ins().load(I64, MemFlagsData::new(), slot, 0);
        let result = if schema == 0 {
            raw
        } else {
            let payload = self.builder.ins().load(I64, MemFlagsData::new(), slot, 8);
            let valid = self
                .builder
                .ins()
                .icmp_imm_s(IntCC::UnsignedLessThanOrEqual, raw, 1);
            guard(self.builder, valid, self.fail);
            self.allocate_record(schema, 0, &[raw, payload])?
        };
        if take {
            let zero = constant(self.builder, 0);
            self.builder.ins().store(MemFlagsData::new(), zero, slot, 0);
            self.builder.ins().store(MemFlagsData::new(), zero, slot, 8);
        }
        Ok(result)
    }
    fn actor_state_set(
        &mut self,
        index: usize,
        schema: i64,
        value: Value,
    ) -> Result<Value, String> {
        let slot = self.actor_state_slot(index)?;
        let previous = self.builder.ins().load(I64, MemFlagsData::new(), slot, 0);
        zero_guard(self.builder, previous, self.fail);
        if schema == 0 {
            self.builder
                .ins()
                .store(MemFlagsData::new(), value, slot, 0);
        } else {
            let tag = self.sum_tag(schema, value);
            let schema = constant(self.builder, schema);
            let field = constant(self.builder, 1);
            let payload = call(self.builder, self.imports.get, &[value, schema, field]);
            self.builder.ins().store(MemFlagsData::new(), tag, slot, 0);
            self.builder
                .ins()
                .store(MemFlagsData::new(), payload, slot, 8);
        }
        Ok(constant(self.builder, 0))
    }
    pub(super) fn actor_request_result_v2(&mut self, schema: i64) -> Result<Value, String> {
        let function = self
            .imports
            .v2
            .as_ref()
            .ok_or("E_V2_RUNTIME")?
            .request_result;
        let access = self.value_access()?;
        let receipt = self.cli_stack(5);
        let status = call(self.builder, function, &[access, receipt]);
        self.cli_success(status);
        self.materialize_actor_result(schema, receipt)
    }
    pub(super) fn materialize_actor_result(
        &mut self,
        schema: i64,
        receipt: Value,
    ) -> Result<Value, String> {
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

#[derive(Clone, Copy)]
enum CallbackKind {
    Prepare,
    Init,
    Receive,
    Retire,
    Begin,
    End,
}
fn callback(
    module: &mut ObjectModule,
    imports: &Imports<FuncId>,
    graph: &FunctionGraph<'_>,
    program: &Program,
    index: usize,
    kind: CallbackKind,
    texts: &BTreeMap<String, DataId>,
) -> Result<FuncId, String> {
    let actor = &program.actors[index];
    let contract = actor.generic.as_ref();
    let init_count = if let Some(pipe) = &actor.pipe {
        pipe.init_types.len()
    } else {
        contract.ok_or("E_ACTOR_V2_CONTRACT")?.init_types.len()
    };
    let (bytes, array_offset, state_offset) = if actor.pipe.is_some() {
        http_program::pipe_storage_layout(program, graph, index)?
    } else {
        (
            i64::from(ARRAY_CONTEXT_BYTES) + (actor.fields.len() * 16) as i64,
            0,
            i64::from(ARRAY_CONTEXT_BYTES),
        )
    };
    let (label, params, result_type) = match kind {
        CallbackKind::Prepare => ("prepare", 2, I32),
        CallbackKind::Init => ("init", 3, I64),
        CallbackKind::Receive => ("receive", 5, I64),
        CallbackKind::Retire => ("retire", 2, I64),
        CallbackKind::Begin => ("scratch_begin", 1, I32),
        CallbackKind::End => ("scratch_end", 1, I32),
    };
    let name = format!("atto_actor_v2_{index}_{label}");
    let id = if matches!(kind, CallbackKind::Retire) {
        let mut signature = module.make_signature();
        signature
            .params
            .extend([AbiParam::new(I64), AbiParam::new(I32)]);
        signature.returns.push(AbiParam::new(I64));
        module
            .declare_function(&name, Linkage::Local, &signature)
            .map_err(|e| e.to_string())?
    } else {
        declare(module, &name, Linkage::Local, params, &[result_type])?
    };
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(id)
        .signature
        .clone();
    let refs = imports.references(module, &mut ctx);
    let functions = graph
        .ids
        .iter()
        .map(|id| id.map(|id| module.declare_func_in_func(id, &mut ctx.func)))
        .collect();
    let texts = texts
        .iter()
        .map(|(text, id)| {
            (
                text.clone(),
                module.declare_data_in_func(*id, &mut ctx.func),
            )
        })
        .collect();
    let serve_callbacks = serve_refs(module, &mut ctx, graph);
    let task_callbacks = task_refs(module, &mut ctx, graph);
    let (task_v2_prepare, value_layouts, array_access) = v2_refs(module, &mut ctx, graph);
    let counters = graph.counters(module, &mut ctx);
    let mut fbctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = b.create_block();
    let fail = b.create_block();
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    b.seal_block(entry);
    let args = b.block_params(entry).to_vec();
    let outslot = b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 3));
    let out = b.ins().stack_addr(I64, outslot, 0);
    let zero = constant(&mut b, 0);
    b.ins().store(MemFlagsData::new(), zero, out, 0);
    let bytes = constant(&mut b, bytes);
    let align = constant(&mut b, 8);
    let status = call(
        &mut b,
        refs.v2.as_ref().ok_or("E_V2_RUNTIME")?.actor_storage,
        &[args[0], bytes, align, out],
    );
    let ok = b.ins().icmp_imm_s(IntCC::Equal, status, 1);
    guard(&mut b, ok, fail);
    let storage = b.ins().load(I64, MemFlagsData::new(), out, 0);
    one_guard(&mut b, storage, fail);
    let arrays = b.ins().iadd_imm_s(storage, array_offset);
    let state = b.ins().iadd_imm_s(storage, state_offset);
    let depth = control::entry_depth(&mut b, &refs, control::IN_ACTOR);
    let mut lower = Lower {
        builder: &mut b,
        imports: refs,
        functions,
        prepared_outputs: graph.prepared.to_vec(),
        serve_callbacks,
        task_callbacks,
        task_v2_prepare,
        value_layouts,
        array_access,
        texts,
        locals: LocalStorage::Ssa(vec![]),
        array_context: Some(arrays),
        array_frame: None,
        actor_heap: None,
        counters,
        row: None,
        entered: None,
        statement: Default::default(),
        frames: Default::default(),
        depth,
        breaks: vec![],
        continues: vec![],
        fail,
        exception: None,
        raised: None,
        protects: Vec::new(),
    };
    match kind {
        CallbackKind::Prepare => {
            one_guard(lower.builder, args[1], fail);
            init_array_context(lower.builder, arrays);
            lower
                .builder
                .ins()
                .store(MemFlagsData::new(), state, arrays, ARRAY_ACTOR_STATE);
            lower
                .array_access
                .ok_or("E_V2_ARRAY_ACCESS")?
                .store(lower.builder, arrays, args[1]);
        }
        CallbackKind::Init => {
            let valid = lower
                .builder
                .ins()
                .icmp_imm_s(IntCC::Equal, args[2], init_count as i64);
            guard(lower.builder, valid, fail);
            for (field, source) in actor.fields.iter().enumerate() {
                if source.has_initial && !matches!(source.ty, Ty::Option(_)) {
                    let initial = lower.expression(&source.initial)?;
                    lower.builder.ins().store(
                        MemFlagsData::new(),
                        initial,
                        state,
                        (field * 16) as i32,
                    );
                }
            }
            if let Some(function) = actor.init {
                if init_count != 0 {
                    one_guard(lower.builder, args[1], fail);
                }
                let mut actuals = vec![depth, arrays];
                for ordinal in 0..init_count {
                    actuals.push(lower.builder.ins().load(
                        I64,
                        MemFlagsData::new(),
                        args[1],
                        (ordinal * 8) as i32,
                    ));
                }
                let reference = lower.functions[function].ok_or("E_ACTOR_INIT_FUNCTION")?;
                let call = lower.builder.ins().call(reference, &actuals);
                let status = lower.builder.inst_results(call)[1];
                zero_guard(lower.builder, status, fail);
            }
        }
        CallbackKind::Receive => {
            let contract = contract.ok_or("E_ACTOR_V2_CONTRACT")?;
            one_guard(lower.builder, args[1], fail);
            one_guard(lower.builder, args[3], fail);
            one_guard(lower.builder, args[4], fail);
            let valid = lower.builder.ins().icmp_imm_s(
                IntCC::UnsignedLessThan,
                args[2],
                contract.protocols.len() as i64,
            );
            guard(lower.builder, valid, fail);
            let mail = lower.allocate_record(MAIL_SCHEMA, 0, &[args[1], args[3], args[2]])?;
            let function = lower.functions[actor.function].ok_or("E_ACTOR_RECEIVE_FUNCTION")?;
            let call = lower.builder.ins().call(function, &[depth, arrays, mail]);
            let value = lower.builder.inst_results(call)[0];
            let status = lower.builder.inst_results(call)[1];
            let panicked = lower.imports.cli.as_ref().map(|cli| cli.panicked);
            generic_actor::receive_guard(lower.builder, panicked, status, value, fail);
            if actor.unary {
                lower
                    .builder
                    .ins()
                    .store(MemFlagsData::new(), value, args[4], 0);
            }
        }
        CallbackKind::Begin => http_program::begin_array_scratch(lower.builder, arrays, fail),
        CallbackKind::End => http_program::end_array_scratch(
            lower.builder,
            lower.imports.arrays.as_ref().ok_or("E_V2_ARRAY_ABI")?,
            arrays,
        ),
        CallbackKind::Retire => {
            let done = lower.builder.create_block();
            lower.builder.append_block_param(done, I32);
            let zero = lower.builder.ins().iconst(I32, 0);
            if let Some(function) = actor.retire {
                let live = lower.builder.create_block();
                let initialized = lower.builder.ins().icmp_imm_s(IntCC::Equal, args[1], 1);
                lower
                    .builder
                    .ins()
                    .brif(initialized, live, &[], done, &[BlockArg::Value(zero)]);
                lower.builder.switch_to_block(live);
                lower.builder.seal_block(live);
                let function = lower.functions[function].ok_or("E_ACTOR_RETIRE_FUNCTION")?;
                let call = lower.builder.ins().call(function, &[depth, arrays]);
                let status = lower.builder.inst_results(call)[1];
                lower.builder.ins().jump(done, &[BlockArg::Value(status)]);
            } else {
                lower.builder.ins().jump(done, &[BlockArg::Value(zero)]);
            }
            lower.builder.switch_to_block(done);
            lower.builder.seal_block(done);
            let status = lower.builder.block_params(done)[0];
            close_arrays(
                lower.builder,
                lower.imports.arrays.as_ref().ok_or("E_V2_ARRAY_ABI")?,
                arrays,
            );
            zero_guard(lower.builder, status, fail);
        }
    }
    let success = lower
        .builder
        .ins()
        .iconst(result_type, if result_type == I32 { 1 } else { 2 });
    lower.builder.ins().return_(&[success]);
    b.switch_to_block(fail);
    b.seal_block(fail);
    let denied = b.ins().iconst(result_type, 0);
    b.ins().return_(&[denied]);
    b.finalize(module.target_config());
    module
        .define_function(id, &mut ctx)
        .map_err(|e| e.to_string())?;
    Ok(id)
}
fn layout_table(
    module: &mut ObjectModule,
    graph: &FunctionGraph<'_>,
    name: &str,
    layouts: &[&ActorValueLayout],
) -> Result<DataId, String> {
    let id = module
        .declare_data(name, Linkage::Local, false, false)
        .map_err(|e| e.to_string())?;
    let mut bytes = vec![0; 40 * layouts.len()];
    for (index, layout) in layouts.iter().enumerate() {
        fill_layout(&mut bytes, index * 40, layout);
    }
    let mut desc = DataDescription::new();
    desc.set_align(8);
    desc.define(bytes.into_boxed_slice());
    for (index, layout) in layouts.iter().enumerate() {
        reloc_layout(
            module,
            &mut desc,
            (index * 40) as u32,
            *graph.layouts.get(*layout).ok_or("E_V2_LAYOUT_TABLE")?,
        );
    }
    module.define_data(id, &desc).map_err(|e| e.to_string())?;
    Ok(id)
}
pub(super) fn emit_descriptors(
    module: &mut ObjectModule,
    imports: &Imports<FuncId>,
    graph: &FunctionGraph<'_>,
    program: &Program,
    texts: &BTreeMap<String, DataId>,
) -> Result<(), String> {
    // General actors have a table of their own.
    let mixed = |actor: &ActorSignature| {
        actor.pipe.is_none()
            && actor.mail.is_none()
            && !actor.generic.as_ref().is_some_and(|g| g.v2)
    };
    if program.actors.iter().any(mixed) {
        return Err("E_V2_ACTOR_INVENTORY_MIXED".into());
    }
    let mut descriptors = Vec::new();
    for (index, actor) in program
        .actors
        .iter()
        .enumerate()
        .filter(|(_, a)| a.generic.is_some())
    {
        let contract = actor.generic.as_ref().unwrap();
        let name = data(
            module,
            &format!("atto_actor_v2_name_{index}"),
            actor.name.as_bytes().to_vec(),
        )?;
        let protocols = contract
            .protocols
            .iter()
            .flat_map(|p| [&p.payload_layout, &p.reply_layout])
            .collect::<Vec<_>>();
        let protocols = layout_table(
            module,
            graph,
            &format!("atto_actor_v2_protocols_{index}"),
            &protocols,
        )?;
        let init_shapes = if contract.init_layouts.is_empty() {
            None
        } else {
            Some(layout_table(
                module,
                graph,
                &format!("atto_actor_v2_init_shapes_{index}"),
                &contract.init_layouts.iter().collect::<Vec<_>>(),
            )?)
        };
        let callbacks = [
            CallbackKind::Prepare,
            CallbackKind::Init,
            CallbackKind::Receive,
            CallbackKind::Retire,
            CallbackKind::Begin,
            CallbackKind::End,
        ]
        .map(|kind| callback(module, imports, graph, program, index, kind, texts));
        let callbacks = callbacks.into_iter().collect::<Result<Vec<_>, _>>()?;
        descriptors.push((index, name, protocols, init_shapes, callbacks));
    }
    let count = declare(
        module,
        "oreslang_source_actor_count_v2",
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
    let n = constant(&mut b, descriptors.len() as i64);
    b.ins().return_(&[n]);
    b.finalize(module.target_config());
    module
        .define_function(count, &mut ctx)
        .map_err(|e| e.to_string())?;
    let id = declare(
        module,
        "oreslang_source_actor_descriptor_v2",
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
        .map(|(index, name, protocols, init, callbacks)| {
            (
                *index,
                module.declare_data_in_func(*name, &mut ctx.func),
                module.declare_data_in_func(*protocols, &mut ctx.func),
                init.map(|id| module.declare_data_in_func(id, &mut ctx.func)),
                callbacks
                    .iter()
                    .map(|id| module.declare_func_in_func(*id, &mut ctx.func))
                    .collect::<Vec<_>>(),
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
    let size = b.ins().icmp_imm_s(IntCC::Equal, args[1], 120);
    let out = b.ins().icmp_imm_s(IntCC::NotEqual, args[2], 0);
    let valid = b.ins().band(size, out);
    guard(&mut b, valid, fail);
    for (index, (actor_index, name, protocols, init, callbacks)) in refs.into_iter().enumerate() {
        let actor = &program.actors[actor_index];
        let contract = actor.generic.as_ref().unwrap();
        let selected = b.ins().icmp_imm_s(IntCC::Equal, args[0], index as i64);
        let write = b.create_block();
        let next = b.create_block();
        b.ins().brif(selected, write, &[], next, &[]);
        b.switch_to_block(write);
        b.seal_block(write);
        for (off, value) in [
            (0, 2),
            (4, 120),
            (56, i64::from(actor.unary)),
            (
                60,
                i64::from(actor.serial) | i64::from(actor.converses) << 1,
            ),
            (64, 0),
            (68, 0),
        ] {
            let value = b.ins().iconst(I32, value);
            b.ins().store(MemFlagsData::new(), value, args[2], off);
        }
        let name = b.ins().symbol_value(I64, name);
        let protocols = b.ins().symbol_value(I64, protocols);
        let init = if let Some(init) = init {
            b.ins().symbol_value(I64, init)
        } else {
            constant(&mut b, 0)
        };
        let name_len = constant(&mut b, actor.name.len() as i64);
        let protocol_count = constant(&mut b, contract.protocols.len() as i64);
        let init_count = constant(&mut b, contract.init_layouts.len() as i64);
        for (off, value) in [
            (8, name),
            (16, name_len),
            (24, protocols),
            (32, protocol_count),
            (40, init),
            (48, init_count),
        ] {
            b.ins().store(MemFlagsData::new(), value, args[2], off);
        }
        for (index, callback) in callbacks.into_iter().enumerate() {
            let ptr = b.ins().func_addr(I64, callback);
            b.ins()
                .store(MemFlagsData::new(), ptr, args[2], 72 + (index as i32 * 8));
        }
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

/// Emit the immutable typed stage descriptor separately from unary request
/// actors. The runtime validates these source-derived shapes before admission.
pub(super) fn emit_pipe_descriptors(
    module: &mut ObjectModule,
    imports: &Imports<FuncId>,
    graph: &FunctionGraph<'_>,
    program: &Program,
    texts: &BTreeMap<String, DataId>,
) -> Result<(), String> {
    let mut descriptors = Vec::new();
    for (index, actor) in program.actors.iter().enumerate() {
        let Some(pipe) = &actor.pipe else { continue };
        let (receive, resume, cancel) =
            http_program::emit_pipe_receive(module, imports, graph, program, index, texts)?;
        let prepare = callback(
            module,
            imports,
            graph,
            program,
            index,
            CallbackKind::Prepare,
            texts,
        )?;
        let init = callback(
            module,
            imports,
            graph,
            program,
            index,
            CallbackKind::Init,
            texts,
        )?;
        let retire = callback(
            module,
            imports,
            graph,
            program,
            index,
            CallbackKind::Retire,
            texts,
        )?;
        let begin = callback(
            module,
            imports,
            graph,
            program,
            index,
            CallbackKind::Begin,
            texts,
        )?;
        let end = callback(
            module,
            imports,
            graph,
            program,
            index,
            CallbackKind::End,
            texts,
        )?;
        let name = data(
            module,
            &format!("atto_pipe_name_{index}"),
            actor.name.as_bytes().to_vec(),
        )?;
        let init_shapes = if pipe.init_layouts.is_empty() {
            None
        } else {
            Some(layout_table(
                module,
                graph,
                &format!("atto_pipe_init_layouts_{index}"),
                &pipe.init_layouts.iter().collect::<Vec<_>>(),
            )?)
        };
        descriptors.push((
            index,
            name,
            init_shapes,
            [prepare, init, receive, resume, cancel, retire, begin, end],
        ));
    }
    let count = declare(
        module,
        "oreslang_source_pipe_actor_count_v1",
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
    let n = constant(&mut b, descriptors.len() as i64);
    b.ins().return_(&[n]);
    b.finalize(module.target_config());
    module
        .define_function(count, &mut ctx)
        .map_err(|e| e.to_string())?;
    let id = declare(
        module,
        "oreslang_source_pipe_actor_descriptor_v1",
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
    let mut refs = Vec::new();
    for (index, name, init, callbacks) in descriptors {
        let pipe = program.actors[index].pipe.as_ref().unwrap();
        let mut layouts = vec![];
        for layout in [&pipe.input_layout, &pipe.output_layout] {
            let value = *graph.layouts.get(layout).ok_or("E_PIPE_LAYOUT")?;
            layouts.push((
                module.declare_data_in_func(value.nodes, &mut ctx.func),
                module.declare_data_in_func(value.edges, &mut ctx.func),
            ));
        }
        let name = module.declare_data_in_func(name, &mut ctx.func);
        let init = init.map(|id| module.declare_data_in_func(id, &mut ctx.func));
        let callbacks = callbacks.map(|id| module.declare_func_in_func(id, &mut ctx.func));
        refs.push((index, name, init, layouts, callbacks));
    }
    let mut fbctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = b.create_block();
    let fail = b.create_block();
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    b.seal_block(entry);
    let args = b.block_params(entry).to_vec();
    let size = b.ins().icmp_imm_s(IntCC::Equal, args[1], 192);
    let out = b.ins().icmp_imm_s(IntCC::NotEqual, args[2], 0);
    let valid = b.ins().band(size, out);
    guard(&mut b, valid, fail);
    for (ordinal, (index, name, init, layouts, callbacks)) in refs.into_iter().enumerate() {
        let actor = &program.actors[index];
        let pipe = actor.pipe.as_ref().unwrap();
        let selected = b.ins().icmp_imm_s(IntCC::Equal, args[0], ordinal as i64);
        let write = b.create_block();
        let next = b.create_block();
        b.ins().brif(selected, write, &[], next, &[]);
        b.switch_to_block(write);
        b.seal_block(write);
        for (off, value) in [(0, 1), (4, 192)] {
            let value = b.ins().iconst(I32, value);
            b.ins().store(MemFlagsData::new(), value, args[2], off);
        }
        let name = b.ins().symbol_value(I64, name);
        let init = if let Some(init) = init {
            b.ins().symbol_value(I64, init)
        } else {
            constant(&mut b, 0)
        };
        let name_len = constant(&mut b, actor.name.len() as i64);
        let init_count = constant(&mut b, pipe.init_types.len() as i64);
        let mask = constant(&mut b, pipe.init_actor_mask as i64);
        for (off, value) in [
            (8, name),
            (16, name_len),
            (104, init),
            (112, init_count),
            (120, mask),
        ] {
            b.ins().store(MemFlagsData::new(), value, args[2], off);
        }
        for (i, (layout, (nodes, edges))) in [&pipe.input_layout, &pipe.output_layout]
            .into_iter()
            .zip(layouts)
            .enumerate()
        {
            let offset = 24 + i as i32 * 40;
            let nodes = b.ins().symbol_value(I64, nodes);
            let edges = b.ins().symbol_value(I64, edges);
            let node_count = constant(&mut b, layout.nodes.len() as i64);
            let edge_count = constant(&mut b, layout.edges.len() as i64);
            let root = constant(&mut b, layout.root as i64);
            for (off, value) in [
                (0, nodes),
                (8, node_count),
                (16, edges),
                (24, edge_count),
                (32, root),
            ] {
                b.ins()
                    .store(MemFlagsData::new(), value, args[2], offset + off);
            }
        }
        for (i, callback) in callbacks.into_iter().enumerate() {
            let ptr = b.ins().func_addr(I64, callback);
            b.ins()
                .store(MemFlagsData::new(), ptr, args[2], 128 + i as i32 * 8);
        }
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
