//! The shared native actor code image v1, as LLVM emits it.
//!
//! [`emit_native_image`] compiles one scalar actor to a single relocatable
//! object that exports what atto-source.llvm's `AttoActorCodeImageV1.hpp`
//! describes, so a host built around that runtime can link the object as its
//! stable image, or load it as a module and hot-swap a live actor to it, no
//! matter which of the two compilers built the other image:
//!
//! | symbol | meaning |
//! | --- | --- |
//! | `atto_actor_<T>_abi_v1` | 8 words: magic, version, fields, schema, DATA protocol, flags, CONTROL contract, slots |
//! | `atto_actor_<T>_fields_v1` | field count, then name id, type, mutability, has-constant, constant per field |
//! | `atto_actor_<T>_traits_v1` | its size in bytes, then 1 if the source has `self.send`, else 0. A host may ignore it |
//! | `atto_actor_<T>_migrations_v1` | only with `upgrade from` / `downgrade to` blocks: a count, and one entry per block |
//! | `oreslang_actor_<T>_init` | runs once per incarnation, before the first message |
//! | `oreslang_actor_<T>_on_message` | runs one message and returns the sent value, or 0 |
//!
//! State belongs to the host runtime and is reached only through its field
//! calls, which the object imports. A turn computes every value first and
//! writes afterwards, so a turn that fails arithmetic writes nothing: it
//! reports `oreslang_source_actor_panic` and the host retires the incarnation.
//!
//! The image cannot say that a source can only run as an upgrade, so such a
//! source is refused here.

use cranelift_codegen::ir::{
    AbiParam, InstBuilder, MemFlagsData, StackSlotData, StackSlotKind, Type, Value,
    condcodes::IntCC, types,
};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_module::{DataDescription, FuncId, Linkage, Module, default_libcall_names};
use cranelift_object::{ObjectBuilder, ObjectModule};

use super::{
    ActorDecl, FieldDecl, MAX_FIELDS, Tok, control_canonical, deny, fnv1a64, handler_program,
    migration::{Block, BlockStep},
    parse_actor, protocol_canonical, state_canonical,
};
use crate::backend;

/// "ATTOACT1" read as a little-endian word.
pub const IMAGE_MAGIC: u64 = 0x3154_434F_4F54_5441;
pub const IMAGE_VERSION: u64 = 1;

/// `int` in field tables and migration headers.
const TYPE_INT: u64 = 0;

/// Compile one actor source to the shared native image. No JIT is used.
pub fn emit_native_image(source: &str) -> Result<Vec<u8>, String> {
    let mut decl = parse_actor(source)?;
    check_restartable(&decl)?;

    let mut flags = settings::builder();
    flags.set("is_pic", "true").map_err(|e| e.to_string())?;
    let isa = cranelift_native::builder()
        .map_err(|e| e.to_string())?
        .finish(settings::Flags::new(flags))
        .map_err(|e| e.to_string())?;
    let mut module = ObjectModule::new(
        ObjectBuilder::new(isa, "atto_actor_image", default_libcall_names())
            .map_err(|e| e.to_string())?,
    );
    if module.target_config().pointer_type() != types::I64 {
        return Err(deny("a native actor image needs a 64-bit target"));
    }

    let name = &decl.actor_type;
    export_words(
        &mut module,
        &format!("atto_actor_{name}_abi_v1"),
        &descriptor(&decl),
    )?;
    export_words(
        &mut module,
        &format!("atto_actor_{name}_fields_v1"),
        &field_table(&decl),
    )?;
    export_words(
        &mut module,
        &format!("atto_actor_{name}_traits_v1"),
        &[16, u64::from(decl.send.is_some())],
    )?;

    let params: Vec<String> = decl.fields.iter().map(|f| f.name.clone()).collect();
    let mut count = 0;
    let mut handler = |module: &mut ObjectModule, expr: &[Tok]| {
        count += 1;
        backend::define_local_scalar(
            module,
            &handler_program(&params, expr)?,
            &format!("atto_actor_{name}_h{}", count - 1),
        )
    };
    let mut assignments = |module: &mut ObjectModule, list: &[(usize, Vec<Tok>)]| {
        list.iter()
            .map(|(field, expr)| Ok((*field, handler(module, expr)?)))
            .collect::<Result<Vec<_>, String>>()
    };
    let start = assignments(&mut module, &decl.start)?;
    let receive = assignments(&mut module, &decl.receive)?;
    let send = decl
        .send
        .as_ref()
        .map(|expr| handler(&mut module, expr))
        .transpose()?;

    let blocks = std::mem::take(&mut decl.migrations);
    let blocks = super::compile_blocks(&params, blocks, |program| {
        count += 1;
        let name = format!("atto_actor_{name}_h{}", count - 1);
        backend::define_local_scalar(&mut module, &program, &name)
    })?;
    if !blocks.is_empty() {
        export_migrations(&mut module, name, decl.fields.len(), &blocks)?;
    }

    let host = Host::import(&mut module)?;
    define_init(&mut module, &host, &decl, &start)?;
    define_on_message(&mut module, &host, &decl, &receive, send)?;
    module.finish().emit().map_err(|e| e.to_string())
}

