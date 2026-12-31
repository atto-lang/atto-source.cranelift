//! Independent native code generation for the synchronous nominal graph.
//! Checked record/String ABI operations are shared with native runtimes; the
//! application control flow, typed calls and constructor values are CLIF.
use crate::nominal_frontend::{
    Binary, FlatShape, Function, HttpOp, Instruction, LoopScratch, ProcessOp, Program, Ty, Unary,
    Value as Guest, loop_can_exit,
};
use cranelift_codegen::ir::{
    AbiParam, Block, BlockArg, FuncRef, InstBuilder, MemFlagsData, StackSlotData, StackSlotKind,
    Value, condcodes::IntCC, types,
};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{DataDescription, FuncId, Linkage, Module, default_libcall_names};
use cranelift_object::{ObjectBuilder, ObjectModule};
use std::collections::{BTreeMap, BTreeSet};
#[cfg(test)]
#[path = "nominal_array_generation_test.rs"]
mod array_generation_test;
#[path = "nominal_http_native.rs"]
mod http;
#[path = "nominal_http_program.rs"]
mod http_program;
use http::HttpImports;
#[path = "nominal_cli_native.rs"]
mod cli;
use cli::CliImports;
#[path = "nominal_nio_native.rs"]
mod nio;
use nio::NioImports;
#[path = "nominal_actor_native.rs"]
mod generic_actor;
use generic_actor::{GenericActorImports, TaskImports};
#[path = "nominal_actor_v2_native.rs"]
mod actor_v2;
use crate::nominal_frontend::ActorValueLayout;
use actor_v2::{AccessIds, ChannelProbeImports, LayoutData, PipeImports, V2Imports};

const I64: cranelift_codegen::ir::Type = types::I64;
const I32: cranelift_codegen::ir::Type = types::I32;
// Each shared ABI region admits 64 live array owners. The invocation
// owns a bounded table of regions and nonrecycled logical array indices.
const ARRAYS_PER_REGION: i64 = 64;
const ROOT_REGION_LIMIT: i64 = 64;
const MAX_NATIVE_CALL_DEPTH: i64 = 512;
const ROOT_ARRAY_LIMIT: i64 = ARRAYS_PER_REGION * ROOT_REGION_LIMIT;
// A private array handle is (generation << ARRAY_SLOT_BITS) | (slot + 1). A
// generation is never reused, so a stale handle never names a later array. Each
// request takes a new generation: the 46-bit range lasts over two years at one
// million requests per second. NativeRegionHandle.h uses the same layout.
const ARRAY_SLOT_BITS: i64 = 17;
const ARRAY_SLOT_MASK: i64 = (1 << ARRAY_SLOT_BITS) - 1;
const ARRAY_GENERATION_LIMIT: i64 = (1 << (63 - ARRAY_SLOT_BITS)) - 1;
const _: () = assert!(ROOT_ARRAY_LIMIT <= ARRAY_SLOT_MASK);
const ARRAY_COUNT: i32 = 0;
const REGION_COUNT: i32 = 8;
const ARRAY_GENERATION: i32 = 16;
const ARRAY_MARK_COUNT: i32 = 24;
const ARRAY_MARK_REGIONS: i32 = 32;
const ARRAY_SCRATCH_ACTIVE: i32 = 40;
const ARRAY_REGIONS: i32 = 48;
const ARRAY_TOKENS: i32 = ARRAY_REGIONS + ROOT_REGION_LIMIT as i32 * 8;
const ARRAY_GENERATIONS: i32 = ARRAY_TOKENS + ROOT_ARRAY_LIMIT as i32 * 8;
const ARRAY_CLI_ROOT: i32 = ARRAY_GENERATIONS + ROOT_ARRAY_LIMIT as i32 * 8;
const ARRAY_CLI_SCRATCH: i32 = ARRAY_CLI_ROOT + 8;
const ARRAY_ACTOR_STATE: i32 = ARRAY_CLI_SCRATCH + 8;
const ARRAY_CONTEXT_BYTES: i32 = ARRAY_ACTOR_STATE + 8;
fn declare(
    module: &mut ObjectModule,
    name: &str,
    linkage: Linkage,
    params: usize,
    returns: &[cranelift_codegen::ir::Type],
) -> Result<FuncId, String> {
    let mut signature = module.make_signature();
    signature
        .params
        .extend((0..params).map(|_| AbiParam::new(I64)));
    signature
        .returns
        .extend(returns.iter().copied().map(AbiParam::new));
    module
        .declare_function(name, linkage, &signature)
        .map_err(|e| e.to_string())
}
fn call(builder: &mut FunctionBuilder<'_>, function: FuncRef, args: &[Value]) -> Value {
    let call = builder.ins().call(function, args);
    builder.inst_results(call)[0]
}
fn constant(builder: &mut FunctionBuilder<'_>, value: i64) -> Value {
    builder.ins().iconst(I64, value)
}
fn guard(builder: &mut FunctionBuilder<'_>, condition: Value, fail: Block) {
    let next = builder.create_block();
    builder.ins().brif(condition, next, &[], fail, &[]);
    builder.switch_to_block(next);
    builder.seal_block(next);
}
fn zero_guard(builder: &mut FunctionBuilder<'_>, status: Value, fail: Block) {
    let ok = builder.ins().icmp_imm_s(IntCC::Equal, status, 0);
    guard(builder, ok, fail);
}
fn one_guard(builder: &mut FunctionBuilder<'_>, value: Value, fail: Block) {
    let ok = builder.ins().icmp_imm_s(IntCC::NotEqual, value, 0);
    guard(builder, ok, fail);
}

fn indexed_address(
    builder: &mut FunctionBuilder<'_>,
    context: Value,
    offset: i32,
    index: Value,
) -> Value {
    let start = builder.ins().iadd_imm_s(context, i64::from(offset));
    let displacement = builder.ins().ishl_imm_s(index, 3);
    builder.ins().iadd(start, displacement)
}
fn region_address(builder: &mut FunctionBuilder<'_>, context: Value, slot: Value) -> Value {
    let index = builder.ins().ushr_imm_s(slot, 6);
    indexed_address(builder, context, ARRAY_REGIONS, index)
}
struct TextImports<T> {
    begin: T,
    end: T,
    healthy: T,
    literal: T,
    from_int: T,
    from_bool: T,
    concat: T,
    equal: T,
    starts_with: T,
    scalar_length: T,
    replace: T,
}
#[derive(Clone, Copy)]
struct ArrayImports<T> {
    begin: T,
    new: T,
    add: T,
    size: T,
    get: T,
    pop: Option<T>,
    set: Option<T>,
    decode_codepoints: Option<T>,
    encode_codepoints: Option<T>,
    drop: T,
    end: T,
}
struct PrintImports<T> {
    view: T,
    from_int: T,
    from_bool: T,
    write: T,
}
struct ProcessImports<T> {
    unique_id: T,
    monotonic_ns: T,
    unix_ms: T,
}
struct Imports<T> {
    begin: T,
    end: T,
    new: T,
    new_mutable: T,
    check: T,
    check_shape: T,
    get: T,
    set: T,
    text: Option<TextImports<T>>,
    arrays: Option<ArrayImports<T>>,
    stdout: Option<PrintImports<T>>,
    process: Option<ProcessImports<T>>,
    http: Option<HttpImports<T>>,
    cli: Option<CliImports<T>>,
    generic_actor: Option<GenericActorImports<T>>,
    task: Option<TaskImports<T>>,
    v2: Option<V2Imports<T>>,
    pipe: Option<PipeImports<T>>,
    channel_probe: Option<ChannelProbeImports<T>>,
    nio: Option<NioImports<T>>,
}
impl Imports<FuncId> {
    fn declare(
        module: &mut ObjectModule,
        program: &Program,
        http_ops: Option<&BTreeSet<HttpOp>>,
    ) -> Result<Self, String> {
        let Program {
            uses_text,
            uses_arrays,
            uses_stdout,
            uses_process,
            uses_pop,
            uses_codepoints,
            uses_array_set,
            uses_cli,
            ..
        } = *program;
        let http = http_ops
            .map(|used| HttpImports::declare(module, used))
            .transpose()?;
        let stdout_write = if uses_stdout {
            let mut signature = module.make_signature();
            signature
                .params
                .extend([I32, I64, I64].into_iter().map(AbiParam::new));
            signature.returns.push(AbiParam::new(I64));
            Some(
                module
                    .declare_function("write", Linkage::Import, &signature)
                    .map_err(|e| e.to_string())?,
            )
        } else {
            None
        };
        let array_set = if uses_array_set {
            Some(declare(
                module,
                "oreslang_int_array_set",
                Linkage::Import,
                4,
                &[],
            )?)
        } else {
            None
        };
        let array_void = if uses_arrays {
            Some((
                declare(module, "oreslang_int_array_drop", Linkage::Import, 2, &[])?,
                declare(
                    module,
                    "oreslang_int_array_region_close",
                    Linkage::Import,
                    1,
                    &[],
                )?,
            ))
        } else {
            None
        };
        let cli = uses_cli.then(|| CliImports::declare(module)).transpose()?;
        let generic_actor = program
            .actors
            .iter()
            .any(|actor| actor.generic.is_some() || actor.pipe.is_some())
            .then(|| GenericActorImports::declare(module))
            .transpose()?;
        let v2 = (program
            .actors
            .iter()
            .any(|a| a.pipe.is_some() || a.generic.as_ref().is_some_and(|g| g.v2))
            || program.tasks.iter().any(|t| t.layout.is_some())
            || !program.channels.is_empty())
        .then(|| V2Imports::declare(module))
        .transpose()?;
        let pipe = program
            .actors
            .iter()
            .any(|actor| actor.pipe.is_some())
            .then(|| PipeImports::declare(module))
            .transpose()?;
        let channel_probe = program
            .uses_channel_probe
            .then(|| ChannelProbeImports::declare(module))
            .transpose()?;
        let nio = program
            .uses_nio
            .then(|| NioImports::declare(module))
            .transpose()?;
        let task = (!program.tasks.is_empty())
            .then(|| TaskImports::declare(module))
            .transpose()?;
        let mut import = |name, count, ty| declare(module, name, Linkage::Import, count, &[ty]);
        let text = if uses_text {
            Some(TextImports {
                begin: import("ores_string_region_begin", 1, I64)?,
                end: import("ores_string_region_end", 0, I64)?,
                healthy: import("ores_string_region_is_healthy", 0, I32)?,
                literal: import("ores_string_literal", 2, I64)?,
                from_int: import("ores_string_from_i64", 1, I64)?,
                from_bool: import("ores_string_from_bool", 1, I64)?,
                concat: import("ores_string_concat", 2, I64)?,
                equal: import("ores_string_equal", 2, I64)?,
                starts_with: import("ores_string_starts_with", 2, I64)?,
                scalar_length: import("ores_string_scalar_length", 1, I64)?,
                replace: import("ores_string_replace_literal", 3, I64)?,
            })
        } else {
            None
        };
        let stdout = if let Some(write) = stdout_write {
            Some(PrintImports {
                write,
                view: import("ores_string_region_view", 3, I32)?,
                from_int: import("ores_string_from_i64", 1, I64)?,
                from_bool: import("ores_string_from_bool", 1, I64)?,
            })
        } else {
            None
        };
        let process = if uses_process {
            Some(ProcessImports {
                unique_id: import("ores_source_process_unique_id", 1, I32)?,
                monotonic_ns: import("ores_source_process_monotonic_ns", 1, I32)?,
                unix_ms: import("ores_source_process_unix_ms", 1, I32)?,
            })
        } else {
            None
        };
        let arrays = if let Some((drop, end)) = array_void {
            Some(ArrayImports {
                begin: import(
                    if uses_cli || http.as_ref().is_some_and(|http| http.client.is_some()) {
                        "oreslang_int_array_try_region_open_cli"
                    } else {
                        "oreslang_int_array_try_region_open"
                    },
                    1,
                    I32,
                )?,
                new: import("oreslang_int_array_try_new", 2, I32)?,
                add: import("oreslang_int_array_try_add", 3, I32)?,
                size: import("oreslang_int_array_length", 2, I64)?,
                get: import("oreslang_int_array_try_get_copy", 4, I32)?,
                set: array_set,
                decode_codepoints: if uses_codepoints {
                    Some(import("ores_string_region_decode_codepoints", 3, I32)?)
                } else {
                    None
                },
                encode_codepoints: if uses_codepoints {
                    Some(import("ores_string_region_encode_codepoints", 3, I32)?)
                } else {
                    None
                },
                pop: if uses_pop {
                    Some(import("oreslang_int_array_try_pop_owned", 5, I32)?)
                } else {
                    None
                },
                drop,
                end,
            })
        } else {
            None
        };
        Ok(Self {
            begin: import("ores_record_region_begin", 0, I64)?,
            end: import("ores_record_region_end", 0, I64)?,
            new: import("ores_record_new", 3, I64)?,
            new_mutable: import("ores_record_new_mutable", 4, I64)?,
            check: import("ores_record_check", 2, I64)?,
            check_shape: import("ores_record_check_shape", 3, I64)?,
            get: import("ores_record_get", 3, I64)?,
            set: import("ores_record_set", 4, I64)?,
            text,
            arrays,
            stdout,
            process,
            http,
            cli,
            generic_actor,
            task,
            v2,
            pipe,
            channel_probe,
            nio,
        })
    }
    fn references(
        &self,
        module: &mut ObjectModule,
        ctx: &mut cranelift_codegen::Context,
    ) -> Imports<FuncRef> {
        let http = self.http.as_ref().map(|http| http.references(module, ctx));
        let cli = self.cli.as_ref().map(|cli| cli.references(module, ctx));
        let generic_actor = self
            .generic_actor
            .as_ref()
            .map(|actor| actor.references(module, ctx));
        let task = self.task.as_ref().map(|task| task.references(module, ctx));
        let v2 = self.v2.as_ref().map(|v2| v2.references(module, ctx));
        let pipe = self.pipe.as_ref().map(|pipe| pipe.references(module, ctx));
        let channel_probe = self
            .channel_probe
            .map(|probe| probe.references(module, ctx));
        let nio = self.nio.as_ref().map(|nio| nio.references(module, ctx));
        let mut reference = |id| module.declare_func_in_func(id, &mut ctx.func);
        Imports {
            http,
            cli,
            generic_actor,
            task,
            v2,
            pipe,
            channel_probe,
            nio,
            begin: reference(self.begin),
            end: reference(self.end),
            new: reference(self.new),
            new_mutable: reference(self.new_mutable),
            check: reference(self.check),
            check_shape: reference(self.check_shape),
            get: reference(self.get),
            set: reference(self.set),
            process: self.process.as_ref().map(|process| ProcessImports {
                unique_id: reference(process.unique_id),
                monotonic_ns: reference(process.monotonic_ns),
                unix_ms: reference(process.unix_ms),
            }),
            stdout: self.stdout.as_ref().map(|stdout| PrintImports {
                view: reference(stdout.view),
                from_int: reference(stdout.from_int),
                from_bool: reference(stdout.from_bool),
                write: reference(stdout.write),
            }),
            arrays: self.arrays.as_ref().map(|arrays| ArrayImports {
                begin: reference(arrays.begin),
                new: reference(arrays.new),
                add: reference(arrays.add),
                size: reference(arrays.size),
                get: reference(arrays.get),
                pop: arrays.pop.map(&mut reference),
                set: arrays.set.map(&mut reference),
                decode_codepoints: arrays.decode_codepoints.map(&mut reference),
                encode_codepoints: arrays.encode_codepoints.map(&mut reference),
                drop: reference(arrays.drop),
                end: reference(arrays.end),
            }),
            text: self.text.as_ref().map(|text| TextImports {
                begin: reference(text.begin),
                end: reference(text.end),
                healthy: reference(text.healthy),
                literal: reference(text.literal),
                from_int: reference(text.from_int),
                from_bool: reference(text.from_bool),
                concat: reference(text.concat),
                equal: reference(text.equal),
                starts_with: reference(text.starts_with),
                scalar_length: reference(text.scalar_length),
                replace: reference(text.replace),
            }),
        }
    }
}

