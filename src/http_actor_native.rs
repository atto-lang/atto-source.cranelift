//! Native Cranelift object emission for the checked hosted HTTP actor ABI.
//! Runtime calls authenticate DATA, hold the actor's heap and String region,
//! and stage a response until the scheduler resumes its physical write WAKE.
use crate::frontend::http_actor::{Action, Actor, Text};
use crate::parallel_object::ObjectModule;
use cranelift_codegen::ir::{
    AbiParam, Block, FuncRef, GlobalValue, InstBuilder, MemFlagsData, StackSlotData, StackSlotKind,
    Value, condcodes::IntCC, types,
};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_module::{DataDescription, FuncId, Linkage, Module, default_libcall_names};
use cranelift_object::ObjectBuilder;
use std::collections::{BTreeMap, BTreeSet};

const I32: cranelift_codegen::ir::Type = types::I32;
const I64: cranelift_codegen::ir::Type = types::I64;

fn declare(
    module: &mut impl Module,
    name: &str,
    linkage: Linkage,
    params: &[cranelift_codegen::ir::Type],
    result: &[cranelift_codegen::ir::Type],
) -> Result<FuncId, String> {
    let mut sig = module.make_signature();
    sig.params.extend(params.iter().copied().map(AbiParam::new));
    sig.returns
        .extend(result.iter().copied().map(AbiParam::new));
    module
        .declare_function(name, linkage, &sig)
        .map_err(|e| e.to_string())
}

fn value(b: &mut FunctionBuilder<'_>, n: i64) -> Value {
    b.ins().iconst(I64, n)
}
fn call(b: &mut FunctionBuilder<'_>, f: FuncRef, args: &[Value]) -> Value {
    let inst = b.ins().call(f, args);
    b.inst_results(inst)[0]
}
fn guard(b: &mut FunctionBuilder<'_>, admitted: Value, failed: Block) {
    let ok = b.create_block();
    b.ins().brif(admitted, ok, &[], failed, &[]);
    b.switch_to_block(ok);
    b.seal_block(ok);
}
fn slot(b: &mut FunctionBuilder<'_>) -> Value {
    let slot = b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 3));
    b.ins().stack_addr(I64, slot, 0)
}
fn load(b: &mut FunctionBuilder<'_>, address: Value) -> Value {
    b.ins().load(I64, MemFlagsData::new(), address, 0)
}

struct Imports {
    init: FuncId,
    read: FuncId,
    write: FuncId,
    panic: FuncId,
    push: FuncId,
    store: FuncId,
    load: FuncId,
    pop: FuncId,
    claim: FuncId,
    unary_claim: Option<FuncId>,
    body: FuncId,
    header: FuncId,
    respond: FuncId,
    unary_return: Option<FuncId>,
    terminal: FuncId,
    literal: FuncId,
    healthy: FuncId,
}
impl Imports {
    fn new(m: &mut ObjectModule, unary: bool) -> Result<Self, String> {
        let mut import =
            |name: &str, p: &[cranelift_codegen::ir::Type], r: &[cranelift_codegen::ir::Type]| {
                declare(m, name, Linkage::Import, p, r)
            };
        Ok(Self {
            init: import(
                "ores_actor_i64_heap_field_try_init",
                &[I64, I64, I64, I64, I64, I32],
                &[I32],
            )?,
            read: import("ores_actor_i64_heap_field_try_read", &[I64; 5], &[I32])?,
            write: import("ores_actor_i64_heap_field_try_write", &[I64; 5], &[I32])?,
            panic: import("oreslang_source_actor_panic", &[], &[])?,
            push: import("oreslang_source_actor_frame_push", &[], &[I32])?,
            store: import("oreslang_source_actor_frame_store_string", &[I64], &[I32])?,
            load: import("oreslang_source_actor_frame_load_string", &[I64], &[I32])?,
            pop: import("oreslang_source_actor_frame_pop", &[], &[I32])?,
            claim: import("oreslang_source_actor_frame_http_claim", &[I64; 3], &[I32])?,
            unary_claim: if unary {
                Some(import(
                    "oreslang_source_actor_frame_http_claim_unary",
                    &[I64; 2],
                    &[I32],
                )?)
            } else {
                None
            },
            body: import("oreslang_source_actor_frame_http_body_text", &[I64], &[I32])?,
            header: import(
                "oreslang_source_actor_frame_http_set_header",
                &[I64; 2],
                &[I32],
            )?,
            respond: import(
                "oreslang_source_actor_frame_http_respond",
                &[I64; 3],
                &[I32],
            )?,
            unary_return: if unary {
                Some(import(
                    "oreslang_source_actor_frame_http_return",
                    &[I64; 3],
                    &[I32],
                )?)
            } else {
                None
            },
            terminal: import(
                "oreslang_source_actor_frame_http_end_after_response",
                &[],
                &[I32],
            )?,
            literal: import("ores_string_literal", &[I64; 2], &[I64])?,
            healthy: import("ores_string_region_is_healthy", &[], &[I32])?,
        })
    }
}

