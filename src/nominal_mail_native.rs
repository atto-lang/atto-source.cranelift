//! General actor calls and the exported descriptor table read by the runtime
//! (NativeSourceMailActorsV1.h).
use super::actor_code::ActorCode;
use super::actor_v2::{LayoutData, data, fill_layout, put32, put64, reloc_layout};
use super::*;
use crate::nominal_frontend::{
    CliOp, MailActorProgram, REPLY_ERROR_SCHEMA, SEND_ERROR_SCHEMA, Says, SupervisorSelection,
};
use cranelift_module::DataId;

const DESCRIPTOR: usize = 176;
/// AttoSourceMailContractV1: version and size, then three texts.
const CONTRACT: usize = 56;

#[derive(Clone, Copy)]
pub(super) struct MailImports<T> {
    spawn: T,
    bounded_spawn: T,
    send: T,
    reserve: T,
    restarted: T,
    commit: T,
    start: T,
    slot_drop: T,
    targets: T,
    broadcast: T,
    /// Only in an object for debugging: what spawns or sends, what fails, and
    /// what goes on from a failure or waits.
    site: Option<T>,
    fault: Option<T>,
    caught: Option<T>,
    wait: Option<T>,
    report: T,
    state_get: T,
    state_set: T,
    /// Only in a program with `self.send`.
    output: Option<T>,
    /// Only in a program where such an actor answers requests.
    request: Option<T>,
    reply: Option<T>,
    /// Only in a program that keeps arrays in actor state, so that every
    /// other program links with a runtime that has none.
    arrays: Option<StateArrayImports<T>>,
}
#[derive(Clone, Copy)]
struct StateArrayImports<T> {
    attach: T,
    touch: T,
    assign: T,
}
impl MailImports<FuncId> {
    pub(super) fn declare(module: &mut ObjectModule, program: &Program) -> Result<Self, String> {
        let mut import = |name, count| declare(module, name, Linkage::Import, count, &[I32]);
        let answers = program
            .mail_actors
            .iter()
            .any(|actor| !actor.answers.is_empty());
        Ok(Self {
            spawn: import("ores_source_mail_spawn", 6)?,
            bounded_spawn: import("ores_source_mail_spawn_bounded", 7)?,
            send: import("ores_source_mail_send", 6)?,
            restarted: import("ores_source_mail_restarted", 1)?,
            commit: import("ores_source_mail_commit", 1)?,
            reserve: import("ores_source_mail_reserve", 2)?,
            start: import("ores_source_mail_start", 4)?,
            slot_drop: import("ores_source_mail_slot_drop", 1)?,
            targets: import("ores_source_mail_targets", 3)?,
            broadcast: import("ores_source_mail_broadcast", 4)?,
            report: import("ores_source_mail_report", 4)?,
            site: None,
            fault: None,
            caught: None,
            wait: None,
            state_get: import("ores_source_mail_state_get", 2)?,
            state_set: import("ores_source_mail_state_set", 2)?,
            output: program
                .mail_actors
                .iter()
                .any(|actor| actor.outputs)
                .then(|| import("atto_source_mail_output_v1", 2))
                .transpose()?,
            request: answers
                .then(|| import("atto_source_mail_request_v1", 8))
                .transpose()?,
            reply: answers
                .then(|| import("atto_source_mail_reply_v1", 4))
                .transpose()?,
            arrays: program
                .mail_actors
                .iter()
                .any(|actor| actor.state_arrays() != 0)
                .then(|| {
                    Ok::<_, String>(StateArrayImports {
                        attach: import("ores_source_mail_state_arrays", 3)?,
                        touch: import("ores_source_mail_state_touch", 2)?,
                        assign: import("ores_source_mail_state_assign", 3)?,
                    })
                })
                .transpose()?,
        })
    }
    /// Lets spawns, sends and failures say which statement they are.
    /// A program that catches nothing, or never waits, also links with a runtime
    /// that cannot record it.
    pub(super) fn declare_sites(
        &mut self,
        module: &mut ObjectModule,
        says: Says,
    ) -> Result<(), String> {
        let mut import = |name, count| declare(module, name, Linkage::Import, count, &[]);
        self.site = Some(import("atto_source_mail_site_v1", 2)?);
        self.fault = Some(import("atto_source_mail_fault_v1", 3)?);
        if says.catches {
            self.caught = Some(import("atto_source_mail_caught_v1", 2)?);
        }
        if says.waits {
            self.wait = Some(import("atto_source_mail_wait_v1", 2)?);
        }
        Ok(())
    }
    pub(super) fn references(
        self,
        module: &mut ObjectModule,
        ctx: &mut cranelift_codegen::Context,
    ) -> MailImports<FuncRef> {
        let mut r = |id| module.declare_func_in_func(id, &mut ctx.func);
        MailImports {
            spawn: r(self.spawn),
            bounded_spawn: r(self.bounded_spawn),
            send: r(self.send),
            restarted: r(self.restarted),
            commit: r(self.commit),
            reserve: r(self.reserve),
            start: r(self.start),
            slot_drop: r(self.slot_drop),
            targets: r(self.targets),
            broadcast: r(self.broadcast),
            report: r(self.report),
            site: self.site.map(&mut r),
            fault: self.fault.map(&mut r),
            caught: self.caught.map(&mut r),
            wait: self.wait.map(&mut r),
            state_get: r(self.state_get),
            state_set: r(self.state_set),
            output: self.output.map(&mut r),
            request: self.request.map(&mut r),
            reply: self.reply.map(&mut r),
            arrays: self.arrays.map(|arrays| StateArrayImports {
                attach: r(arrays.attach),
                touch: r(arrays.touch),
                assign: r(arrays.assign),
            }),
        }
    }
}