enum LocalStorage {
    Ssa(Vec<Variable>),
    Root(Value, i32),
}
#[derive(Clone, Copy)]
struct PreparedOutput {
    ty: Ty,
    stderr: bool,
}

fn tail_output(function: &Function) -> Option<PreparedOutput> {
    if function.result != Ty::Void
        || function.body.len() < 2
        || direct_output(&function.body[..function.body.len() - 2])
    {
        return None;
    }
    match &function.body[function.body.len() - 2..] {
        [
            Instruction::Eval(Guest::Print(ty, stderr, _)),
            Instruction::Return(None),
        ] => Some(PreparedOutput {
            ty: *ty,
            stderr: *stderr,
        }),
        _ => None,
    }
}

struct FunctionGraph<'a> {
    ids: &'a [Option<FuncId>],
    prepared: &'a [Option<PreparedOutput>],
    serve: &'a BTreeMap<usize, (FuncId, FuncId)>,
    inline: &'a BTreeSet<usize>,
    tasks: &'a BTreeMap<usize, (FuncId, FuncId, FuncId)>,
    task_v2_prepare: &'a BTreeMap<usize, FuncId>,
    layouts: &'a BTreeMap<ActorValueLayout, LayoutData>,
    array_access: Option<AccessIds<FuncId>>,
}
fn serve_refs(
    module: &mut ObjectModule,
    ctx: &mut cranelift_codegen::Context,
    graph: &FunctionGraph<'_>,
) -> BTreeMap<usize, (FuncRef, FuncRef)> {
    graph
        .serve
        .iter()
        .map(|(index, (step, retire))| {
            (
                *index,
                (
                    module.declare_func_in_func(*step, &mut ctx.func),
                    module.declare_func_in_func(*retire, &mut ctx.func),
                ),
            )
        })
        .collect()
}