fn emit_init(
    module: &mut ObjectModule,
    imports: &Imports,
    actor: &Actor,
    prefix: &str,
) -> Result<FuncId, String> {
    let id = declare(
        module,
        &format!("{prefix}init"),
        Linkage::Export,
        &[I64; 3],
        &[],
    )?;
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(id)
        .signature
        .clone();
    let init = module.declare_func_in_func(imports.init, &mut ctx.func);
    let panic = module.declare_func_in_func(imports.panic, &mut ctx.func);
    let mut fbctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = b.create_block();
    let failed = b.create_block();
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    b.seal_block(entry);
    let args = b.block_params(entry).to_vec();
    for (index, &initial) in actor.fields.iter().enumerate() {
        let i = value(&mut b, index as i64);
        let n = value(&mut b, initial);
        let writable = b.ins().iconst(I32, 1);
        let ok = call(&mut b, init, &[args[0], args[1], args[2], i, n, writable]);
        guard(&mut b, ok, failed);
    }
    b.ins().return_(&[]);
    b.switch_to_block(failed);
    b.seal_block(failed);
    b.ins().call(panic, &[]);
    b.ins().return_(&[]);
    b.finalize(module.target_config());
    module
        .define_function(id, &mut ctx)
        .map_err(|e| e.to_string())?;
    Ok(id)
}

struct TextValues<'a> {
    literals: &'a BTreeMap<String, GlobalValue>,
    literal_fn: FuncRef,
    method: Value,
    target: Value,
    body: Option<Value>,
}
impl TextValues<'_> {
    fn text(&self, b: &mut FunctionBuilder<'_>, t: &Text) -> Result<Value, String> {
        match t {
            Text::Literal(text) => {
                let ptr = b.ins().symbol_value(I64, self.literals[text]);
                let len = value(b, text.len() as i64);
                Ok(call(b, self.literal_fn, &[ptr, len]))
            }
            Text::Method => Ok(self.method),
            Text::Target => Ok(self.target),
            Text::Body => self
                .body
                .ok_or_else(|| "HTTP body used before its owning read".into()),
        }
    }
}