/// The arrays an actor keeps in its state, when `task` is one of its hooks.
/// They take the first region of the hook's array table.
pub(super) fn state_arrays(program: &Program, task: usize) -> usize {
    let runs = |actor: &&MailActorProgram| {
        actor.start == task || actor.receive == task || actor.tear_down == Some(task)
    };
    let actor = program.mail_actors.iter().find(runs);
    actor.map_or(0, MailActorProgram::state_arrays)
}
/// Array and region counts of a hook that holds nothing but the actor's arrays.
pub(super) fn array_marks(program: &Program, task: usize) -> (i64, i64) {
    match state_arrays(program, task) {
        0 => (0, 0),
        _ => (ARRAYS_PER_REGION, 1),
    }
}
/// Names the actor's region and arrays in a new hook's table.
pub(super) fn attach_state_arrays(
    builder: &mut FunctionBuilder<'_>,
    imports: &Imports<FuncRef>,
    context: Value,
    arrays: usize,
    fail: Block,
) -> Result<(), String> {
    let mail = imports.mail.as_ref().ok_or("E_MAIL_ACTOR_RUNTIME")?;
    let runtime = mail.arrays.ok_or("E_MAIL_STATE_ARRAYS")?;
    let count = constant(builder, arrays as i64);
    let region = builder.ins().iadd_imm_s(context, i64::from(ARRAY_REGIONS));
    let tokens = builder.ins().iadd_imm_s(context, i64::from(ARRAY_TOKENS));
    let status = call(builder, runtime.attach, &[count, region, tokens]);
    let attached = builder.ins().icmp_imm_s(IntCC::Equal, status, 1);
    guard(builder, attached, fail);
    let generation = constant(builder, first_array_generation());
    for at in 0..arrays {
        let offset = ARRAY_GENERATIONS + at as i32 * 8;
        builder
            .ins()
            .store(MemFlagsData::new(), generation, context, offset);
    }
    for (offset, count) in [(ARRAY_COUNT, ARRAYS_PER_REGION), (REGION_COUNT, 1)] {
        let count = constant(builder, count);
        builder
            .ins()
            .store(MemFlagsData::new(), count, context, offset);
    }
    // The runtime gives out the slots of this table.
    let none = constant(builder, -1);
    restore_freed(builder, context, none);
    Ok(())
}