fn task_refs(
    module: &mut ObjectModule,
    ctx: &mut cranelift_codegen::Context,
    graph: &FunctionGraph<'_>,
) -> BTreeMap<usize, (FuncRef, FuncRef, FuncRef)> {
    graph
        .tasks
        .iter()
        .map(|(index, (init, resume, retire))| {
            (
                *index,
                (
                    module.declare_func_in_func(*init, &mut ctx.func),
                    module.declare_func_in_func(*resume, &mut ctx.func),
                    module.declare_func_in_func(*retire, &mut ctx.func),
                ),
            )
        })
        .collect()
}
type V2References = (
    BTreeMap<usize, FuncRef>,
    BTreeMap<ActorValueLayout, cranelift_codegen::ir::GlobalValue>,
    Option<AccessIds<FuncRef>>,
);
fn v2_refs(
    module: &mut ObjectModule,
    ctx: &mut cranelift_codegen::Context,
    graph: &FunctionGraph<'_>,
) -> V2References {
    let prepare = graph
        .task_v2_prepare
        .iter()
        .map(|(id, f)| (*id, module.declare_func_in_func(*f, &mut ctx.func)))
        .collect();
    let layouts = graph
        .layouts
        .iter()
        .map(|(layout, data)| {
            (
                layout.clone(),
                module.declare_data_in_func(data.layout, &mut ctx.func),
            )
        })
        .collect();
    let access = graph.array_access.map(|ids| ids.references(module, ctx));
    (prepare, layouts, access)
}
struct Lower<'a, 'b> {
    builder: &'a mut FunctionBuilder<'b>,
    imports: Imports<FuncRef>,
    functions: Vec<Option<FuncRef>>,
    prepared_outputs: Vec<Option<PreparedOutput>>,
    serve_callbacks: BTreeMap<usize, (FuncRef, FuncRef)>,
    task_callbacks: BTreeMap<usize, (FuncRef, FuncRef, FuncRef)>,
    task_v2_prepare: BTreeMap<usize, FuncRef>,
    value_layouts: BTreeMap<ActorValueLayout, cranelift_codegen::ir::GlobalValue>,
    array_access: Option<AccessIds<FuncRef>>,
    texts: BTreeMap<String, cranelift_codegen::ir::GlobalValue>,
    locals: LocalStorage,
    array_context: Option<Value>,
    actor_heap: Option<[Value; 3]>,
    depth: Value,
    breaks: Vec<Block>,
    continues: Vec<Block>,
    fail: Block,
    exception: Block,
}
impl Lower<'_, '_> {
    fn load_local(&mut self, index: usize) -> Result<Value, String> {
        match &self.locals {
            LocalStorage::Ssa(locals) => Ok(self.builder.use_var(locals[index])),
            LocalStorage::Root(base, offset) => Ok(self.builder.ins().load(
                I64,
                MemFlagsData::new(),
                *base,
                *offset + (index * 8) as i32,
            )),
        }
    }
    fn store_local(&mut self, index: usize, value: Value) -> Result<(), String> {
        match &self.locals {
            LocalStorage::Ssa(locals) => self.builder.def_var(locals[index], value),
            LocalStorage::Root(base, offset) => {
                self.builder.ins().store(
                    MemFlagsData::new(),
                    value,
                    *base,
                    *offset + (index * 8) as i32,
                );
            }
        }
        Ok(())
    }
    fn checked_call_status(&mut self, status: Value) {
        let thrown = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 2);
        let normal = self.builder.create_block();
        self.builder
            .ins()
            .brif(thrown, self.exception, &[], normal, &[]);
        self.builder.switch_to_block(normal);
        self.builder.seal_block(normal);
        zero_guard(self.builder, status, self.fail);
    }
    fn healthy_text(&mut self) -> Result<(), String> {
        let text = self.imports.text.as_ref().ok_or("E_NOMINAL_TEXT_ABI")?;
        let good = call(self.builder, text.healthy, &[]);
        one_guard(self.builder, good, self.fail);
        Ok(())
    }
    fn array_handle(&mut self, array: Value) -> Result<(Value, Value), String> {
        let context = self.array_context.ok_or("E_NOMINAL_ARRAY_CONTEXT")?;
        let generation = self.builder.ins().ushr_imm_s(array, ARRAY_SLOT_BITS);
        let slot_one = self.builder.ins().band_imm_s(array, ARRAY_SLOT_MASK);
        one_guard(self.builder, slot_one, self.fail);
        let count = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), context, ARRAY_COUNT);
        let admitted = self
            .builder
            .ins()
            .icmp(IntCC::UnsignedLessThanOrEqual, slot_one, count);
        guard(self.builder, admitted, self.fail);
        let slot = self.builder.ins().iadd_imm_s(slot_one, -1);
        let generation_slot = indexed_address(self.builder, context, ARRAY_GENERATIONS, slot);
        let expected = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), generation_slot, 0);
        let matches = self.builder.ins().icmp(IntCC::Equal, generation, expected);
        guard(self.builder, matches, self.fail);
        let address = region_address(self.builder, context, slot);
        let region = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), address, 0);
        let address = indexed_address(self.builder, context, ARRAY_TOKENS, slot);
        let token = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), address, 0);
        one_guard(self.builder, token, self.fail);
        Ok((region, token))
    }
    fn writable_array(&mut self, array: Value) -> Result<(Value, Value), String> {
        self.writable_array_typed(array, false)
    }
    fn writable_array_typed(
        &mut self,
        array: Value,
        scalar: bool,
    ) -> Result<(Value, Value), String> {
        let (region, token) = self.array_handle(array)?;
        // A checked mutable loan may write Int/Bool into a persistent owner
        // during a CLI scratch turn. Scalar elements cannot retain a scratch
        // reference; owning/reference elements still require current generation.
        if scalar && self.imports.cli.is_some() {
            return Ok((region, token));
        }
        let context = self.array_context.ok_or("E_NOMINAL_ARRAY_CONTEXT")?;
        let scratch =
            self.builder
                .ins()
                .load(I64, MemFlagsData::new(), context, ARRAY_SCRATCH_ACTIVE);
        let no_scratch = self.builder.ins().icmp_imm_s(IntCC::Equal, scratch, 0);
        let generation = self.builder.ins().ushr_imm_s(array, ARRAY_SLOT_BITS);
        let current = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), context, ARRAY_GENERATION);
        let in_scratch = self.builder.ins().icmp(IntCC::Equal, generation, current);
        let writable = self.builder.ins().bor(no_scratch, in_scratch);
        guard(self.builder, writable, self.fail);
        Ok((region, token))
    }
    fn array_allocate(&mut self, values: &[Value]) -> Result<Value, String> {
        let context = self.array_context.ok_or("E_NOMINAL_ARRAY_CONTEXT")?;
        let arrays = self.imports.arrays.as_ref().ok_or("E_NOMINAL_ARRAY_ABI")?;
        let count = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), context, ARRAY_COUNT);
        let admitted =
            self.builder
                .ins()
                .icmp_imm_s(IntCC::UnsignedLessThan, count, ROOT_ARRAY_LIMIT);
        guard(self.builder, admitted, self.fail);
        let region_slot = region_address(self.builder, context, count);
        let in_region = self.builder.ins().band_imm_s(count, ARRAYS_PER_REGION - 1);
        let ready = self.builder.create_block();
        let create = self.builder.create_block();
        self.builder.ins().brif(in_region, ready, &[], create, &[]);
        self.builder.switch_to_block(create);
        self.builder.seal_block(create);
        let status = call(self.builder, arrays.begin, &[region_slot]);
        zero_guard(self.builder, status, self.fail);
        let opened = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), context, REGION_COUNT);
        let opened = self.builder.ins().iadd_imm_s(opened, 1);
        self.builder
            .ins()
            .store(MemFlagsData::new(), opened, context, REGION_COUNT);
        self.builder.ins().jump(ready, &[]);
        self.builder.switch_to_block(ready);
        self.builder.seal_block(ready);
        let region = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), region_slot, 0);
        let address = indexed_address(self.builder, context, ARRAY_TOKENS, count);
        let status = call(self.builder, arrays.new, &[region, address]);
        zero_guard(self.builder, status, self.fail);
        let token = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), address, 0);
        let generation =
            self.builder
                .ins()
                .load(I64, MemFlagsData::new(), context, ARRAY_GENERATION);
        let generation_slot = indexed_address(self.builder, context, ARRAY_GENERATIONS, count);
        self.builder
            .ins()
            .store(MemFlagsData::new(), generation, generation_slot, 0);
        let next = self.builder.ins().iadd_imm_s(count, 1);
        self.builder
            .ins()
            .store(MemFlagsData::new(), next, context, ARRAY_COUNT);
        for value in values {
            let status = call(self.builder, arrays.add, &[region, token, *value]);
            zero_guard(self.builder, status, self.fail);
        }
        // The generation and slot are private compiler handle identity.
        // A new request generation can reuse retired physical array slots
        // without reviving any prior request's logical handle.
        let generation = self.builder.ins().ishl_imm_s(generation, ARRAY_SLOT_BITS);
        Ok(self.builder.ins().bor(generation, next))
    }
    fn array_read(&mut self, array: Value, index: Value) -> Result<Value, String> {
        let (region, token) = self.array_handle(array)?;
        let arrays = self.imports.arrays.as_ref().ok_or("E_NOMINAL_ARRAY_ABI")?;
        let slot = self.builder.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            8,
            3,
        ));
        let address = self.builder.ins().stack_addr(I64, slot, 0);
        let admitted = call(self.builder, arrays.get, &[region, token, index, address]);
        one_guard(self.builder, admitted, self.fail);
        Ok(self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), address, 0))
    }
    fn array_size(&mut self, array: Value) -> Result<Value, String> {
        let (region, token) = self.array_handle(array)?;
        let arrays = self.imports.arrays.as_ref().ok_or("E_NOMINAL_ARRAY_ABI")?;
        Ok(call(self.builder, arrays.size, &[region, token]))
    }
    fn allocate_record(
        &mut self,
        schema: i64,
        writable_mask: u64,
        values: &[Value],
    ) -> Result<Value, String> {
        let address = if values.is_empty() {
            constant(self.builder, 0)
        } else {
            let size = u32::try_from(values.len() * 8).map_err(|e| e.to_string())?;
            let slot = self.builder.create_sized_stack_slot(StackSlotData::new(
                StackSlotKind::ExplicitSlot,
                size,
                3,
            ));
            let address = self.builder.ins().stack_addr(I64, slot, 0);
            for (index, value) in values.iter().enumerate() {
                self.builder
                    .ins()
                    .store(MemFlagsData::new(), *value, address, (index * 8) as i32);
            }
            address
        };
        let schema = constant(self.builder, schema);
        let count = constant(self.builder, values.len() as i64);
        let handle = if writable_mask == 0 {
            call(self.builder, self.imports.new, &[schema, count, address])
        } else {
            let mask = constant(self.builder, writable_mask as i64);
            call(
                self.builder,
                self.imports.new_mutable,
                &[schema, count, address, mask],
            )
        };
        one_guard(self.builder, handle, self.fail);
        Ok(handle)
    }
    fn sum_tag(&mut self, schema: i64, sum: Value) -> Value {
        let schema = constant(self.builder, schema);
        let fields = constant(self.builder, 2);
        let status = call(
            self.builder,
            self.imports.check_shape,
            &[sum, schema, fields],
        );
        zero_guard(self.builder, status, self.fail);
        let index = constant(self.builder, 0);
        let tag = call(self.builder, self.imports.get, &[sum, schema, index]);
        let valid = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::UnsignedLessThanOrEqual, tag, 1);
        guard(self.builder, valid, self.fail);
        tag
    }
    fn write_all(&mut self, write: FuncRef, fd: i64, ptr: Value, length: Value) {
        let header = self.builder.create_block();
        let body = self.builder.create_block();
        let done = self.builder.create_block();
        self.builder.append_block_param(header, I64);
        self.builder.append_block_param(header, I64);
        self.builder
            .ins()
            .jump(header, &[BlockArg::Value(ptr), BlockArg::Value(length)]);
        self.builder.switch_to_block(header);
        let ptr = self.builder.block_params(header)[0];
        let remaining = self.builder.block_params(header)[1];
        self.builder.ins().brif(remaining, body, &[], done, &[]);
        self.builder.switch_to_block(body);
        self.builder.seal_block(body);
        let fd = self.builder.ins().iconst(I32, fd);
        let wrote = call(self.builder, write, &[fd, ptr, remaining]);
        let positive = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::SignedGreaterThan, wrote, 0);
        let within = self
            .builder
            .ins()
            .icmp(IntCC::UnsignedLessThanOrEqual, wrote, remaining);
        let admitted = self.builder.ins().band(positive, within);
        guard(self.builder, admitted, self.fail);
        let ptr = self.builder.ins().iadd(ptr, wrote);
        let remaining = self.builder.ins().isub(remaining, wrote);
        self.builder
            .ins()
            .jump(header, &[BlockArg::Value(ptr), BlockArg::Value(remaining)]);
        self.builder.seal_block(header);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
    }
    fn print(&mut self, ty: Ty, stderr: bool, value: Value) -> Result<Value, String> {
        if self.imports.http.is_some() {
            return Err("E_HTTP_STDIO_CONTINUATION_UNIMPLEMENTED".into());
        }
        let fd = if stderr { 2 } else { 1 };
        let stdout = self.imports.stdout.as_ref().ok_or("E_NOMINAL_STDOUT_ABI")?;
        let write = stdout.write;
        let view = stdout.view;
        let handle = match ty {
            Ty::Text => value,
            Ty::Int => call(self.builder, stdout.from_int, &[value]),
            Ty::Bool => call(self.builder, stdout.from_bool, &[value]),
            _ => return Err("E_NOMINAL_STDOUT_TYPE".into()),
        };
        one_guard(self.builder, handle, self.fail);
        let slot = self.builder.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            16,
            3,
        ));
        let address = self.builder.ins().stack_addr(I64, slot, 0);
        let length_slot = self.builder.ins().iadd_imm_s(address, 8);
        let admitted = call(self.builder, view, &[handle, address, length_slot]);
        one_guard(self.builder, admitted, self.fail);
        let ptr = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), address, 0);
        let length = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), length_slot, 0);
        self.write_all(write, fd, ptr, length);
        let newline = self
            .texts
            .get("\n")
            .copied()
            .ok_or("E_NOMINAL_STDOUT_NEWLINE")?;
        let ptr = self.builder.ins().symbol_value(I64, newline);
        let length = constant(self.builder, 1);
        self.write_all(write, fd, ptr, length);
        Ok(constant(self.builder, 0))
    }
    fn call_guest(&mut self, function: usize, arguments: &[Guest]) -> Result<Value, String> {
        self.call_guest_ordered(function, arguments, None)
    }
    fn call_guest_ordered(
        &mut self,
        function: usize,
        arguments: &[Guest],
        slots: Option<&[usize]>,
    ) -> Result<Value, String> {
        let next_depth = self.builder.ins().iadd_imm_s(self.depth, 1);
        let mut args = vec![next_depth];
        if let Some(context) = self.array_context {
            args.push(context);
        }
        if let Some(slots) = slots {
            if slots.len() != arguments.len() {
                return Err("E_NOMINAL_ARGUMENT_ORDER".into());
            }
            let mut ordered = vec![None; arguments.len()];
            for (argument, slot) in arguments.iter().zip(slots) {
                let value = self.expression(argument)?;
                let target = ordered.get_mut(*slot).ok_or("E_NOMINAL_ARGUMENT_ORDER")?;
                if target.replace(value).is_some() {
                    return Err("E_NOMINAL_ARGUMENT_ORDER".into());
                }
            }
            for value in ordered {
                args.push(value.ok_or("E_NOMINAL_ARGUMENT_ORDER")?);
            }
        } else {
            for argument in arguments {
                args.push(self.expression(argument)?);
            }
        }
        let function =
            self.functions[function].ok_or_else(|| format!("E_NOMINAL_CALL_TARGET {function}"))?;
        let emitted = self.builder.ins().call(function, &args);
        let value = self.builder.inst_results(emitted)[0];
        let status = self.builder.inst_results(emitted)[1];
        self.checked_call_status(status);
        Ok(value)
    }
    fn expression(&mut self, expr: &Guest) -> Result<Value, String> {
        let result = match expr {
            Guest::Int(value) => constant(self.builder, *value),
            Guest::Text(text) => {
                let data = self
                    .texts
                    .get(text)
                    .copied()
                    .ok_or("E_NOMINAL_TEXT_LITERAL")?;
                let ptr = self.builder.ins().symbol_value(I64, data);
                let length = constant(self.builder, text.len() as i64);
                let runtime = self.imports.text.as_ref().ok_or("E_NOMINAL_TEXT_ABI")?;
                let handle = call(self.builder, runtime.literal, &[ptr, length]);
                one_guard(self.builder, handle, self.fail);
                self.healthy_text()?;
                handle
            }
            Guest::Local(index) => self.load_local(*index)?,
            Guest::Unary(op, operand) => {
                let value = self.expression(operand)?;
                match op {
                    Unary::Not => self.builder.ins().bxor_imm_s(value, 1),
                    Unary::Negate => {
                        let zero = constant(self.builder, 0);
                        let (result, overflow) = self.builder.ins().ssub_overflow(zero, value);
                        zero_guard(self.builder, overflow, self.fail);
                        result
                    }
                }
            }
            Guest::Binary(Binary::And, lhs, rhs) => {
                let condition = self.expression(lhs)?;
                self.choose(condition, Some(rhs), None, 0, 0)?
            }
            Guest::Binary(Binary::Or, lhs, rhs) => {
                let condition = self.expression(lhs)?;
                self.choose(condition, None, Some(rhs), 1, 0)?
            }
            Guest::Binary(op, lhs, rhs) => {
                let lhs = self.expression(lhs)?;
                let rhs = self.expression(rhs)?;
                match op {
                    Binary::Add | Binary::Sub | Binary::Mul => {
                        let (value, overflow) = match op {
                            Binary::Add => self.builder.ins().sadd_overflow(lhs, rhs),
                            Binary::Sub => self.builder.ins().ssub_overflow(lhs, rhs),
                            _ => self.builder.ins().smul_overflow(lhs, rhs),
                        };
                        zero_guard(self.builder, overflow, self.fail);
                        value
                    }
                    Binary::BitAnd => self.builder.ins().band(lhs, rhs),
                    Binary::BitXor => self.builder.ins().bxor(lhs, rhs),
                    Binary::Rem | Binary::Mod => {
                        one_guard(self.builder, rhs, self.fail);
                        // MIN rem -1 is 0, but a native remainder may trap on
                        // it. Every value rem 1 is 0 too, so divide by 1.
                        let negative_one = self.builder.ins().icmp_imm_s(IntCC::Equal, rhs, -1);
                        let one = constant(self.builder, 1);
                        let divisor = self.builder.ins().select(negative_one, one, rhs);
                        let rest = self.builder.ins().srem(lhs, divisor);
                        if *op == Binary::Rem {
                            rest
                        } else {
                            let size = self.builder.ins().iabs(rhs);
                            let raised = self.builder.ins().iadd(rest, size);
                            let negative =
                                self.builder
                                    .ins()
                                    .icmp_imm_s(IntCC::SignedLessThan, rest, 0);
                            self.builder.ins().select(negative, raised, rest)
                        }
                    }
                    Binary::ShiftLeft
                    | Binary::LogicalShiftRight
                    | Binary::ArithmeticShiftRight => {
                        let valid =
                            self.builder
                                .ins()
                                .icmp_imm_s(IntCC::UnsignedLessThanOrEqual, rhs, 63);
                        guard(self.builder, valid, self.fail);
                        match op {
                            Binary::ShiftLeft => self.builder.ins().ishl(lhs, rhs),
                            Binary::LogicalShiftRight => self.builder.ins().ushr(lhs, rhs),
                            _ => self.builder.ins().sshr(lhs, rhs),
                        }
                    }
                    Binary::Div => {
                        one_guard(self.builder, rhs, self.fail);
                        let min = self.builder.ins().icmp_imm_s(IntCC::Equal, lhs, i64::MIN);
                        let negative_one = self.builder.ins().icmp_imm_s(IntCC::Equal, rhs, -1);
                        let bad = self.builder.ins().band(min, negative_one);
                        zero_guard(self.builder, bad, self.fail);
                        self.builder.ins().sdiv(lhs, rhs)
                    }
                    Binary::Eq | Binary::Ne | Binary::Lt | Binary::Le | Binary::Gt | Binary::Ge => {
                        let code = match op {
                            Binary::Eq => IntCC::Equal,
                            Binary::Ne => IntCC::NotEqual,
                            Binary::Lt => IntCC::SignedLessThan,
                            Binary::Le => IntCC::SignedLessThanOrEqual,
                            Binary::Gt => IntCC::SignedGreaterThan,
                            _ => IntCC::SignedGreaterThanOrEqual,
                        };
                        let test = self.builder.ins().icmp(code, lhs, rhs);
                        self.builder.ins().uextend(I64, test)
                    }
                    Binary::Concat | Binary::TextEq | Binary::TextNe => {
                        let text = self.imports.text.as_ref().ok_or("E_NOMINAL_TEXT_ABI")?;
                        let callee = if *op == Binary::Concat {
                            text.concat
                        } else {
                            text.equal
                        };
                        let result = call(self.builder, callee, &[lhs, rhs]);
                        self.healthy_text()?;
                        if *op == Binary::Concat {
                            one_guard(self.builder, result, self.fail);
                        }
                        if *op == Binary::TextNe {
                            self.builder.ins().bxor_imm_s(result, 1)
                        } else {
                            result
                        }
                    }
                    Binary::And | Binary::Or => unreachable!(),
                }
            }
            Guest::Choose(condition, yes, no) => {
                let condition = self.expression(condition)?;
                self.choose(condition, Some(yes), Some(no), 0, 0)?
            }
            Guest::New(class, writable_mask, fields) => {
                let mut values = Vec::new();
                for field in fields {
                    values.push(self.expression(field)?);
                }
                self.allocate_record(*class as i64 + 1, *writable_mask, &values)?
            }
            Guest::Sum(schema, tag, payload) => {
                let tag = constant(self.builder, *tag);
                let payload = match payload {
                    Some(payload) => self.expression(payload)?,
                    None => constant(self.builder, 0),
                };
                self.allocate_record(*schema, 0, &[tag, payload])?
            }
            Guest::SumTest(schema, expected, sum) => {
                let sum = self.expression(sum)?;
                let tag = self.sum_tag(*schema, sum);
                let equals = self.builder.ins().icmp_imm_s(IntCC::Equal, tag, *expected);
                self.builder.ins().uextend(I64, equals)
            }
            Guest::SumUnwrapOr(schema, sum, fallback) => {
                let sum = self.expression(sum)?;
                let fallback = self.expression(fallback)?;
                let tag = self.sum_tag(*schema, sum);
                let schema = constant(self.builder, *schema);
                let field = constant(self.builder, 1);
                let value = call(self.builder, self.imports.get, &[sum, schema, field]);
                let some = self.builder.ins().icmp_imm_s(IntCC::Equal, tag, 1);
                self.builder.ins().select(some, value, fallback)
            }
            Guest::SumUnwrap(schema, expected, sum) => {
                let sum = self.expression(sum)?;
                let tag = self.sum_tag(*schema, sum);
                let equals = self.builder.ins().icmp_imm_s(IntCC::Equal, tag, *expected);
                guard(self.builder, equals, self.fail);
                let schema = constant(self.builder, *schema);
                let field = constant(self.builder, 1);
                call(self.builder, self.imports.get, &[sum, schema, field])
            }
            Guest::InterfaceCast(interface, class, object) => {
                let object = self.expression(object)?;
                let class = constant(self.builder, *class as i64);
                self.allocate_record((1 << 22) + *interface as i64, 0, &[class, object])?
            }
            Guest::InterfaceCall(interface, targets, receiver, arguments) => {
                let receiver = self.expression(receiver)?;
                let mut args = Vec::new();
                for argument in arguments {
                    args.push(self.expression(argument)?);
                }
                let schema = constant(self.builder, (1 << 22) + *interface as i64);
                let fields = constant(self.builder, 2);
                let status = call(
                    self.builder,
                    self.imports.check_shape,
                    &[receiver, schema, fields],
                );
                zero_guard(self.builder, status, self.fail);
                let class_index = constant(self.builder, 0);
                let object_index = constant(self.builder, 1);
                let class_id = call(
                    self.builder,
                    self.imports.get,
                    &[receiver, schema, class_index],
                );
                let object = call(
                    self.builder,
                    self.imports.get,
                    &[receiver, schema, object_index],
                );
                if targets.is_empty() {
                    // No concrete class in this closed graph can produce an
                    // interface owner. Any attempted call fails closed.
                    let rejected = self.builder.ins().iconst(I32, 0);
                    guard(self.builder, rejected, self.fail);
                    constant(self.builder, 0)
                } else {
                    let join = self.builder.create_block();
                    self.builder.append_block_param(join, I64);
                    for (class, function) in targets {
                        let selected =
                            self.builder
                                .ins()
                                .icmp_imm_s(IntCC::Equal, class_id, *class as i64);
                        let target = self.builder.create_block();
                        let next = self.builder.create_block();
                        self.builder.ins().brif(selected, target, &[], next, &[]);
                        self.builder.switch_to_block(target);
                        self.builder.seal_block(target);
                        let schema = constant(self.builder, *class as i64 + 1);
                        let status = call(self.builder, self.imports.check, &[object, schema]);
                        zero_guard(self.builder, status, self.fail);
                        let depth = self.builder.ins().iadd_imm_s(self.depth, 1);
                        let mut actuals = vec![depth];
                        actuals.extend(self.array_context);
                        actuals.push(object);
                        actuals.extend(args.iter().copied());
                        if self.prepared_outputs[*function].is_some() {
                            return Err("E_HTTP_STDIO_INTERFACE_CONTINUATION".into());
                        }
                        let function =
                            self.functions[*function].ok_or("E_NOMINAL_DYNAMIC_CALL_TARGET")?;
                        let emitted = self.builder.ins().call(function, &actuals);
                        let value = self.builder.inst_results(emitted)[0];
                        let status = self.builder.inst_results(emitted)[1];
                        self.checked_call_status(status);
                        self.builder.ins().jump(join, &[BlockArg::Value(value)]);
                        self.builder.switch_to_block(next);
                        self.builder.seal_block(next);
                    }
                    self.builder.ins().jump(self.fail, &[]);
                    self.builder.switch_to_block(join);
                    self.builder.seal_block(join);
                    self.builder.block_params(join)[0]
                }
            }
            Guest::Field(class, field, record) | Guest::TextField(class, field, record) => {
                let record = self.expression(record)?;
                let schema = constant(self.builder, *class as i64 + 1);
                let status = call(self.builder, self.imports.check, &[record, schema]);
                zero_guard(self.builder, status, self.fail);
                let index = constant(self.builder, *field as i64);
                let get = if matches!(expr, Guest::TextField(..)) {
                    self.imports
                        .cli
                        .as_ref()
                        .map_or(self.imports.get, |cli| cli.get_text)
                } else {
                    self.imports.get
                };
                call(self.builder, get, &[record, schema, index])
            }
            Guest::Call(function, arguments) => {
                if self.prepared_outputs[*function].is_some() {
                    return Err("E_HTTP_STDIO_CALL_REQUIRES_CONTINUATION".into());
                }
                self.call_guest(*function, arguments)?
            }
            Guest::CallOrdered(function, arguments, slots) => {
                if self.prepared_outputs[*function].is_some() {
                    return Err("E_HTTP_STDIO_CALL_REQUIRES_CONTINUATION".into());
                }
                self.call_guest_ordered(*function, arguments, Some(slots))?
            }
            Guest::Product(schema, elements) => {
                let values = elements
                    .iter()
                    .map(|value| self.expression(value))
                    .collect::<Result<Vec<_>, _>>()?;
                self.allocate_record(*schema, 0, &values)?
            }
            Guest::ProductIndex(schema, count, product, index) => {
                let owner = self.expression(product)?;
                let index = self.expression(index)?;
                let in_bounds =
                    self.builder
                        .ins()
                        .icmp_imm_s(IntCC::UnsignedLessThan, index, *count as i64);
                guard(self.builder, in_bounds, self.fail);
                let schema = constant(self.builder, *schema);
                let count = constant(self.builder, *count as i64);
                let checked = call(
                    self.builder,
                    self.imports.check_shape,
                    &[owner, schema, count],
                );
                zero_guard(self.builder, checked, self.fail);
                call(self.builder, self.imports.get, &[owner, schema, index])
            }
            Guest::ArrayNew(elements) => {
                let mut values = Vec::new();
                for element in elements {
                    values.push(self.expression(element)?);
                }
                self.array_allocate(&values)?
            }
            Guest::ArraySize(array) => {
                let token = self.expression(array)?;
                self.array_size(token)?
            }
            Guest::ArrayGetCopy(schema, array, index) => {
                let array = self.expression(array)?;
                let index = self.expression(index)?;
                let count = self.array_size(array)?;
                let some = self.builder.create_block();
                let none = self.builder.create_block();
                let join = self.builder.create_block();
                self.builder.append_block_param(join, I64);
                let valid = self
                    .builder
                    .ins()
                    .icmp(IntCC::UnsignedLessThan, index, count);
                self.builder.ins().brif(valid, some, &[], none, &[]);
                self.builder.switch_to_block(some);
                self.builder.seal_block(some);
                let value = self.array_read(array, index)?;
                let tag = constant(self.builder, 1);
                let result = self.allocate_record(*schema, 0, &[tag, value])?;
                self.builder.ins().jump(join, &[BlockArg::Value(result)]);
                self.builder.switch_to_block(none);
                self.builder.seal_block(none);
                let zero = constant(self.builder, 0);
                let result = self.allocate_record(*schema, 0, &[zero, zero])?;
                self.builder.ins().jump(join, &[BlockArg::Value(result)]);
                self.builder.switch_to_block(join);
                self.builder.seal_block(join);
                self.builder.block_params(join)[0]
            }
            Guest::ArrayGet(array, index) => {
                let token = self.expression(array)?;
                let index = self.expression(index)?;
                self.array_read(token, index)?
            }
            Guest::ArrayAdd(array, element, scalar) => {
                let token = self.expression(array)?;
                let value = self.expression(element)?;
                let (region, token) = self.writable_array_typed(token, *scalar)?;
                let arrays = self.imports.arrays.as_ref().ok_or("E_NOMINAL_ARRAY_ABI")?;
                let status = call(self.builder, arrays.add, &[region, token, value]);
                zero_guard(self.builder, status, self.fail);
                constant(self.builder, 0)
            }
            Guest::FlatArrayAdd(shape, array, element) => {
                self.flat_array_write(*shape, array, None, element)?
            }
            Guest::FlatArraySet(shape, array, index, element) => {
                self.flat_array_write(*shape, array, Some(index), element)?
            }
            Guest::ArraySet(array, index, element, ty) => {
                let array = self.expression(array)?;
                let index = self.expression(index)?;
                let element = self.expression(element)?;
                let count = self.array_size(array)?;
                let valid = self
                    .builder
                    .ins()
                    .icmp(IntCC::UnsignedLessThan, index, count);
                guard(self.builder, valid, self.fail);
                let (region, token) =
                    self.writable_array_typed(array, ty.persistent_array_element())?;
                let old = if *ty == Ty::Bytes {
                    Some(self.array_read(array, index)?)
                } else {
                    None
                };
                let set = self
                    .imports
                    .arrays
                    .as_ref()
                    .and_then(|arrays| arrays.set)
                    .ok_or("E_NOMINAL_ARRAY_SET_ABI")?;
                self.builder
                    .ins()
                    .call(set, &[region, token, index, element]);
                if let Some(old) = old {
                    let close = self
                        .imports
                        .nio
                        .as_ref()
                        .ok_or("E_NIO_RUNTIME")?
                        .close_bytes;
                    let status = call(self.builder, close, &[old]);
                    self.cli_success(status);
                }
                constant(self.builder, 0)
            }
            Guest::ArrayPop(schema, array) => {
                let array = self.expression(array)?;
                let (region, token) = self.writable_array(array)?;
                let pop = self
                    .imports
                    .arrays
                    .as_ref()
                    .and_then(|arrays| arrays.pop)
                    .ok_or("E_NOMINAL_POP_ABI")?;
                let slot = self.builder.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    8,
                    3,
                ));
                let address = self.builder.ins().stack_addr(I64, slot, 0);
                let zero = constant(self.builder, 0);
                self.builder
                    .ins()
                    .store(MemFlagsData::new(), zero, address, 0);
                // This root-owned array table stores typed logical handles as
                // elements. Its physical allocations remain rooted at the
                // invocation; pop moves the logical element with no copy.
                let state = call(self.builder, pop, &[region, token, zero, address, zero]);
                let tag = self.builder.ins().uextend(I64, state);
                let payload = self
                    .builder
                    .ins()
                    .load(I64, MemFlagsData::new(), address, 0);
                self.allocate_record(*schema, 0, &[tag, payload])?
            }
            Guest::Http(op, args) => self.http_operation(*op, args)?,
            Guest::Cli(op, args) => self.cli_operation(*op, args)?,
            Guest::TaskSpawnV2(index, layout, actor, text, channel, captures) => {
                self.task_spawn_v2(*index, layout, *actor, *text, *channel, captures)?
            }
            Guest::TaskSpawnV3(index, layout, actor, text, channel, nio, captures) => self
                .task_spawn_v3(
                    *index,
                    layout,
                    [*actor, *text, *channel, nio[0], nio[1], nio[2]],
                    captures,
                )?,
            Guest::ChannelNew(layout, capacity) => self.channel_new(layout, capacity)?,
            Guest::PipeOpen(source, actors, capacities, schema) => {
                self.pipe_open(source, actors, capacities, *schema)?
            }
            Guest::CliMixedSelect(..)
            | Guest::SuspCall(..)
            | Guest::TrapAwait(..)
            | Guest::StreamSink(..) => {
                return Err("E_CLI_V2_EXPRESSION_REQUIRES_CONTINUATION".into());
            }
            Guest::TaskSpawn(index, shape, actor_mask, text_mask, captures) => {
                self.task_spawn(*index, *shape, *actor_mask, *text_mask, captures)?
            }
            Guest::CliStaticSelect(..) => {
                return Err("E_CLI_STATIC_SELECT_REQUIRES_CONTINUATION".into());
            }
            Guest::HttpServe(index, server, receiver, lanes) => {
                let server = self.expression(server)?;
                let receiver = self.expression(receiver)?;
                let lanes = self.expression(lanes)?;
                let (step, retire) = *self
                    .serve_callbacks
                    .get(index)
                    .ok_or("E_HTTP_SERVE_CALLBACK")?;
                let step = self.builder.ins().func_addr(I64, step);
                let retire = self.builder.ins().func_addr(I64, retire);
                let serve = self.imports.http.as_ref().ok_or("E_HTTP_RUNTIME")?.serve;
                self.http_out(serve, vec![server, receiver, lanes, step, retire])
            }
            Guest::ActorInline(body, result) => {
                if self.imports.v2.is_none() || self.statements(body)? {
                    return Err("E_HTTP_ACTOR_INLINE_REQUIRES_CONTINUATION".into());
                }
                self.expression(result)?
            }
            Guest::StateGuard(body, result) => {
                if (self.actor_heap.is_none() && self.imports.v2.is_none())
                    || self.statements(body)?
                {
                    return Err("E_HTTP_ACTOR_STATE_GUARD".into());
                }
                self.expression(result)?
            }
            Guest::Await(ty, _) => {
                return Err(format!(
                    "E_HTTP_SOURCE_CONTINUATION_UNIMPLEMENTED await {ty:?}"
                ));
            }
            Guest::Process(op) => {
                let process = self
                    .imports
                    .process
                    .as_ref()
                    .ok_or("E_NOMINAL_PROCESS_RUNTIME")?;
                let function = match op {
                    ProcessOp::UniqueId => process.unique_id,
                    ProcessOp::MonotonicNs => process.monotonic_ns,
                    ProcessOp::UnixMs => process.unix_ms,
                };
                self.http_out(function, Vec::new())
            }
            Guest::ToText(ty, expression) => {
                let value = self.expression(expression)?;
                let text = self.imports.text.as_ref().ok_or("E_NOMINAL_TEXT_RUNTIME")?;
                let function = if *ty == Ty::Bool {
                    text.from_bool
                } else {
                    text.from_int
                };
                let result = call(self.builder, function, &[value]);
                let valid = self.builder.ins().icmp_imm_s(IntCC::NotEqual, result, 0);
                guard(self.builder, valid, self.fail);
                result
            }
            Guest::Print(ty, stderr, value) => {
                let value = self.expression(value)?;
                self.print(*ty, *stderr, value)?
            }
            Guest::TextCodepoints(receiver) => {
                let text = self.expression(receiver)?;
                let array = self.array_allocate(&[])?;
                let (region, token) = self.writable_array(array)?;
                let decode = self
                    .imports
                    .arrays
                    .as_ref()
                    .and_then(|arrays| arrays.decode_codepoints)
                    .ok_or("E_NOMINAL_STRING_CODEC_ABI")?;
                let status = call(self.builder, decode, &[text, region, token]);
                let ok = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 1);
                guard(self.builder, ok, self.fail);
                array
            }
            Guest::TextFromCodepoints(schema, array) => {
                let array = self.expression(array)?;
                let (region, token) = self.array_handle(array)?;
                let encode = self
                    .imports
                    .arrays
                    .as_ref()
                    .and_then(|arrays| arrays.encode_codepoints)
                    .ok_or("E_NOMINAL_STRING_CODEC_ABI")?;
                let slot = self.builder.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    8,
                    3,
                ));
                let address = self.builder.ins().stack_addr(I64, slot, 0);
                let status = call(self.builder, encode, &[region, token, address]);
                let ok = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 1);
                let success = self.builder.create_block();
                let error = self.builder.create_block();
                let join = self.builder.create_block();
                self.builder.append_block_param(join, I64);
                self.builder.ins().brif(ok, success, &[], error, &[]);
                self.builder.switch_to_block(success);
                self.builder.seal_block(success);
                let text = self
                    .builder
                    .ins()
                    .load(I64, MemFlagsData::new(), address, 0);
                let tag = constant(self.builder, 1);
                let result = self.allocate_record(*schema, 0, &[tag, text])?;
                self.builder.ins().jump(join, &[BlockArg::Value(result)]);
                self.builder.switch_to_block(error);
                self.builder.seal_block(error);
                let invalid = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 2);
                guard(self.builder, invalid, self.fail);
                let message = self.expression(&Guest::Text("invalid Unicode scalar".into()))?;
                let code = constant(self.builder, 1);
                let payload = self.allocate_record(
                    crate::nominal_frontend::ERROR_SCHEMA,
                    0,
                    &[code, message],
                )?;
                let tag = constant(self.builder, 0);
                let result = self.allocate_record(*schema, 0, &[tag, payload])?;
                self.builder.ins().jump(join, &[BlockArg::Value(result)]);
                self.builder.switch_to_block(join);
                self.builder.seal_block(join);
                self.builder.block_params(join)[0]
            }
            Guest::TextLength(receiver) => {
                let receiver = self.expression(receiver)?;
                let runtime = self.imports.text.as_ref().ok_or("E_NOMINAL_TEXT_ABI")?;
                let length = call(self.builder, runtime.scalar_length, &[receiver]);
                self.healthy_text()?;
                length
            }
            Guest::StartsWith(receiver, prefix) => {
                let receiver = self.expression(receiver)?;
                let prefix = self.expression(prefix)?;
                let runtime = self.imports.text.as_ref().ok_or("E_NOMINAL_TEXT_ABI")?;
                let result = call(self.builder, runtime.starts_with, &[receiver, prefix]);
                self.healthy_text()?;
                result
            }
            Guest::Replace(receiver, needle, replacement) => {
                let receiver = self.expression(receiver)?;
                let needle = self.expression(needle)?;
                let replacement = self.expression(replacement)?;
                let runtime = self.imports.text.as_ref().ok_or("E_NOMINAL_TEXT_ABI")?;
                let handle = call(
                    self.builder,
                    runtime.replace,
                    &[receiver, needle, replacement],
                );
                one_guard(self.builder, handle, self.fail);
                self.healthy_text()?;
                handle
            }
        };
        Ok(result)
    }
    fn choose(
        &mut self,
        condition: Value,
        yes: Option<&Guest>,
        no: Option<&Guest>,
        yes_const: i64,
        no_const: i64,
    ) -> Result<Value, String> {
        let yes_block = self.builder.create_block();
        let no_block = self.builder.create_block();
        let join = self.builder.create_block();
        self.builder.append_block_param(join, I64);
        self.builder
            .ins()
            .brif(condition, yes_block, &[], no_block, &[]);
        self.builder.switch_to_block(yes_block);
        self.builder.seal_block(yes_block);
        let value = match yes {
            Some(value) => self.expression(value)?,
            None => constant(self.builder, yes_const),
        };
        self.builder.ins().jump(join, &[BlockArg::Value(value)]);
        self.builder.switch_to_block(no_block);
        self.builder.seal_block(no_block);
        let value = match no {
            Some(value) => self.expression(value)?,
            None => constant(self.builder, no_const),
        };
        self.builder.ins().jump(join, &[BlockArg::Value(value)]);
        self.builder.switch_to_block(join);
        self.builder.seal_block(join);
        Ok(self.builder.block_params(join)[0])
    }
    fn statements(&mut self, code: &[Instruction]) -> Result<bool, String> {
        for (position, instr) in code.iter().enumerate() {
            match instr {
                Instruction::Let(index, expr) | Instruction::Set(index, expr) => {
                    let value = self.expression(expr)?;
                    self.store_local(*index, value)?;
                }
                Instruction::For(init, condition, step, body, scoped_ingress) => {
                    self.statements(init)?;
                    let header = self.builder.create_block();
                    let loop_body = self.builder.create_block();
                    let exit = self.builder.create_block();
                    self.builder.ins().jump(header, &[]);
                    self.builder.switch_to_block(header);
                    let condition = self.expression(condition)?;
                    self.builder
                        .ins()
                        .brif(condition, loop_body, &[], exit, &[]);
                    self.builder.switch_to_block(loop_body);
                    self.builder.seal_block(loop_body);
                    let scoped = if *scoped_ingress != LoopScratch::None {
                        Some(self.begin_cli_iteration()?)
                    } else {
                        None
                    };
                    let cleanup = scoped.map(|_| self.builder.create_block());
                    let step_block = self.builder.create_block();
                    self.breaks.push(cleanup.unwrap_or(exit));
                    self.continues.push(step_block);
                    let terminated = self.statements(body)?;
                    self.breaks.pop();
                    self.continues.pop();
                    if !terminated {
                        self.builder.ins().jump(step_block, &[]);
                    }
                    self.builder.switch_to_block(step_block);
                    self.builder.seal_block(step_block);
                    self.statements(step)?;
                    if let Some(owned) = scoped {
                        self.end_cli_iteration(owned)?;
                    }
                    self.builder.ins().jump(header, &[]);
                    if let Some(cleanup) = cleanup {
                        self.builder.switch_to_block(cleanup);
                        self.builder.seal_block(cleanup);
                        self.end_cli_iteration(scoped.expect("scoped cleanup"))?;
                        self.builder.ins().jump(exit, &[]);
                    }
                    self.builder.seal_block(header);
                    self.builder.switch_to_block(exit);
                    self.builder.seal_block(exit);
                }
                Instruction::ForEach(array_index, counter_index, element_index, array, body) => {
                    let token = self.expression(array)?;
                    let length = self.array_size(token)?;
                    self.store_local(*array_index, token)?;
                    let zero = constant(self.builder, 0);
                    self.store_local(*counter_index, zero)?;
                    let header = self.builder.create_block();
                    let loop_body = self.builder.create_block();
                    let exit = self.builder.create_block();
                    self.builder.ins().jump(header, &[]);
                    self.builder.switch_to_block(header);
                    let counter = self.load_local(*counter_index)?;
                    let condition =
                        self.builder
                            .ins()
                            .icmp(IntCC::UnsignedLessThan, counter, length);
                    self.builder
                        .ins()
                        .brif(condition, loop_body, &[], exit, &[]);
                    self.builder.switch_to_block(loop_body);
                    self.builder.seal_block(loop_body);
                    let value = self.array_read(token, counter)?;
                    self.store_local(*element_index, value)?;
                    let step = self.builder.create_block();
                    self.breaks.push(exit);
                    self.continues.push(step);
                    let terminated = self.statements(body)?;
                    self.breaks.pop();
                    self.continues.pop();
                    if !terminated {
                        self.builder.ins().jump(step, &[]);
                    }
                    self.builder.switch_to_block(step);
                    self.builder.seal_block(step);
                    let next = self.builder.ins().iadd_imm_s(counter, 1);
                    self.store_local(*counter_index, next)?;
                    self.builder.ins().jump(header, &[]);
                    self.builder.seal_block(header);
                    self.builder.switch_to_block(exit);
                    self.builder.seal_block(exit);
                }
                Instruction::Loop(body, _) => {
                    let header = self.builder.create_block();
                    let exit = self.builder.create_block();
                    self.builder.ins().jump(header, &[]);
                    self.builder.switch_to_block(header);
                    self.breaks.push(exit);
                    self.continues.push(header);
                    let terminated = self.statements(body)?;
                    self.breaks.pop();
                    self.continues.pop();
                    if !terminated {
                        self.builder.ins().jump(header, &[]);
                    }
                    self.builder.seal_block(header);
                    self.builder.switch_to_block(exit);
                    self.builder.seal_block(exit);
                    if position + 1 == code.len() && !loop_can_exit(body) {
                        self.builder.ins().jump(self.fail, &[]);
                        return Ok(true);
                    }
                }
                Instruction::Break => {
                    let exit = self
                        .breaks
                        .last()
                        .copied()
                        .ok_or("E_NOMINAL_BREAK_TARGET")?;
                    self.builder.ins().jump(exit, &[]);
                    return Ok(true);
                }
                Instruction::Try(body, failure_slot, catch) => {
                    let handler = self.builder.create_block();
                    let join = self.builder.create_block();
                    let outer = self.exception;
                    self.exception = handler;
                    let body_returns = self.statements(body)?;
                    self.exception = outer;
                    if !body_returns {
                        self.builder.ins().jump(join, &[]);
                    }
                    self.builder.switch_to_block(handler);
                    self.builder.seal_block(handler);
                    // The currently admitted catch binding is an opaque
                    // failure identity. Source cannot inspect an unlowered Error.
                    let failure = constant(self.builder, 0);
                    self.store_local(*failure_slot, failure)?;
                    let catch_returns = self.statements(catch)?;
                    if !catch_returns {
                        self.builder.ins().jump(join, &[]);
                    }
                    if body_returns && catch_returns {
                        return Ok(true);
                    }
                    self.builder.switch_to_block(join);
                    self.builder.seal_block(join);
                }
                Instruction::SetField(class, field, ty, receiver, rhs) => {
                    let receiver = self.expression(receiver)?;
                    let value = self.expression(rhs)?;
                    let schema = constant(self.builder, *class as i64 + 1);
                    let field = constant(self.builder, *field as i64);
                    let old = if matches!(ty, Ty::Array(_)) {
                        let current =
                            call(self.builder, self.imports.get, &[receiver, schema, field]);
                        let distinct = self.builder.ins().icmp(IntCC::NotEqual, current, value);
                        guard(self.builder, distinct, self.fail);
                        // Both arrays must be live owners in this segment's
                        // generation before the record can publish replacement.
                        self.writable_array(value)?;
                        let (region, token) = self.writable_array(current)?;
                        Some((current, region, token))
                    } else {
                        None
                    };
                    let setter = if matches!(ty, Ty::Int | Ty::Bool) {
                        self.imports
                            .cli
                            .as_ref()
                            .map_or(self.imports.set, |cli| cli.set_scalar)
                    } else {
                        self.imports.set
                    };
                    let status = call(self.builder, setter, &[receiver, schema, field, value]);
                    zero_guard(self.builder, status, self.fail);
                    if let Some((old, region, token)) = old {
                        let drop = self
                            .imports
                            .arrays
                            .as_ref()
                            .ok_or("E_NOMINAL_ARRAY_ABI")?
                            .drop;
                        self.builder.ins().call(drop, &[region, token]);
                        let context = self.array_context.ok_or("E_NOMINAL_ARRAY_CONTEXT")?;
                        let slot = self.builder.ins().band_imm_s(old, ARRAY_SLOT_MASK);
                        let slot = self.builder.ins().iadd_imm_s(slot, -1);
                        let address = indexed_address(self.builder, context, ARRAY_TOKENS, slot);
                        let zero = constant(self.builder, 0);
                        self.builder
                            .ins()
                            .store(MemFlagsData::new(), zero, address, 0);
                    }
                }
                Instruction::Eval(expr) => {
                    self.expression(expr)?;
                }
                Instruction::Throw(message) => {
                    self.expression(message)?;
                    self.builder.ins().jump(self.exception, &[]);
                    return Ok(true);
                }
                Instruction::Continue => {
                    let header = *self.continues.last().ok_or("E_NOMINAL_CONTINUE_TARGET")?;
                    self.builder.ins().jump(header, &[]);
                    return Ok(true);
                }
                Instruction::Panic(message) => {
                    self.expression(message)?;
                    self.builder.ins().jump(self.fail, &[]);
                    return Ok(true);
                }
                Instruction::Return(value) => {
                    let value = match value {
                        Some(value) => self.expression(value)?,
                        None => constant(self.builder, 0),
                    };
                    let success = self.builder.ins().iconst(I32, 0);
                    self.builder.ins().return_(&[value, success]);
                    return Ok(true);
                }
                Instruction::If(condition, yes, no) => {
                    let condition = self.expression(condition)?;
                    let yes_block = self.builder.create_block();
                    let no_block = self.builder.create_block();
                    let join = self.builder.create_block();
                    self.builder
                        .ins()
                        .brif(condition, yes_block, &[], no_block, &[]);
                    self.builder.switch_to_block(yes_block);
                    self.builder.seal_block(yes_block);
                    let yes_returns = self.statements(yes)?;
                    if !yes_returns {
                        self.builder.ins().jump(join, &[]);
                    }
                    self.builder.switch_to_block(no_block);
                    self.builder.seal_block(no_block);
                    let no_returns = self.statements(no)?;
                    if !no_returns {
                        self.builder.ins().jump(join, &[]);
                    }
                    if yes_returns && no_returns {
                        return Ok(true);
                    }
                    self.builder.switch_to_block(join);
                    self.builder.seal_block(join);
                }
            }
        }
        Ok(false)
    }
}