/// Describe one actor under its real names, for tools and hosts that read an
/// image: the same file, byte for byte, as atto-source.llvm's
/// `--actor-state-manifest` (`backend/AttoActorStateManifestV1.hpp`). It is a
/// description, not authority: a reader checks it against the image.
pub fn native_image_manifest(source: &str) -> Result<String, String> {
    let decl = parse_actor(source)?;
    check_restartable(&decl)?;
    let name = &decl.actor_type;
    let mut text = format!(
        "atto.actor.state-manifest.v1\nactor {name} 0 {:016x} {}\nprotocol {}\ncontrol {}\n",
        fnv1a64(&state_canonical(name, &decl.fields)),
        decl.fields.len(),
        protocol_canonical(name),
        control_canonical(name),
    );
    for (at, f) in decl.fields.iter().enumerate() {
        let start = upgrade_constant(&decl, at)
            .map_or("computed".to_owned(), |value| format!("const {value}"));
        let mutable = if f.mutable { "mut" } else { "let" };
        text.push_str(&format!("field {} int {mutable} {start}\n", f.name));
    }
    text.push_str("end\n");
    Ok(text)
}

/// The value an upgraded actor may give a field it did not have. An upgrade
/// does not run on_start, so a field that assigns has none.
pub(super) fn upgrade_constant(decl: &ActorDecl, at: usize) -> Option<i64> {
    decl.fields[at]
        .constant_init
        .filter(|_| !decl.start.iter().any(|(field, _)| *field == at))
}

/// Refuse a source that can only run as an upgrade of another image.
pub(super) fn check_restartable(decl: &ActorDecl) -> Result<(), String> {
    // A supervisor restart runs this image's own init, whatever it replaced.
    let mut ready: Vec<bool> = decl
        .fields
        .iter()
        .map(|f| f.constant_init.is_some())
        .collect();
    for (field, expr) in &decl.start {
        for token in expr {
            if let Tok::Field(read) = token
                && decl
                    .fields
                    .iter()
                    .zip(&ready)
                    .any(|(f, ready)| f.name == *read && !ready)
            {
                return Err(deny(&format!(
                    "on_start reads field {read} before it has a value"
                )));
            }
        }
        ready[*field] = true;
    }
    match decl.fields.iter().zip(&ready).find(|(_, ready)| !**ready) {
        Some((f, _)) => Err(deny(&format!(
            "field {} is never initialized, so a restarted actor could not run this image",
            f.name
        ))),
        None => Ok(()),
    }
}

fn descriptor(decl: &ActorDecl) -> [u64; 8] {
    let fields = decl.fields.len() as u64;
    [
        IMAGE_MAGIC,
        IMAGE_VERSION,
        fields,
        fnv1a64(&state_canonical(&decl.actor_type, &decl.fields)),
        fnv1a64(&protocol_canonical(&decl.actor_type)),
        0, // a synchronous receiver in the shared domain
        fnv1a64(&control_canonical(&decl.actor_type)),
        fields, // this profile has no handler-owned heap temporaries
    ]
}

fn field_table(decl: &ActorDecl) -> Vec<u64> {
    let mut words = vec![decl.fields.len() as u64];
    for (at, f) in decl.fields.iter().enumerate() {
        let constant = upgrade_constant(decl, at);
        words.extend([
            fnv1a64(&f.name),
            TYPE_INT,
            u64::from(f.mutable),
            u64::from(constant.is_some()),
            constant.unwrap_or(0).cast_unsigned(),
        ]);
    }
    words
}

fn export_words(module: &mut ObjectModule, name: &str, words: &[u64]) -> Result<(), String> {
    let id = module
        .declare_data(name, Linkage::Export, false, false)
        .map_err(|e| e.to_string())?;
    let mut data = DataDescription::new();
    data.set_align(8);
    data.define(words.iter().flat_map(|w| w.to_ne_bytes()).collect());
    module.define_data(id, &data).map_err(|e| e.to_string())
}