impl Lower<'_, '_> {
    /// Tells the runtime which statement the next spawn or send comes from.
    fn mail_site(&mut self, site: Option<u32>) -> Result<(), String> {
        if let (Counters::Sites(list, rows, _), Some(site)) = (self.counters, site) {
            let mail = self.imports.mail.as_ref().ok_or("E_MAIL_ACTOR_RUNTIME")?;
            let runtime = mail.site.ok_or("E_MAIL_ACTOR_RUNTIME")?;
            let SiteRow::Statement(row) = rows[site as usize] else {
                return Err("E_COVERAGE_INVENTORY: a statement has no row".into());
            };
            let list = self.builder.ins().symbol_value(I64, list);
            let row = constant(self.builder, i64::from(row));
            self.builder.ins().call(runtime, &[list, row]);
        }
        Ok(())
    }
    /// Tells the runtime that the current statement is about to fail, and why.
    pub(super) fn failure(&mut self, reason: control::Reason) {
        let Some(row) = self.statement.row else {
            return;
        };
        let runtime = self.imports.mail.as_ref().and_then(|mail| mail.fault);
        if let (Counters::Sites(list, ..), Some(runtime)) = (self.counters, runtime) {
            let list = self.builder.ins().symbol_value(I64, list);
            let row = constant(self.builder, i64::from(row));
            let reason = constant(self.builder, reason as i64);
            self.builder.ins().call(runtime, &[list, row, reason]);
        }
    }
    /// Tells the runtime that the program goes on from a failure, in the
    /// current statement.
    pub(super) fn caught(&mut self) {
        self.say(self.imports.mail.as_ref().and_then(|mail| mail.caught));
    }
    /// Tells the runtime that the program is about to wait in the current statement.
    pub(super) fn waits(&mut self) {
        self.say(self.imports.mail.as_ref().and_then(|mail| mail.wait));
    }
    fn say(&mut self, runtime: Option<FuncRef>) {
        if let (Counters::Sites(list, ..), Some(runtime), Some(row)) =
            (self.counters, runtime, self.statement.row)
        {
            let list = self.builder.ins().symbol_value(I64, list);
            let row = constant(self.builder, i64::from(row));
            self.builder.ins().call(runtime, &[list, row]);
        }
    }
    /// Ends the current step of a receive at an `await`. A parked wait commits
    /// as it parks; one whose work is already done commits here. Returns the
    /// status it was given.
    pub(super) fn await_commit(&mut self, status: Value) -> Value {
        match self.imports.mail {
            Some(runtime) => {
                let wide = if self.builder.func.dfg.value_type(status) == I32 {
                    self.builder.ins().uextend(I64, status)
                } else {
                    status
                };
                call(self.builder, runtime.commit, &[wide])
            }
            None => status,
        }
    }
    /// The layout of what message `ordinal` of an actor is answered with.
    fn mail_answer(&mut self, actor: usize, ordinal: usize) -> Result<Value, String> {
        let answers = self.value_layouts.answers.get(actor);
        let layout = *answers
            .and_then(|all| all.get(ordinal))
            .ok_or("E_MAIL_ANSWER")?;
        Ok(self.builder.ins().symbol_value(I64, layout))
    }
    pub(super) fn mail_operation(&mut self, op: CliOp, args: Vec<Value>) -> Result<Value, String> {
        let runtime = self.imports.mail.ok_or("E_MAIL_ACTOR_RUNTIME")?;
        match op {
            CliOp::MailSpawn(ordinal, selection, site, capacity) => {
                self.mail_site(site)?;
                let access = self.value_access()?;
                let ptr = if args.is_empty() {
                    constant(self.builder, 0)
                } else {
                    self.cli_stack_values(&args)
                };
                let ordinal = constant(self.builder, ordinal as i64);
                let count = constant(self.builder, args.len() as i64);
                let workers = constant(
                    self.builder,
                    i64::from(selection == SupervisorSelection::Workers),
                );
                let mut values = vec![ordinal, ptr, count, access, workers];
                if let Some(capacity) = capacity {
                    values.push(constant(self.builder, i64::from(capacity)));
                    Ok(self.http_out(runtime.bounded_spawn, values))
                } else {
                    Ok(self.http_out(runtime.spawn, values))
                }
            }
            CliOp::MailSend(_, ordinal, schema, site) => {
                self.mail_site(site)?;
                let [actor, payload] = args.as_slice() else {
                    return Err("E_MAIL_SEND_ARITY".into());
                };
                let access = self.value_access()?;
                let ordinal = constant(self.builder, ordinal as i64);
                self.cli_checked(
                    runtime.send,
                    vec![*actor, ordinal, *payload, access],
                    schema,
                    SEND_ERROR_SCHEMA,
                    true,
                )
            }
            CliOp::MailRequest(actor, ordinal, site) => {
                self.mail_site(site)?;
                let (target, payload, limit) = match args.as_slice() {
                    [target, payload] => (*target, *payload, None),
                    [target, payload, limit] => (*target, *payload, Some(*limit)),
                    _ => return Err("E_MAIL_REQUEST_ARITY".into()),
                };
                let access = self.value_access()?;
                let reply = self.mail_answer(actor, ordinal)?;
                let ordinal = constant(self.builder, ordinal as i64);
                let limited = constant(self.builder, i64::from(limit.is_some()));
                let limit = limit.unwrap_or(limited);
                let request = runtime.request.ok_or("E_MAIL_ACTOR_RUNTIME")?;
                let values = vec![target, ordinal, payload, access, reply, limited, limit];
                Ok(self.http_out(request, values))
            }
            CliOp::MailReply(actor, ordinal, schema) => {
                let [value] = args.as_slice() else {
                    return Err("E_MAIL_REPLY_ARITY".into());
                };
                let access = self.value_access()?;
                let layout = self.mail_answer(actor, ordinal)?;
                let reply = runtime.reply.ok_or("E_MAIL_ACTOR_RUNTIME")?;
                let values = vec![*value, layout, access];
                self.cli_checked(reply, values, schema, REPLY_ERROR_SCHEMA, false)
            }
            CliOp::MailRestarted => Ok(self.http_out(runtime.restarted, vec![])),
            CliOp::MailReserve(ordinal) => {
                let ordinal = constant(self.builder, ordinal as i64);
                Ok(self.http_out(runtime.reserve, vec![ordinal]))
            }
            CliOp::MailStart(site) => {
                self.mail_site(site)?;
                let (slot, init) = args.split_first().ok_or("E_MAIL_START_ARITY")?;
                let access = self.value_access()?;
                let ptr = if init.is_empty() {
                    constant(self.builder, 0)
                } else {
                    self.cli_stack_values(init)
                };
                let count = constant(self.builder, init.len() as i64);
                let status = call(self.builder, runtime.start, &[*slot, ptr, count, access]);
                self.cli_success(status);
                Ok(constant(self.builder, 0))
            }
            CliOp::MailSlotDrop => {
                let status = call(self.builder, runtime.slot_drop, &args);
                self.cli_success(status);
                Ok(constant(self.builder, 0))
            }
            CliOp::MailTargets => Ok(self.http_out(runtime.targets, args)),
            CliOp::MailBroadcast(site) => {
                self.mail_site(site)?;
                let [entries, payload] = args.as_slice() else {
                    return Err("E_MAIL_BROADCAST_ARITY".into());
                };
                let access = self.value_access()?;
                Ok(self.http_out(runtime.broadcast, vec![*entries, *payload, access]))
            }
            CliOp::MailReport => Ok(self.http_out(runtime.report, args)),
            CliOp::MailStateGet(index) => {
                let index = constant(self.builder, index as i64);
                Ok(self.http_out(runtime.state_get, vec![index]))
            }
            CliOp::MailStateSet(index) => {
                let [value] = args.as_slice() else {
                    return Err("E_MAIL_STATE_ARITY".into());
                };
                let index = constant(self.builder, index as i64);
                let status = call(self.builder, runtime.state_set, &[index, *value]);
                self.cli_success(status);
                Ok(constant(self.builder, 0))
            }
            CliOp::MailOutput(kind) => {
                let output = runtime.output.ok_or("E_MAIL_OUTPUT")?;
                let [value] = args.as_slice() else {
                    return Err("E_MAIL_OUTPUT_ARITY".into());
                };
                let kind = constant(self.builder, kind);
                let status = call(self.builder, output, &[kind, *value]);
                self.cli_success(status);
                Ok(constant(self.builder, 0))
            }
            CliOp::MailStateArray(index, touch) => {
                let arrays = runtime.arrays.ok_or("E_MAIL_STATE_ARRAYS")?;
                if touch != 0 {
                    let first = constant(self.builder, index as i64);
                    let count = constant(self.builder, touch as i64);
                    let status = call(self.builder, arrays.touch, &[first, count]);
                    self.cli_success(status);
                }
                let handle = first_array_generation() << ARRAY_SLOT_BITS | (index as i64 + 1);
                Ok(constant(self.builder, handle))
            }
            CliOp::MailStateAssign(index) => {
                let arrays = runtime.arrays.ok_or("E_MAIL_STATE_ARRAYS")?;
                let [value] = args.as_slice() else {
                    return Err("E_MAIL_STATE_ARITY".into());
                };
                let (region, token) = self.array_handle(*value)?;
                let index = constant(self.builder, index as i64);
                let status = call(self.builder, arrays.assign, &[index, region, token]);
                self.cli_success(status);
                Ok(constant(self.builder, 0))
            }
            _ => Err("E_MAIL_ACTOR_OPERATION".into()),
        }
    }
}