fn collect_expr(expr: &Guest, texts: &mut BTreeMap<String, ()>, calls: &mut Vec<usize>) {
    match expr {
        Guest::Text(text) => {
            texts.insert(text.clone(), ());
        }
        Guest::Unary(_, value)
        | Guest::Field(_, _, value)
        | Guest::TextField(_, _, value)
        | Guest::ArraySize(value)
        | Guest::TextLength(value)
        | Guest::TextCodepoints(value)
        | Guest::SumTest(_, _, value)
        | Guest::SumUnwrap(_, _, value)
        | Guest::Print(_, _, value)
        | Guest::ToText(_, value)
        | Guest::InterfaceCast(_, _, value)
        | Guest::Await(_, value)
        | Guest::ArrayPop(_, value) => collect_expr(value, texts, calls),
        Guest::Binary(_, left, right)
        | Guest::ArrayGet(left, right)
        | Guest::ArrayGetCopy(_, left, right)
        | Guest::ProductIndex(_, _, left, right)
        | Guest::SumUnwrapOr(_, left, right)
        | Guest::ArrayAdd(left, right, _)
        | Guest::FlatArrayAdd(_, left, right)
        | Guest::StartsWith(left, right) => {
            collect_expr(left, texts, calls);
            collect_expr(right, texts, calls);
        }
        Guest::TextFromCodepoints(_, value) => {
            texts.insert("invalid Unicode scalar".into(), ());
            collect_expr(value, texts, calls);
        }
        Guest::Choose(condition, yes, no)
        | Guest::Replace(condition, yes, no)
        | Guest::ArraySet(condition, yes, no, _)
        | Guest::FlatArraySet(_, condition, yes, no) => {
            collect_expr(condition, texts, calls);
            collect_expr(yes, texts, calls);
            collect_expr(no, texts, calls);
        }
        Guest::HttpServe(index, server, receiver, lanes) => {
            calls.push(*index);
            for value in [server, receiver, lanes] {
                collect_expr(value, texts, calls);
            }
        }
        Guest::StateGuard(body, value) | Guest::ActorInline(body, value) => {
            collect_code(body, texts, calls);
            collect_expr(value, texts, calls);
        }
        Guest::PipeOpen(source, actors, _, _) => {
            collect_expr(source, texts, calls);
            for actor in actors {
                collect_expr(actor, texts, calls);
            }
        }
        Guest::StreamSink(source, stages, _, _, _, _, _) => {
            collect_expr(source, texts, calls);
            for stage in stages {
                collect_expr(&stage.expression, texts, calls);
            }
        }
        Guest::CliStaticSelect(_, _, streams, arms) => {
            for stream in streams {
                collect_expr(stream, texts, calls);
            }
            for (_, arm) in arms {
                collect_expr(arm, texts, calls);
            }
        }
        Guest::ChannelNew(_, value) => collect_expr(value, texts, calls),
        Guest::TrapAwait(_, value) => {
            texts.insert("source callable failed".into(), ());
            collect_expr(value, texts, calls);
        }
        Guest::CliMixedSelect(streams, arms, _, _) => {
            for (_, stream) in streams {
                collect_expr(stream, texts, calls);
            }
            for (_, arm) in arms {
                collect_expr(arm, texts, calls);
            }
        }
        Guest::SuspCall(function, args) => {
            calls.push(*function);
            for value in args {
                collect_expr(value, texts, calls);
            }
        }
        Guest::TaskSpawnV3(_, _, _, _, _, _, args)
        | Guest::TaskSpawnV2(_, _, _, _, _, args)
        | Guest::TaskSpawn(_, _, _, _, args)
        | Guest::Cli(_, args)
        | Guest::Http(_, args) => {
            for arg in args {
                collect_expr(arg, texts, calls);
            }
        }
        Guest::InterfaceCall(_, targets, receiver, args) => {
            calls.extend(targets.iter().map(|(_, function)| *function));
            collect_expr(receiver, texts, calls);
            for arg in args {
                collect_expr(arg, texts, calls);
            }
        }
        Guest::Call(function, args) | Guest::CallOrdered(function, args, _) => {
            calls.push(*function);
            for arg in args {
                collect_expr(arg, texts, calls);
            }
        }
        Guest::New(_, _, args) | Guest::ArrayNew(args) | Guest::Product(_, args) => {
            for arg in args {
                collect_expr(arg, texts, calls);
            }
        }
        Guest::Sum(_, _, payload) => {
            if let Some(payload) = payload {
                collect_expr(payload, texts, calls);
            }
        }
        Guest::Int(_) | Guest::Local(_) | Guest::Process(_) => {}
    }
}
fn collect_code(code: &[Instruction], texts: &mut BTreeMap<String, ()>, calls: &mut Vec<usize>) {
    for instruction in code {
        match instruction {
            Instruction::Let(_, expr)
            | Instruction::Set(_, expr)
            | Instruction::Eval(expr)
            | Instruction::Return(Some(expr))
            | Instruction::Panic(expr)
            | Instruction::Throw(expr) => collect_expr(expr, texts, calls),
            Instruction::If(condition, yes, no) => {
                collect_expr(condition, texts, calls);
                collect_code(yes, texts, calls);
                collect_code(no, texts, calls);
            }
            Instruction::Loop(body, _) => collect_code(body, texts, calls),
            Instruction::Break | Instruction::Continue => {}
            Instruction::Try(body, _failure_slot, catch) => {
                collect_code(body, texts, calls);
                collect_code(catch, texts, calls);
            }
            Instruction::ForEach(_, _, _, array, body) => {
                collect_expr(array, texts, calls);
                collect_code(body, texts, calls);
            }
            Instruction::SetField(_, _, _, receiver, value) => {
                collect_expr(receiver, texts, calls);
                collect_expr(value, texts, calls);
            }
            Instruction::For(init, condition, step, body, _) => {
                collect_code(init, texts, calls);
                collect_expr(condition, texts, calls);
                collect_code(step, texts, calls);
                collect_code(body, texts, calls);
            }
            Instruction::Return(None) => {}
        }
    }
}
// Direct-call-only routines cannot participate in a recursive SCC. Ordinary
// functions and class methods use the native depth guard before each frame.
fn validate_calls(edges: &[Vec<usize>], functions: &[Function]) -> Result<(), String> {
    for (node, function) in functions.iter().enumerate() {
        if !function.routine {
            continue;
        }
        let mut pending = edges[node].clone();
        let mut seen = std::collections::HashSet::new();
        while let Some(child) = pending.pop() {
            if child == node {
                return Err("E_NOMINAL_RECURSIVE_ROUTINE".into());
            }
            if seen.insert(child) {
                pending.extend(edges[child].iter().copied());
            }
        }
    }
    Ok(())
}