fn emit_receive(
    module: &mut ObjectModule,
    imports: &Imports,
    actor: &Actor,
    prefix: &str,
) -> Result<FuncId, String> {
    let id = declare(
        module,
        &format!("{prefix}receive_string"),
        Linkage::Export,
        &[I64; 4],
        &[I64],
    )?;
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(id)
        .signature
        .clone();
    let mut string_constants = BTreeSet::from([actor.content_type.clone()]);
    let mut collect = |t: &Text| {
        if let Text::Literal(s) = t {
            string_constants.insert(s.clone());
        }
    };
    collect(&actor.body);
    for action in &actor.actions {
        if let Action::Header(k, v) = action {
            collect(k);
            collect(v);
        }
    }
    let mut literals = BTreeMap::new();
    for (index, text) in string_constants.into_iter().enumerate() {
        let data_id = module
            .declare_data(
                &format!("{prefix}text{index}"),
                Linkage::Local,
                false,
                false,
            )
            .map_err(|e| e.to_string())?;
        let mut data = DataDescription::new();
        let mut storage = text.as_bytes().to_vec();
        if storage.is_empty() {
            storage.push(0);
        }
        data.define(storage.into_boxed_slice());
        module
            .define_data(data_id, &data)
            .map_err(|e| e.to_string())?;
        literals.insert(text, module.declare_data_in_func(data_id, &mut ctx.func));
    }
    let mut reference = |id| module.declare_func_in_func(id, &mut ctx.func);
    let push = reference(imports.push);
    let store = reference(imports.store);
    let load_mail = reference(imports.load);
    let claim = reference(imports.claim);
    let unary_claim = imports.unary_claim.map(&mut reference);
    let read_body = reference(imports.body);
    let header = reference(imports.header);
    let respond = reference(imports.respond);
    let unary_return = imports.unary_return.map(&mut reference);
    let terminal = reference(imports.terminal);
    let healthy = reference(imports.healthy);
    let pop = reference(imports.pop);
    let read = reference(imports.read);
    let write = reference(imports.write);
    let literal_fn = reference(imports.literal);
    let mut fbctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = b.create_block();
    let failed = b.create_block();
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    b.seal_block(entry);
    let args = b.block_params(entry).to_vec();
    let ok = call(&mut b, push, &[]);
    guard(&mut b, ok, failed);
    let ok = call(&mut b, store, &[args[3]]);
    guard(&mut b, ok, failed);
    let mail_slot = slot(&mut b);
    let ok = call(&mut b, load_mail, &[mail_slot]);
    guard(&mut b, ok, failed);
    let token = load(&mut b, mail_slot);
    let method_slot = slot(&mut b);
    let target_slot = slot(&mut b);
    let ok = if actor.unary {
        call(
            &mut b,
            unary_claim.ok_or("missing typed unary claim ABI")?,
            &[method_slot, target_slot],
        )
    } else {
        call(&mut b, claim, &[token, method_slot, target_slot])
    };
    guard(&mut b, ok, failed);
    let method = load(&mut b, method_slot);
    let target = load(&mut b, target_slot);
    let mut text = TextValues {
        literals: &literals,
        literal_fn,
        method,
        target,
        body: None,
    };
    let mut state = Vec::new();
    for index in 0..actor.fields.len() {
        let i = value(&mut b, index as i64);
        let address = slot(&mut b);
        let ok = call(&mut b, read, &[args[0], args[1], args[2], i, address]);
        guard(&mut b, ok, failed);
        state.push(load(&mut b, address));
    }
    let mut modified = BTreeSet::new();
    for action in &actor.actions {
        match action {
            Action::Body => {
                let body_slot = slot(&mut b);
                let ok = call(&mut b, read_body, &[body_slot]);
                guard(&mut b, ok, failed);
                text.body = Some(load(&mut b, body_slot));
            }
            Action::Header(k, v) => {
                let key = text.text(&mut b, k)?;
                let val = text.text(&mut b, v)?;
                let ok = call(&mut b, header, &[key, val]);
                guard(&mut b, ok, failed);
            }
            Action::AddField(index, delta) => {
                let delta = value(&mut b, *delta);
                let (next, overflow) = b.ins().sadd_overflow(state[*index], delta);
                let ok = b.ins().icmp_imm_s(IntCC::Equal, overflow, 0);
                guard(&mut b, ok, failed);
                state[*index] = next;
                modified.insert(*index);
            }
        }
    }
    let status = value(&mut b, actor.status);
    let content_type = text.text(&mut b, &Text::Literal(actor.content_type.clone()))?;
    let body = text.text(&mut b, &actor.body)?;
    let reply = if actor.unary {
        unary_return.ok_or("missing typed unary response ABI")?
    } else {
        respond
    };
    let ok = call(&mut b, reply, &[status, content_type, body]);
    guard(&mut b, ok, failed);
    if actor.terminal {
        let ok = call(&mut b, terminal, &[]);
        guard(&mut b, ok, failed);
    }
    let ok = call(&mut b, healthy, &[]);
    guard(&mut b, ok, failed);
    for index in modified {
        let field = value(&mut b, index as i64);
        let ok = call(
            &mut b,
            write,
            &[args[0], args[1], args[2], field, state[index]],
        );
        guard(&mut b, ok, failed);
    }
    let ok = call(&mut b, pop, &[]);
    guard(&mut b, ok, failed);
    let done = value(&mut b, 0);
    b.ins().return_(&[done]);
    b.switch_to_block(failed);
    b.seal_block(failed);
    // The authenticated native frame scope discards any incomplete claim,
    // body, staged reply and retained frame on this failed return.
    let rejected = value(&mut b, 0);
    b.ins().return_(&[rejected]);
    b.finalize(module.target_config());
    module
        .define_function(id, &mut ctx)
        .map_err(|e| e.to_string())?;
    Ok(id)
}

fn emit_metadata(
    module: &mut impl Module,
    name: &str,
    ty: cranelift_codegen::ir::Type,
    number: i64,
) -> Result<(), String> {
    let id = declare(module, name, Linkage::Export, &[], &[ty])?;
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(id)
        .signature
        .clone();
    let mut fbctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = b.create_block();
    b.switch_to_block(entry);
    b.seal_block(entry);
    let result = b.ins().iconst(ty, number);
    b.ins().return_(&[result]);
    b.finalize(module.target_config());
    module
        .define_function(id, &mut ctx)
        .map_err(|e| e.to_string())
}