fn layout_array(
    module: &mut ObjectModule,
    graph: &FunctionGraph<'_>,
    name: &str,
    shapes: &[ActorValueLayout],
) -> Result<DataId, String> {
    let id = module
        .declare_data(name, Linkage::Local, false, false)
        .map_err(|e| e.to_string())?;
    let mut bytes = vec![0; (shapes.len() * 40).max(8)];
    for (index, shape) in shapes.iter().enumerate() {
        fill_layout(&mut bytes, index * 40, shape);
    }
    let mut desc = DataDescription::new();
    desc.set_align(8);
    desc.define(bytes.into_boxed_slice());
    for (index, shape) in shapes.iter().enumerate() {
        let layout: LayoutData = *graph.layouts.get(shape).ok_or("E_MAIL_ACTOR_LAYOUT")?;
        reloc_layout(module, &mut desc, (index * 40) as u32, layout);
    }
    module.define_data(id, &desc).map_err(|e| e.to_string())?;
    Ok(id)
}
pub(super) fn export(
    module: &mut ObjectModule,
    name: &str,
    desc: &mut DataDescription,
) -> Result<(), String> {
    desc.set_align(8);
    let id = module
        .declare_data(name, Linkage::Export, false, false)
        .map_err(|e| e.to_string())?;
    module.define_data(id, desc).map_err(|e| e.to_string())
}