fn emit_function(
    module: &mut ObjectModule,
    imports: &Imports<FuncId>,
    graph: &FunctionGraph<'_>,
    index: usize,
    function: &Function,
    texts: &BTreeMap<String, cranelift_module::DataId>,
) -> Result<(), String> {
    let function_id = graph.ids[index].ok_or("E_NOMINAL_MISSING_FUNCTION")?;
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(function_id)
        .signature
        .clone();
    let imports = imports.references(module, &mut ctx);
    let refs = graph
        .ids
        .iter()
        .map(|id| id.map(|id| module.declare_func_in_func(id, &mut ctx.func)))
        .collect();
    let texts = texts
        .iter()
        .map(|(text, data)| {
            (
                text.clone(),
                module.declare_data_in_func(*data, &mut ctx.func),
            )
        })
        .collect();
    let serve_callbacks = serve_refs(module, &mut ctx, graph);
    let task_callbacks = task_refs(module, &mut ctx, graph);
    let (task_v2_prepare, value_layouts, array_access) = v2_refs(module, &mut ctx, graph);
    let mut fbctx = FunctionBuilderContext::new();
    let mut builder = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = builder.create_block();
    let fail = builder.create_block();
    let exception = builder.create_block();
    builder.append_block_params_for_function_params(entry);
    builder.switch_to_block(entry);
    builder.seal_block(entry);
    let locals = (0..function.locals)
        .map(|_| builder.declare_var(I64))
        .collect::<Vec<_>>();
    let mut parameters = builder.block_params(entry).iter().copied();
    let depth = parameters.next().ok_or("E_NOMINAL_NATIVE_DEPTH")?;
    let array_context = if imports.arrays.is_some() {
        parameters.next()
    } else {
        None
    };
    let parameters = parameters.collect::<Vec<_>>();
    let bounded =
        builder
            .ins()
            .icmp_imm_s(IntCC::UnsignedLessThanOrEqual, depth, MAX_NATIVE_CALL_DEPTH);
    guard(&mut builder, bounded, fail);
    for (position, value) in parameters.into_iter().enumerate() {
        builder.def_var(locals[position], value);
    }
    let mut lower = Lower {
        builder: &mut builder,
        imports,
        functions: refs,
        prepared_outputs: graph.prepared.to_vec(),
        serve_callbacks,
        task_callbacks,
        task_v2_prepare,
        value_layouts,
        array_access,
        texts,
        locals: LocalStorage::Ssa(locals),
        array_context,
        actor_heap: None,
        depth,
        breaks: Vec::new(),
        continues: Vec::new(),
        fail,
        exception,
    };
    if graph.prepared[index].is_some() {
        let split = function.body.len() - 2;
        if lower.statements(&function.body[..split])? {
            return Err("E_HTTP_STDIO_PREPARE_EARLY_RETURN".into());
        }
        let Instruction::Eval(Guest::Print(_, _, value)) = &function.body[split] else {
            return Err("E_HTTP_STDIO_PREPARE".into());
        };
        let prepared = lower.expression(value)?;
        let success = lower.builder.ins().iconst(I32, 0);
        lower.builder.ins().return_(&[prepared, success]);
    } else if !lower.statements(&function.body)? {
        return Err("E_NOMINAL_MISSING_NATIVE_RETURN".into());
    }
    builder.switch_to_block(fail);
    builder.seal_block(fail);
    let zero = constant(&mut builder, 0);
    let failure = builder.ins().iconst(I32, 1);
    builder.ins().return_(&[zero, failure]);
    builder.switch_to_block(exception);
    builder.seal_block(exception);
    let zero = constant(&mut builder, 0);
    let thrown = builder.ins().iconst(I32, 2);
    builder.ins().return_(&[zero, thrown]);
    builder.finalize(module.target_config());
    module
        .define_function(function_id, &mut ctx)
        .map_err(|e| e.to_string())
}