/// Export every migration block and one function that runs it.
fn export_migrations(
    module: &mut ObjectModule,
    actor: &str,
    own: usize,
    blocks: &[Block<FuncId>],
) -> Result<(), String> {
    let private = |module: &mut ObjectModule, name: &str| {
        module
            .declare_data(name, Linkage::Local, false, false)
            .map_err(|e| e.to_string())
    };
    // Per entry: reverse, header length, header address, function address.
    const ENTRY: usize = 4 * 8;
    let mut entries = DataDescription::new();
    entries.set_align(8);
    let mut words = Vec::new();
    for (at, block) in blocks.iter().enumerate() {
        words.extend([u64::from(block.reverse), block.header.len() as u64, 0, 0]);
        let header = private(module, &format!("atto_actor_{actor}_migrate_{at}_header"))?;
        let mut data = DataDescription::new();
        data.set_align(8);
        data.define(
            block
                .header
                .iter()
                .flat_map(|name| [fnv1a64(name), TYPE_INT])
                .flat_map(u64::to_ne_bytes)
                .collect(),
        );
        module
            .define_data(header, &data)
            .map_err(|e| e.to_string())?;
        let header = module.declare_data_in_data(header, &mut entries);
        entries.write_data_addr((at * ENTRY + 16) as u32, header, 0);
        let run = define_migration(
            module,
            &format!("atto_actor_{actor}_migrate_{at}"),
            own,
            block,
        )?;
        let run = module.declare_func_in_data(run, &mut entries);
        entries.write_function_addr((at * ENTRY + 24) as u32, run);
    }
    entries.define(words.into_iter().flat_map(u64::to_ne_bytes).collect());
    let list = private(module, &format!("atto_actor_{actor}_migrate_entries"))?;
    module
        .define_data(list, &entries)
        .map_err(|e| e.to_string())?;

    let table = module
        .declare_data(
            &format!("atto_actor_{actor}_migrations_v1"),
            Linkage::Export,
            false,
            false,
        )
        .map_err(|e| e.to_string())?;
    let mut data = DataDescription::new();
    data.set_align(8);
    data.define(
        [blocks.len() as u64, 0]
            .into_iter()
            .flat_map(u64::to_ne_bytes)
            .collect(),
    );
    let list = module.declare_data_in_data(list, &mut data);
    data.write_data_addr(8, list, 0);
    module.define_data(table, &data).map_err(|e| e.to_string())
}

/// `int run(void*, const int64_t* old, uint64_t, int64_t* new, uint64_t)`. An
/// upgrade reads the header's fields and builds this actor's; a downgrade does
/// the reverse. Returns 1, having written nothing, if the counts are wrong or
/// checked arithmetic fails.
fn define_migration(
    module: &mut ObjectModule,
    name: &str,
    own: usize,
    block: &Block<FuncId>,
) -> Result<FuncId, String> {
    let read = if block.reverse {
        own
    } else {
        block.header.len()
    };
    let mut sig = module.make_signature();
    sig.params.extend(vec![AbiParam::new(types::I64); 5]);
    sig.returns.push(AbiParam::new(types::I32));
    let id = module
        .declare_function(name, Linkage::Local, &sig)
        .map_err(|e| e.to_string())?;
    let mut ctx = module.make_context();
    ctx.func.signature = sig;
    let mut scratch = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut scratch);
    let entry = b.create_block();
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    let args = b.block_params(entry).to_vec();
    let failed = b.create_block();
    for (count, expected) in [(args[2], read), (args[4], block.steps.len())] {
        let wrong = b.ins().icmp_imm_s(IntCC::NotEqual, count, expected as i64);
        let next = b.create_block();
        b.ins().brif(wrong, failed, &[], next, &[]);
        b.switch_to_block(next);
    }
    let old: Vec<Value> = (0..read)
        .map(|at| {
            b.ins()
                .load(types::I64, MemFlagsData::new(), args[1], at as i32 * 8)
        })
        .collect();
    let mut e = Entry {
        module,
        b,
        turn: [args[0]; 3],
        refused: failed,
        panicked: failed,
    };
    let message = e.b.ins().iconst(types::I64, 0);
    let built: Vec<Value> = block
        .steps
        .iter()
        .map(|step| match step {
            BlockStep::Carry(from) => old[*from],
            BlockStep::Initialize(word) => e.b.ins().iconst(types::I64, *word),
            BlockStep::Compute(code) => e.evaluate(*code, &old, message),
        })
        .collect();
    for (at, value) in built.iter().enumerate() {
        e.b.ins()
            .store(MemFlagsData::new(), *value, args[3], at as i32 * 8);
    }
    let done = e.b.ins().iconst(types::I32, 0);
    e.b.ins().return_(&[done]);
    e.b.switch_to_block(failed);
    let refused = e.b.ins().iconst(types::I32, 1);
    e.b.ins().return_(&[refused]);
    e.b.seal_all_blocks();
    let Entry { module, b, .. } = e;
    b.finalize(module.target_config());
    backend::define_checked(module, id, &mut ctx)?;
    Ok(id)
}