/// AttoSourceMailCodeV1: what the code of each actor type is. Written last,
/// because it covers everything else.
pub(super) fn emit_code(module: &mut ObjectModule, program: &Program) -> Result<ActorCode, String> {
    let actors = program.mail_actors.iter();
    let names: Vec<_> = actors.map(|actor| actor.name.clone()).collect();
    let code = module.recorded().finish(module.declarations(), &names)?;
    let mut bytes = vec![0; 8];
    put32(&mut bytes, 0, 1);
    put32(&mut bytes, 4, names.len() as u32);
    bytes.extend(code.main);
    bytes.extend(code.actors.iter().flat_map(|(_, digest)| digest));
    let mut table = DataDescription::new();
    table.define(bytes.into_boxed_slice());
    export(module, "atto_source_mail_code_v1", &mut table)?;
    Ok(code)
}

/// AttoSourceMailArgumentsV1 and AttoSourceMailOutsideV1: one text.
const TEXT: usize = 16;

/// The names and types of each actor's constructor arguments, in the same order
/// as the descriptors. The names are not part of the contract: a version that
/// only renames an argument still fits.
fn emit_arguments(module: &mut ObjectModule, program: &Program) -> Result<(), String> {
    let actors = program.mail_actors.iter();
    let texts: Vec<_> = actors.map(|actor| actor.arguments.as_str()).collect();
    emit_texts(module, "arguments", &texts)
}

/// One text for each descriptor, in the same order.
fn emit_texts(module: &mut ObjectModule, name: &str, rows: &[&str]) -> Result<(), String> {
    let mut bytes = vec![0; rows.len() * TEXT];
    let mut texts = Vec::new();
    for (index, text) in rows.iter().enumerate() {
        let base = index * TEXT;
        put64(&mut bytes, base + 8, text.len() as u64);
        let mut text = text.as_bytes().to_vec();
        text.resize(text.len().max(1), 0);
        let id = data(module, &format!("atto_mail_{name}_{index}"), text)?;
        texts.push((base, id));
    }
    let mut table = DataDescription::new();
    table.define(bytes.into_boxed_slice());
    for (offset, id) in texts {
        let value = module.declare_data_in_data(id, &mut table);
        table.write_data_addr(offset as u32, value, 0);
    }
    export(module, &format!("atto_source_mail_{name}_v1"), &mut table)
}