fn retire_arrays_to(
    builder: &mut FunctionBuilder<'_>,
    arrays: &ArrayImports<FuncRef>,
    context: Value,
    array_mark: Value,
    region_mark: Value,
) {
    let header = builder.create_block();
    let drop_block = builder.create_block();
    let regions = builder.create_block();
    builder.ins().jump(header, &[]);
    builder.switch_to_block(header);
    let count = builder
        .ins()
        .load(I64, MemFlagsData::new(), context, ARRAY_COUNT);
    let pending = builder
        .ins()
        .icmp(IntCC::UnsignedGreaterThan, count, array_mark);
    builder.ins().brif(pending, drop_block, &[], regions, &[]);
    builder.switch_to_block(drop_block);
    builder.seal_block(drop_block);
    let next = builder.ins().iadd_imm_s(count, -1);
    let address = indexed_address(builder, context, ARRAY_TOKENS, next);
    let token = builder.ins().load(I64, MemFlagsData::new(), address, 0);
    let address = region_address(builder, context, next);
    let region = builder.ins().load(I64, MemFlagsData::new(), address, 0);
    let actual_drop = builder.create_block();
    let update = builder.create_block();
    builder.ins().brif(token, actual_drop, &[], update, &[]);
    builder.switch_to_block(actual_drop);
    builder.seal_block(actual_drop);
    builder.ins().call(arrays.drop, &[region, token]);
    builder.ins().jump(update, &[]);
    builder.switch_to_block(update);
    builder.seal_block(update);
    builder
        .ins()
        .store(MemFlagsData::new(), next, context, ARRAY_COUNT);
    builder.ins().jump(header, &[]);
    builder.seal_block(header);
    // Free every opened native region, including an empty last region
    // whose subsequent array allocation failed.
    let close = builder.create_block();
    let end = builder.create_block();
    builder.switch_to_block(regions);
    let opened = builder
        .ins()
        .load(I64, MemFlagsData::new(), context, REGION_COUNT);
    let pending = builder
        .ins()
        .icmp(IntCC::UnsignedGreaterThan, opened, region_mark);
    builder.ins().brif(pending, close, &[], end, &[]);
    builder.switch_to_block(close);
    builder.seal_block(close);
    let next = builder.ins().iadd_imm_s(opened, -1);
    let address = indexed_address(builder, context, ARRAY_REGIONS, next);
    let region = builder.ins().load(I64, MemFlagsData::new(), address, 0);
    builder.ins().call(arrays.end, &[region]);
    builder
        .ins()
        .store(MemFlagsData::new(), next, context, REGION_COUNT);
    builder.ins().jump(regions, &[]);
    builder.seal_block(regions);
    builder.switch_to_block(end);
    builder.seal_block(end);
}