pub(crate) struct Descriptor<'a> {
    pub(crate) name: &'a str,
    pub(crate) heap_slots: u64,
    /// `name:type;` for every state field. An upgrade keeps the heap only if
    /// both versions have the same text.
    pub(crate) state: String,
    pub(crate) isolated: bool,
    pub(crate) unary: bool,
    pub(crate) serial: bool,
    pub(crate) terminal: bool,
    pub(crate) init: FuncId,
    pub(crate) receive: FuncId,
    pub(crate) resume: Option<FuncId>,
}

fn emit_state_table(
    module: &mut impl Module,
    descriptors: &[Descriptor<'_>],
) -> Result<(), String> {
    // AttoSourceHttpStateV1: a pointer and a length for each descriptor.
    const ENTRY: usize = 16;
    let mut bytes = vec![0; descriptors.len() * ENTRY];
    let mut texts = Vec::new();
    for (index, descriptor) in descriptors.iter().enumerate() {
        let base = index * ENTRY;
        let mut text = descriptor.state.as_bytes().to_vec();
        bytes[base + 8..base + 16].copy_from_slice(&(text.len() as u64).to_le_bytes());
        text.resize(text.len().max(1), 0);
        let id = module
            .declare_data(
                &format!("atto_http_state_{index}"),
                Linkage::Local,
                false,
                false,
            )
            .map_err(|e| e.to_string())?;
        let mut data = DataDescription::new();
        data.define(text.into_boxed_slice());
        module.define_data(id, &data).map_err(|e| e.to_string())?;
        texts.push((base, id));
    }
    let mut table = DataDescription::new();
    table.define(bytes.into_boxed_slice());
    table.set_align(8);
    for (offset, id) in texts {
        let text = module.declare_data_in_data(id, &mut table);
        table.write_data_addr(offset as u32, text, 0);
    }
    let id = module
        .declare_data(
            "atto_source_http_state_table_v1",
            Linkage::Export,
            false,
            false,
        )
        .map_err(|e| e.to_string())?;
    module.define_data(id, &table).map_err(|e| e.to_string())
}

pub(crate) fn emit_descriptor_table(
    module: &mut impl Module,
    descriptors: &[Descriptor<'_>],
) -> Result<(), String> {
    // Exactly the shared runtime-private OresSourceHttpActorDescriptorV1
    // C layout: 72 bytes, a 64-bit native host, version 1.
    const SIZE: i64 = 72;
    if descriptors.is_empty() || descriptors.len() > 256 {
        return Err("HTTP actor descriptor count limit".into());
    }
    emit_metadata(
        module,
        "oreslang_source_http_actor_count",
        I64,
        descriptors.len() as i64,
    )?;
    let id = declare(
        module,
        "oreslang_source_http_actor_descriptor",
        Linkage::Export,
        &[I64; 3],
        &[I32],
    )?;
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(id)
        .signature
        .clone();
    emit_state_table(module, descriptors)?;
    let mut metadata = Vec::new();
    let mut names = BTreeSet::new();
    for (index, descriptor) in descriptors.iter().enumerate() {
        if descriptor.name.is_empty()
            || descriptor.name.len() > 256
            || !names.insert(descriptor.name)
        {
            return Err("invalid or duplicate HTTP actor descriptor name".into());
        }
        let data_id = module
            .declare_data(
                &format!("atto_http_descriptor_name_{index}"),
                Linkage::Local,
                false,
                false,
            )
            .map_err(|e| e.to_string())?;
        let mut data = DataDescription::new();
        data.define(descriptor.name.as_bytes().to_vec().into_boxed_slice());
        module
            .define_data(data_id, &data)
            .map_err(|e| e.to_string())?;
        let name = module.declare_data_in_func(data_id, &mut ctx.func);
        let init = module.declare_func_in_func(descriptor.init, &mut ctx.func);
        let receive = module.declare_func_in_func(descriptor.receive, &mut ctx.func);
        let resume = descriptor
            .resume
            .map(|id| module.declare_func_in_func(id, &mut ctx.func));
        metadata.push((name, init, receive, resume));
    }
    let mut fbctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = b.create_block();
    let fail = b.create_block();
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    b.seal_block(entry);
    let args = b.block_params(entry).to_vec();
    let valid_size = b.ins().icmp_imm_s(IntCC::Equal, args[1], SIZE);
    let valid_out = b.ins().icmp_imm_s(IntCC::NotEqual, args[2], 0);
    let valid = b.ins().band(valid_size, valid_out);
    guard(&mut b, valid, fail);
    for (index, (descriptor, (name, init, receive, resume))) in
        descriptors.iter().zip(metadata).enumerate()
    {
        let selected = b.ins().icmp_imm_s(IntCC::Equal, args[0], index as i64);
        let write = b.create_block();
        let next = b.create_block();
        b.ins().brif(selected, write, &[], next, &[]);
        b.switch_to_block(write);
        b.seal_block(write);
        for (offset, n) in [
            (0, 1),
            (4, SIZE),
            (56, i64::from(descriptor.isolated)),
            (60, i64::from(descriptor.unary)),
            (64, i64::from(descriptor.serial)),
            (68, i64::from(descriptor.terminal)),
        ] {
            let n = b.ins().iconst(I32, n);
            b.ins().store(MemFlagsData::new(), n, args[2], offset);
        }
        let name = b.ins().symbol_value(I64, name);
        let len = value(&mut b, descriptor.name.len() as i64);
        let init = b.ins().func_addr(I64, init);
        let receive = b.ins().func_addr(I64, receive);
        let resume = match resume {
            Some(reference) => b.ins().func_addr(I64, reference),
            None => value(&mut b, 0),
        };
        let slots = value(&mut b, descriptor.heap_slots as i64);
        for (offset, n) in [
            (8, name),
            (16, len),
            (24, init),
            (32, receive),
            (40, resume),
            (48, slots),
        ] {
            b.ins().store(MemFlagsData::new(), n, args[2], offset);
        }
        let success = b.ins().iconst(I32, 1);
        b.ins().return_(&[success]);
        b.switch_to_block(next);
        b.seal_block(next);
    }
    b.ins().jump(fail, &[]);
    b.switch_to_block(fail);
    b.seal_block(fail);
    let rejected = b.ins().iconst(I32, 0);
    b.ins().return_(&[rejected]);
    b.finalize(module.target_config());
    module
        .define_function(id, &mut ctx)
        .map_err(|e| e.to_string())
}

pub(crate) fn emit(actor: &Actor, inventory: bool) -> Result<Vec<u8>, String> {
    let mut flags = settings::builder();
    flags.set("is_pic", "true").map_err(|e| e.to_string())?;
    let isa = cranelift_native::builder()
        .map_err(|e| e.to_string())?
        .finish(settings::Flags::new(flags))
        .map_err(|e| e.to_string())?;
    let mut module = ObjectModule::new(
        ObjectBuilder::new(isa, "atto_http_actor_v1", default_libcall_names())
            .map_err(|e| e.to_string())?,
    );
    if module.target_config().pointer_type() != I64 {
        return Err("native hosted HTTP requires a 64-bit target".into());
    }
    let imports = Imports::new(&mut module, actor.unary)?;
    let prefix = format!("oreslang_actor_{}_", actor.name);
    let init = emit_init(&mut module, &imports, actor, &prefix)?;
    let receive = emit_receive(&mut module, &imports, actor, &prefix)?;
    emit_metadata(
        &mut module,
        &format!("{prefix}http_unary"),
        I32,
        i64::from(actor.unary),
    )?;
    emit_metadata(
        &mut module,
        &format!("{prefix}http_receive_mode"),
        I32,
        i64::from(actor.serial),
    )?;
    emit_metadata(
        &mut module,
        &format!("{prefix}http_terminal"),
        I32,
        i64::from(actor.terminal),
    )?;
    emit_metadata(
        &mut module,
        &format!("{prefix}http_execution_domain"),
        I32,
        i64::from(actor.isolated),
    )?;
    emit_metadata(
        &mut module,
        &format!("{prefix}http_heap_slots"),
        I64,
        actor.fields.len() as i64,
    )?;
    if inventory {
        emit_descriptor_table(
            &mut module,
            &[Descriptor {
                name: &actor.name,
                heap_slots: actor.fields.len() as u64,
                // This older profile does not say what its fields hold.
                state: "?;".repeat(actor.fields.len()),
                isolated: actor.isolated,
                unary: actor.unary,
                serial: actor.serial,
                terminal: actor.terminal,
                init,
                receive,
                resume: None,
            }],
        )?;
    }
    let object = module.finish().map_err(|e| e.to_string())?;
    object.emit().map_err(|e| e.to_string())
}