/// One contract for each descriptor, in the same order. Only a program that
/// accepts new actor code while it runs reads this table.
fn emit_contracts(module: &mut ObjectModule, program: &Program) -> Result<(), String> {
    let actors = &program.mail_actors;
    let mut bytes = vec![0; actors.len() * CONTRACT];
    let mut texts = Vec::new();
    for (index, actor) in actors.iter().enumerate() {
        let base = index * CONTRACT;
        put32(&mut bytes, base, 1);
        put32(&mut bytes, base + 4, CONTRACT as u32);
        let contract = &actor.contract;
        let parts = [&contract.messages, &contract.init, &contract.state];
        for (part, text) in parts.into_iter().enumerate() {
            let offset = base + 8 + part * 16;
            put64(&mut bytes, offset + 8, text.len() as u64);
            let mut content = text.as_bytes().to_vec();
            content.resize(content.len().max(1), 0);
            let id = data(
                module,
                &format!("atto_mail_contract_{index}_{part}"),
                content,
            )?;
            texts.push((offset, id));
        }
    }
    let mut table = DataDescription::new();
    table.define(bytes.into_boxed_slice());
    for (offset, id) in texts {
        let value = module.declare_data_in_data(id, &mut table);
        table.write_data_addr(offset as u32, value, 0);
    }
    export(module, "atto_source_mail_contract_table_v1", &mut table)
}

pub(super) fn emit_descriptors(
    module: &mut ObjectModule,
    graph: &FunctionGraph<'_>,
    program: &Program,
) -> Result<(), String> {
    let actors = &program.mail_actors;
    let mut bytes = vec![0; actors.len() * DESCRIPTOR];
    let mut addresses = Vec::new();
    let mut callbacks = Vec::new();
    for (index, actor) in actors.iter().enumerate() {
        let base = index * DESCRIPTOR;
        put32(&mut bytes, base, 1);
        put32(&mut bytes, base + 4, DESCRIPTOR as u32);
        put64(&mut bytes, base + 16, actor.name.len() as u64);
        put64(&mut bytes, base + 32, actor.messages.len() as u64);
        put64(&mut bytes, base + 48, actor.init.len() as u64);
        put64(&mut bytes, base + 64, actor.state_kinds.len() as u64);
        // How it takes its turns: 1 one message at a time, 2 on a carrier of its own,
        // 4 only when a host starts it. 8: it implements a protocol.
        put64(
            &mut bytes,
            base + 72,
            u64::from(actor.serial)
                | u64::from(actor.isolated) << 1
                | u64::from(actor.hosted) << 2
                | u64::from(actor.converses) << 3,
        );
        let name = data(
            module,
            &format!("atto_mail_name_{index}"),
            actor.name.as_bytes().to_vec(),
        )?;
        let messages = layout_array(
            module,
            graph,
            &format!("atto_mail_messages_{index}"),
            &actor.messages,
        )?;
        let init = layout_array(
            module,
            graph,
            &format!("atto_mail_init_{index}"),
            &actor.init,
        )?;
        let mut kinds: Vec<u8> = actor
            .state_kinds
            .iter()
            .flat_map(|kind| kind.to_ne_bytes())
            .collect();
        kinds.resize(kinds.len().max(8), 0);
        let state = data(module, &format!("atto_mail_state_{index}"), kinds)?;
        addresses.extend([
            (base + 8, name),
            (base + 24, messages),
            (base + 40, init),
            (base + 56, state),
        ]);
        for (offset, task) in [
            (80, Some(actor.start)),
            (112, Some(actor.receive)),
            (144, actor.tear_down),
        ] {
            let Some(task) = task else { continue };
            let (prepare, _) = *graph.task_v2_prepare.get(&task).ok_or("E_TASK_PREPARE")?;
            let (start, resume, retire) = *graph.tasks.get(&task).ok_or("E_TASK_CALLBACK")?;
            for (slot, function) in [prepare, start, resume, retire].into_iter().enumerate() {
                callbacks.push((base + offset + slot * 8, function));
            }
        }
    }
    let mut table = DataDescription::new();
    table.define(bytes.into_boxed_slice());
    for (offset, id) in addresses {
        let value = module.declare_data_in_data(id, &mut table);
        table.write_data_addr(offset as u32, value, 0);
    }
    for (offset, id) in callbacks {
        let value = module.declare_func_in_data(id, &mut table);
        table.write_function_addr(offset as u32, value);
    }
    export(module, "oreslang_source_mail_actor_table_v1", &mut table)?;
    emit_contracts(module, program)?;
    emit_arguments(module, program)?;
    // Why a receive must not run on a hidden copy of its actor, empty if it may.
    emit_texts(
        module,
        "outside",
        &crate::nominal_frontend::actor_outside(program),
    )?;
    mail_schema::emit(module, graph, program)?;
    let mut count = DataDescription::new();
    count.define(
        (actors.len() as u64)
            .to_ne_bytes()
            .to_vec()
            .into_boxed_slice(),
    );
    export(module, "oreslang_source_mail_actor_count_v1", &mut count)
}