fn close_arrays(builder: &mut FunctionBuilder<'_>, arrays: &ArrayImports<FuncRef>, context: Value) {
    let zero = constant(builder, 0);
    retire_arrays_to(builder, arrays, context, zero, zero);
}
#[cfg(test)]
thread_local! {
    /// Lets a test start an invocation as if earlier requests had run.
    static FIRST_ARRAY_GENERATION: std::cell::Cell<i64> = const { std::cell::Cell::new(1) };
}
#[cfg(test)]
fn first_array_generation() -> i64 {
    FIRST_ARRAY_GENERATION.get()
}
#[cfg(not(test))]
fn first_array_generation() -> i64 {
    1
}
fn init_array_context(builder: &mut FunctionBuilder<'_>, context: Value) {
    let zero = constant(builder, 0);
    let first = constant(builder, first_array_generation());
    for offset in [
        ARRAY_COUNT,
        REGION_COUNT,
        ARRAY_MARK_COUNT,
        ARRAY_MARK_REGIONS,
        ARRAY_SCRATCH_ACTIVE,
        ARRAY_CLI_ROOT,
        ARRAY_CLI_SCRATCH,
        ARRAY_ACTOR_STATE,
    ] {
        builder
            .ins()
            .store(MemFlagsData::new(), zero, context, offset);
    }
    builder
        .ins()
        .store(MemFlagsData::new(), first, context, ARRAY_GENERATION);
}