/// The runtime calls an image imports. Each `try_*` and frame call returns 0
/// when the host refuses it.
struct Host {
    field_init: FuncId,
    field_read: FuncId,
    field_write: FuncId,
    frame_push: FuncId,
    frame_store: FuncId,
    frame_load: FuncId,
    frame_pop: FuncId,
    panic: FuncId,
}

impl Host {
    fn import(module: &mut ObjectModule) -> Result<Self, String> {
        use types::{I32, I64};
        let mut import = |name: &str, params: &[Type], returns: &[Type]| {
            let mut sig = module.make_signature();
            sig.params.extend(params.iter().map(|t| AbiParam::new(*t)));
            sig.returns
                .extend(returns.iter().map(|t| AbiParam::new(*t)));
            module
                .declare_function(name, Linkage::Import, &sig)
                .map_err(|e| e.to_string())
        };
        Ok(Host {
            field_init: import(
                "ores_actor_i64_heap_field_try_init",
                &[I64, I64, I64, I64, I64, I32],
                &[I32],
            )?,
            field_read: import(
                "ores_actor_i64_heap_field_try_read",
                &[I64, I64, I64, I64, I64],
                &[I32],
            )?,
            field_write: import(
                "ores_actor_i64_heap_field_try_write",
                &[I64, I64, I64, I64, I64],
                &[I32],
            )?,
            frame_push: import("oreslang_source_actor_frame_push", &[], &[I32])?,
            frame_store: import("oreslang_source_actor_frame_store_i64", &[I64], &[I32])?,
            frame_load: import("oreslang_source_actor_frame_load_i64", &[I64], &[I32])?,
            frame_pop: import("oreslang_source_actor_frame_pop", &[], &[I32])?,
            panic: import("oreslang_source_actor_panic", &[], &[])?,
        })
    }
}

/// One generated entry point. A refused step jumps to a block that returns
/// without touching state again.
struct Entry<'a, 'b> {
    module: &'a mut ObjectModule,
    b: FunctionBuilder<'b>,
    /// Heap, domain and epoch: passed unchanged to every field call.
    turn: [Value; 3],
    /// The host already recorded the failure: only return.
    refused: cranelift_codegen::ir::Block,
    /// This image found the failure: report it, then return.
    panicked: cranelift_codegen::ir::Block,
}

impl Entry<'_, '_> {
    fn call(&mut self, callee: FuncId, args: &[Value]) -> Option<Value> {
        let callee = self.module.declare_func_in_func(callee, self.b.func);
        let call = self.b.ins().call(callee, args);
        self.b.inst_results(call).first().copied()
    }

    fn require(&mut self, callee: FuncId, args: &[Value], otherwise: cranelift_codegen::ir::Block) {
        let admitted = self.call(callee, args).expect("host calls return a status");
        let next = self.b.create_block();
        self.b.ins().brif(admitted, next, &[], otherwise, &[]);
        self.b.switch_to_block(next);
    }

    fn field(&mut self, callee: FuncId, index: usize, rest: &[Value]) {
        let index = self.b.ins().iconst(types::I64, index as i64);
        let mut args = self.turn.to_vec();
        args.push(index);
        args.extend(rest);
        self.require(callee, &args, self.panicked);
    }

    /// Address of a fresh stack word for a call that returns through a pointer.
    fn out_word(&mut self) -> (cranelift_codegen::ir::StackSlot, Value) {
        let slot =
            self.b
                .create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 3));
        let address = self.b.ins().stack_addr(types::I64, slot, 0);
        (slot, address)
    }

    /// Run one compiled expression over the current field values.
    fn evaluate(&mut self, code: FuncId, state: &[Value], message: Value) -> Value {
        let zero = self.b.ins().iconst(types::I64, 0);
        let mut args = [zero; MAX_FIELDS + 1];
        args[..state.len()].copy_from_slice(state);
        args[state.len()] = message;
        let (slot, address) = self.out_word();
        let mut call = args.to_vec();
        call.push(address);
        let status = self.call(code, &call).expect("scalar status");
        let failed = self.b.ins().icmp_imm_s(IntCC::NotEqual, status, 0);
        let next = self.b.create_block();
        self.b.ins().brif(failed, self.panicked, &[], next, &[]);
        self.b.switch_to_block(next);
        self.b.ins().stack_load(types::I64, types::I64, slot, 0)
    }
}

/// Define an exported entry whose first three parameters are the turn. `body`
/// leaves the builder in the block that returns normally.
fn define_entry(
    module: &mut ObjectModule,
    host: &Host,
    name: &str,
    message: bool,
    body: impl FnOnce(&mut Entry<'_, '_>, &[Value]) -> Option<Value>,
) -> Result<(), String> {
    let mut sig = module.make_signature();
    sig.params
        .extend(vec![AbiParam::new(types::I64); 3 + usize::from(message)]);
    if message {
        sig.returns.push(AbiParam::new(types::I64));
    }
    let id = module
        .declare_function(name, Linkage::Export, &sig)
        .map_err(|e| e.to_string())?;
    let mut ctx = module.make_context();
    ctx.func.signature = sig;
    let mut scratch = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut scratch);
    let entry = b.create_block();
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    let args = b.block_params(entry).to_vec();
    let (refused, panicked) = (b.create_block(), b.create_block());
    let mut e = Entry {
        module,
        b,
        turn: [args[0], args[1], args[2]],
        refused,
        panicked,
    };
    let result = body(&mut e, &args);
    e.b.ins().return_(result.as_slice());
    e.b.switch_to_block(panicked);
    e.call(host.panic, &[]);
    e.b.ins().jump(refused, &[]);
    e.b.switch_to_block(refused);
    let none = message.then(|| e.b.ins().iconst(types::I64, 0));
    e.b.ins().return_(none.as_slice());
    e.b.seal_all_blocks();
    let Entry { module, b, .. } = e;
    b.finalize(module.target_config());
    backend::define_checked(module, id, &mut ctx)
}

fn define_init(
    module: &mut ObjectModule,
    host: &Host,
    decl: &ActorDecl,
    start: &[(usize, FuncId)],
) -> Result<(), String> {
    let name = format!("oreslang_actor_{}_init", decl.actor_type);
    define_entry(module, host, &name, false, |e, _| {
        // `check_restartable` proved no placeholder below is ever read.
        let mut state: Vec<Value> = decl
            .fields
            .iter()
            .map(|f| {
                e.b.ins()
                    .iconst(types::I64, f.constant_init.unwrap_or_default())
            })
            .collect();
        let message = e.b.ins().iconst(types::I64, 0);
        for (field, code) in start {
            state[*field] = e.evaluate(*code, &state, message);
        }
        for (at, FieldDecl { mutable, .. }) in decl.fields.iter().enumerate() {
            let writable = e.b.ins().iconst(types::I32, i64::from(*mutable));
            e.field(host.field_init, at, &[state[at], writable]);
        }
        None
    })
}

fn define_on_message(
    module: &mut ObjectModule,
    host: &Host,
    decl: &ActorDecl,
    receive: &[(usize, FuncId)],
    send: Option<FuncId>,
) -> Result<(), String> {
    let name = format!("oreslang_actor_{}_on_message", decl.actor_type);
    define_entry(module, host, &name, true, |e, args| {
        // The message lives in the actor's own logical frame, as on LLVM.
        e.require(host.frame_push, &[], e.refused);
        e.require(host.frame_store, &[args[3]], e.refused);
        let (slot, address) = e.out_word();
        e.require(host.frame_load, &[address], e.refused);
        let message = e.b.ins().stack_load(types::I64, types::I64, slot, 0);
        let mut state = Vec::new();
        for at in 0..decl.fields.len() {
            let (slot, address) = e.out_word();
            e.field(host.field_read, at, &[address]);
            state.push(e.b.ins().stack_load(types::I64, types::I64, slot, 0));
        }
        for (field, code) in receive {
            state[*field] = e.evaluate(*code, &state, message);
        }
        let sent = match send {
            Some(code) => e.evaluate(code, &state, message),
            None => e.b.ins().iconst(types::I64, 0),
        };
        for (at, value) in state.iter().enumerate() {
            if receive.iter().any(|(field, _)| *field == at) {
                e.field(host.field_write, at, &[*value]);
            }
        }
        e.require(host.frame_pop, &[], e.refused);
        Some(sent)
    })
}