fn emit_wrapper(
    module: &mut ObjectModule,
    imports: &Imports<FuncId>,
    entry_id: FuncId,
) -> Result<(), String> {
    let wrapper = declare(
        module,
        "oreslang_nominal_entry_v1",
        Linkage::Export,
        1,
        &[I32],
    )?;
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(wrapper)
        .signature
        .clone();
    let refs = imports.references(module, &mut ctx);
    let guest = module.declare_func_in_func(entry_id, &mut ctx.func);
    let mut fbctx = FunctionBuilderContext::new();
    let mut builder = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = builder.create_block();
    let fail = builder.create_block();
    let record_fail = builder.create_block();
    builder.append_block_params_for_function_params(entry);
    builder.switch_to_block(entry);
    builder.seal_block(entry);
    let out = builder.block_params(entry)[0];
    one_guard(&mut builder, out, fail);
    let begin = call(&mut builder, refs.begin, &[]);
    zero_guard(&mut builder, begin, fail);
    if let Some(text) = &refs.text {
        let console = constant(&mut builder, 0);
        let status = call(&mut builder, text.begin, &[console]);
        zero_guard(&mut builder, status, record_fail);
    }
    let array_context = if refs.arrays.is_some() {
        let slot = builder.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            ARRAY_CONTEXT_BYTES as u32,
            3,
        ));
        let context = builder.ins().stack_addr(I64, slot, 0);
        init_array_context(&mut builder, context);
        Some(context)
    } else {
        None
    };
    let depth = constant(&mut builder, 0);
    let mut args = vec![depth];
    args.extend(array_context);
    let invocation = builder.ins().call(guest, &args);
    let value = builder.inst_results(invocation)[0];
    let guest_status = builder.inst_results(invocation)[1];
    if let (Some(arrays), Some(context)) = (&refs.arrays, array_context) {
        close_arrays(&mut builder, arrays, context);
    }
    let text_status = if let Some(ref text) = refs.text {
        call(&mut builder, text.end, &[])
    } else {
        constant(&mut builder, 0)
    };
    let record_status = call(&mut builder, refs.end, &[]);
    zero_guard(&mut builder, guest_status, fail);
    zero_guard(&mut builder, text_status, fail);
    zero_guard(&mut builder, record_status, fail);
    builder.ins().store(MemFlagsData::new(), value, out, 0);
    let success = builder.ins().iconst(I32, 0);
    builder.ins().return_(&[success]);
    builder.switch_to_block(record_fail);
    builder.seal_block(record_fail);
    call(&mut builder, refs.end, &[]);
    builder.ins().jump(fail, &[]);
    builder.switch_to_block(fail);
    builder.seal_block(fail);
    let failure = builder.ins().iconst(I32, 1);
    builder.ins().return_(&[failure]);
    builder.finalize(module.target_config());
    module
        .define_function(wrapper, &mut ctx)
        .map_err(|e| e.to_string())
}

fn direct_output(code: &[Instruction]) -> bool {
    code.iter().any(|instruction| match instruction {
        Instruction::Eval(Guest::Print(..)) => true,
        Instruction::If(_, yes, no) | Instruction::Try(yes, _, no) => {
            direct_output(yes) || direct_output(no)
        }
        Instruction::For(init, _, step, body, _) => {
            direct_output(init) || direct_output(step) || direct_output(body)
        }
        Instruction::ForEach(_, _, _, _, body) | Instruction::Loop(body, _) => direct_output(body),
        _ => false,
    })
}

fn object_module() -> Result<ObjectModule, String> {
    let mut flags = settings::builder();
    flags.set("is_pic", "true").map_err(|e| e.to_string())?;
    let isa = cranelift_native::builder()
        .map_err(|e| e.to_string())?
        .finish(settings::Flags::new(flags))
        .map_err(|e| e.to_string())?;
    Ok(ObjectModule::new(
        ObjectBuilder::new(isa, "atto_nominal_v1", default_libcall_names())
            .map_err(|e| e.to_string())?,
    ))
}

pub(crate) fn emit(program: &Program) -> Result<Vec<u8>, String> {
    let mut module = object_module()?;
    if module.target_config().pointer_type() != I64 {
        return Err("E_NOMINAL_TARGET: 64-bit hosted target required".into());
    }
    let mut literals = BTreeMap::new();
    for actor in &program.actors {
        for field in &actor.fields {
            collect_expr(&field.initial, &mut literals, &mut Vec::new());
        }
    }
    let mut edges = Vec::new();
    for function in &program.functions {
        let mut graph = Vec::new();
        collect_code(&function.body, &mut literals, &mut graph);
        edges.push(graph);
    }
    validate_calls(&edges, &program.functions)?;
    let mut reachable = vec![false; program.functions.len()];
    let mut pending = vec![program.entry];
    for task in &program.tasks {
        let mut called = Vec::new();
        collect_code(&task.function.body, &mut literals, &mut called);
        pending.extend(called);
    }
    while let Some(index) = pending.pop() {
        if !reachable[index] {
            reachable[index] = true;
            pending.extend(edges[index].iter().copied());
        }
    }
    let hosted = program.root_suspends
        || program.uses_cli
        || (program.uses_http
            && (!http_program::operations(program, &reachable).is_empty()
                || program
                    .serve_callbacks
                    .iter()
                    .any(|index| reachable[*index])));
    if hosted && !program.uses_cli && program.actors.is_empty() {
        return Err("E_HTTP_SOURCE_GRAPH: native HTTP actor descriptors required".into());
    }
    if hosted {
        for actor in &program.actors {
            pending.push(actor.function);
            pending.extend(actor.init);
            pending.extend(actor.retire);
        }
        while let Some(index) = pending.pop() {
            if !reachable[index] {
                reachable[index] = true;
                pending.extend(edges[index].iter().copied());
            }
        }
    }
    let prepared_outputs = program
        .functions
        .iter()
        .enumerate()
        .map(|(index, function)| {
            if hosted && reachable[index] && index != program.entry && function.actor.is_none() {
                tail_output(function)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    let mut output_effects = program
        .functions
        .iter()
        .map(|function| direct_output(&function.body))
        .collect::<Vec<_>>();
    loop {
        let mut changed = false;
        for (index, targets) in edges.iter().enumerate() {
            if !output_effects[index]
                && targets.iter().any(|target| {
                    output_effects[*target] && !program.serve_callbacks.contains(target)
                })
            {
                output_effects[index] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let inline_outputs = program
        .functions
        .iter()
        .enumerate()
        .filter_map(|(index, function)| {
            (hosted
                && reachable[index]
                && index != program.entry
                && function.actor.is_none()
                && !program.serve_callbacks.contains(&index)
                && output_effects[index]
                && prepared_outputs[index].is_none())
            .then_some(index)
        })
        .collect::<BTreeSet<_>>();
    if program.uses_stdout {
        literals.insert("\n".into(), ());
    }
    if program.uses_cli && program.uses_http {
        return Err("E_CLI_HTTP_CAPABILITY_PROFILE".into());
    }
    let operations =
        (hosted && !program.uses_cli).then(|| http_program::operations(program, &reachable));
    let imports = Imports::declare(&mut module, program, operations.as_ref())?;
    let mut texts = BTreeMap::new();
    for (index, (text, ())) in literals.into_iter().enumerate() {
        let id = module
            .declare_data(
                &format!("atto_nominal_text_{index}"),
                Linkage::Local,
                false,
                false,
            )
            .map_err(|e| e.to_string())?;
        let mut data = DataDescription::new();
        let mut bytes = text.as_bytes().to_vec();
        if bytes.is_empty() {
            bytes.push(0);
        }
        data.define(bytes.into_boxed_slice());
        module.define_data(id, &data).map_err(|e| e.to_string())?;
        texts.insert(text, id);
    }
    let mut ids = Vec::new();
    for (index, function) in program.functions.iter().enumerate() {
        if !reachable[index]
            || inline_outputs.contains(&index)
            || (program.uses_cli && function.suspends)
            || (hosted
                && (index == program.entry
                    || function.actor.is_some_and(|id| {
                        program.actors[id].generic.is_none() && program.actors[id].pipe.is_none()
                    })
                    || program.serve_callbacks.contains(&index)))
        {
            ids.push(None);
            continue;
        }
        if function.suspends {
            return Err("E_HTTP_SUSPENDING_HELPER_CONTINUATION_UNIMPLEMENTED".into());
        }
        ids.push(Some(declare(
            &mut module,
            &format!("atto_nominal_function_{index}"),
            Linkage::Local,
            1 + function.parameters + usize::from(program.uses_arrays),
            &[I64, I32],
        )?));
    }
    let mut serve_callbacks = BTreeMap::new();
    for index in &program.serve_callbacks {
        let step = declare(
            &mut module,
            &format!("atto_http_serve_step_{index}"),
            Linkage::Local,
            4,
            &[I64],
        )?;
        let retire = declare(
            &mut module,
            &format!("atto_http_serve_retire_{index}"),
            Linkage::Local,
            1,
            &[],
        )?;
        serve_callbacks.insert(*index, (step, retire));
    }
    let mut task_ids = BTreeMap::new();
    for index in 0..program.tasks.len() {
        let init = declare(
            &mut module,
            &format!("atto_task_init_{index}"),
            Linkage::Local,
            2,
            &[I64],
        )?;
        let resume = declare(
            &mut module,
            &format!("atto_task_resume_{index}"),
            Linkage::Local,
            3,
            &[I64],
        )?;
        let retire = declare(
            &mut module,
            &format!("atto_task_retire_{index}"),
            Linkage::Local,
            1,
            &[],
        )?;
        task_ids.insert(index, (init, resume, retire));
    }
    let mut task_v2_prepare = BTreeMap::new();
    for (index, task) in program.tasks.iter().enumerate() {
        if task.layout.is_some() {
            task_v2_prepare.insert(
                index,
                declare(
                    &mut module,
                    &format!("atto_task_prepare_{index}"),
                    Linkage::Local,
                    2,
                    &[I32],
                )?,
            );
        }
    }
    let layouts = actor_v2::declare_layouts(&mut module, program)?;
    let array_access = if imports.v2.is_some() {
        let access = AccessIds::declare(&mut module)?;
        access.emit(&mut module, &imports)?;
        Some(access)
    } else {
        None
    };
    let graph = FunctionGraph {
        ids: &ids,
        prepared: &prepared_outputs,
        serve: &serve_callbacks,
        inline: &inline_outputs,
        tasks: &task_ids,
        task_v2_prepare: &task_v2_prepare,
        layouts: &layouts,
        array_access,
    };
    for (index, function) in program.functions.iter().enumerate() {
        if ids[index].is_some() {
            emit_function(&mut module, &imports, &graph, index, function, &texts)
                .map_err(|error| format!("{error} in native callable {index}"))?;
        }
    }
    if hosted {
        http_program::emit_entries(&mut module, &imports, &graph, program, &texts)?;
    } else {
        emit_wrapper(
            &mut module,
            &imports,
            ids[program.entry].ok_or("E_NOMINAL_ENTRY")?,
        )?;
    }
    module.finish().emit().map_err(|e| e.to_string())
}
