//! Independent native code generation for the synchronous nominal graph.
//! Checked record/String ABI operations are shared with native runtimes; the
//! application control flow, typed calls and constructor values are CLIF.
use crate::nominal_frontend::{
    Binary, DoubleOp, FlatShape, Function, HttpOp, Instruction, LoopScratch, ProcessOp, Program,
    Ty, Unary, Value as Guest, loop_can_exit,
};
use array_lifetime::{KeptObject, RoundFrees};
use cranelift_codegen::ir::{
    AbiParam, AliasRegionData, Block, BlockArg, FuncRef, InstBuilder, MemFlagsData, StackSlotData,
    StackSlotKind, Value,
    condcodes::{FloatCC, IntCC},
    types,
};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{DataDescription, FuncId, Linkage, Module, default_libcall_names};
use cranelift_object::ObjectBuilder;
use std::collections::{BTreeMap, BTreeSet};
#[cfg(test)]
#[path = "nominal_array_generation_test.rs"]
mod array_generation_test;
#[path = "nominal_array_lifetime.rs"]
mod array_lifetime;
#[cfg(test)]
#[path = "nominal_array_table_test.rs"]
mod array_table_test;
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
use nio::{DurableCallImports, EnvImports, FileImports, NioImports};
#[path = "nominal_actor_native.rs"]
mod generic_actor;
#[path = "nominal_thread_native.rs"]
mod thread;
use generic_actor::{GenericActorImports, TaskImports};
#[path = "nominal_actor_v2_native.rs"]
mod actor_v2;
use crate::nominal_frontend::{ActorValueLayout, Readable, Says};
#[path = "nominal_control_native.rs"]
mod control;
use control::{Control, Reason};
#[path = "nominal_actor_code.rs"]
mod actor_code;
#[cfg(test)]
#[path = "nominal_actor_code_test.rs"]
mod actor_code_test;
#[path = "nominal_mail_native.rs"]
mod mail;
#[path = "nominal_mail_schema_native.rs"]
mod mail_schema;
#[path = "nominal_module.rs"]
mod object;
#[path = "nominal_probes.rs"]
mod probes;
use actor_v2::{
    AccessIds, ChannelProbeImports, ChannelStartImports, LayoutData, PipeImports, V2Imports,
};
use mail::MailImports;
use object::ObjectModule;
#[allow(unused_imports)] // used by the CLI, not the library build
pub(crate) use probes::{MAX_FIELDS, ProbeRow, ProbeTable};

const I64: cranelift_codegen::ir::Type = types::I64;
const F64: cranelift_codegen::ir::Type = types::F64;
const I32: cranelift_codegen::ir::Type = types::I32;
// Each shared ABI region admits 64 live array owners. The invocation
// owns a bounded table of regions and nonrecycled logical array indices.
const ARRAYS_PER_REGION: i64 = 1 << ARRAY_REGION_BITS;
const ARRAY_REGION_BITS: i64 = 6;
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
const ARRAY_CLI_ROOT: i32 = 48;
const ARRAY_CLI_SCRATCH: i32 = ARRAY_CLI_ROOT + 8;
const ARRAY_ACTOR_STATE: i32 = ARRAY_CLI_SCRATCH + 8;
/// The generation of the first array made in the open scratch turn.
const ARRAY_SCRATCH_GENERATION: i32 = ARRAY_ACTOR_STATE + 8;
/// The slots below the count that are free again: the last one plus one, and each
/// has the next in place of its generation. Zero is none. In the table of an
/// actor's state the runtime gives out the slots, so there it stays negative.
const ARRAY_FREED: i32 = ARRAY_SCRATCH_GENERATION + 8;
/// The same list as it was before the open scratch turn.
const ARRAY_MARK_FREED: i32 = ARRAY_FREED + 8;
/// How many arrays the tables behind this header have room for. A frame that can
/// never hold an array has the header only.
const ARRAY_LIMIT: i32 = ARRAY_MARK_FREED + 8;
const ARRAY_HEADER_BYTES: i32 = ARRAY_LIMIT + 8;
const ARRAY_REGIONS: i32 = ARRAY_HEADER_BYTES;
const ARRAY_TOKENS: i32 = ARRAY_REGIONS + ROOT_REGION_LIMIT as i32 * 8;
const ARRAY_GENERATIONS: i32 = ARRAY_TOKENS + ROOT_ARRAY_LIMIT as i32 * 8;
const ARRAY_CONTEXT_BYTES: i32 = ARRAY_GENERATIONS + ROOT_ARRAY_LIMIT as i32 * 8;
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
    contains: T,
    scalar_length: T,
    replace: T,
    view: T,
    rounds: Option<RoundImports<T>>,
}
/// Takes a mark before a loop, and frees back to it after each round.
#[derive(Clone, Copy)]
struct RoundImports<T> {
    mark: T,
    release: T,
}
/// Offsets in the runtime's `AttoIntArrayView`.
const VIEW_ELEMENTS: i32 = 0;
const VIEW_LENGTH: i32 = 16;
/// Memory that generated code reaches in one way only, so that a write there
/// changes nothing else it has loaded. An access without a region is taken to
/// touch neither: use these for every access to an element or a view.
#[derive(Clone, Copy)]
enum Apart {
    Elements = 1,
    Views = 2,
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
    view: Option<T>,
    decode_codepoints: Option<T>,
    split: Option<T>,
    encode_codepoints: Option<T>,
    drop: T,
    end: T,
}
struct PrintImports<T> {
    view: T,
    from_int: T,
    from_bool: T,
    writev: T,
}
struct ProcessImports<T> {
    unique_id: T,
    monotonic_ns: T,
    unix_ms: T,
}
struct Imports<T> {
    begin: T,
    end: T,
    /// The lowest stack address that guest code may reach on this thread.
    stack_limit: T,
    rounds: Option<RoundImports<T>>,
    new: T,
    new_mutable: T,
    check: T,
    check_shape: T,
    /// Checks a record and reads one field of it in a single call.
    read: T,
    /// The schema of a live record, for a call with several implementations.
    schema: Option<T>,
    get: T,
    set: T,
    text: Option<TextImports<T>>,
    arrays: Option<ArrayImports<T>>,
    stdout: Option<PrintImports<T>>,
    /// The text of a `double`, when the program makes one.
    from_double: Option<T>,
    process: Option<ProcessImports<T>>,
    http: Option<HttpImports<T>>,
    cli: Option<CliImports<T>>,
    generic_actor: Option<GenericActorImports<T>>,
    task: Option<TaskImports<T>>,
    v2: Option<V2Imports<T>>,
    /// Only for a program with a function that returns a task.
    hand_over: Option<T>,
    /// Only for a program with a task that is given a value which is not a scalar.
    hand_channel: Option<T>,
    keep: Option<T>,
    pipe: Option<PipeImports<T>>,
    channel_probe: Option<ChannelProbeImports<T>>,
    channel_start: Option<ChannelStartImports<T>>,
    /// `watch`, `state`, `end_cancelled` and `is_closed` of a channel.
    futures: Option<[T; 4]>,
    nio: Option<NioImports<T>>,
    files: Option<FileImports<T>>,
    durable_calls: Option<DurableCallImports<T>>,
    env: Option<EnvImports<T>>,
    mail: Option<MailImports<T>>,
    /// Only in an object with line breakpoints.
    probes: Option<probes::Hooks<T>>,
}
impl Imports<FuncId> {
    fn declare(
        module: &mut ObjectModule,
        program: &Program,
        http_ops: Option<&BTreeSet<HttpOp>>,
        rounds: u8,
    ) -> Result<Self, String> {
        let Program {
            uses_text,
            uses_arrays,
            uses_stdout,
            uses_process,
            uses_pop,
            uses_codepoints,
            uses_split,
            uses_dispatch,
            uses_array_set,
            uses_array_view,
            uses_double_text,
            uses_cli,
            ..
        } = *program;
        let http = http_ops
            .map(|used| HttpImports::declare(module, used, program))
            .transpose()?;
        let stdout_write = if uses_stdout {
            let mut signature = module.make_signature();
            signature
                .params
                .extend([I32, I64, I32].into_iter().map(AbiParam::new));
            signature.returns.push(AbiParam::new(I64));
            Some(
                module
                    .declare_function("writev", Linkage::Import, &signature)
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
            .any(|actor| actor.generic.is_some() || actor.pipe.is_some() || actor.mail.is_some())
            .then(|| GenericActorImports::declare(module))
            .transpose()?;
        let v2 = (program
            .actors
            .iter()
            .any(|a| a.pipe.is_some() || a.generic.as_ref().is_some_and(|g| g.v2))
            || program.tasks.iter().any(|t| t.layout.is_some())
            || (uses_arrays && !program.tasks.is_empty())
            || !program.channels.is_empty()
            || !program.threads.is_empty())
        .then(|| V2Imports::declare(module))
        .transpose()?;
        let hand_over = program
            .functions
            .iter()
            .any(|f| f.suspends && f.spawns_tasks && f.gives_task)
            .then(|| {
                declare(
                    module,
                    "ores_source_cli_task_hand_over",
                    Linkage::Import,
                    1,
                    &[I32],
                )
            })
            .transpose()?;
        let hand_channel = program
            .tasks
            .iter()
            .any(|task| task.handed != 0)
            .then(|| {
                declare(
                    module,
                    "atto_source_channel_hand_over_v1",
                    Linkage::Import,
                    2,
                    &[I32],
                )
            })
            .transpose()?;
        let keep = program
            .keeps_tasks
            .then(|| {
                declare(
                    module,
                    "ores_source_cli_task_keep",
                    Linkage::Import,
                    1,
                    &[I32],
                )
            })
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
        let futures = program
            .uses_futures
            .then(|| {
                let mut import =
                    |name, count| declare(module, name, Linkage::Import, count, &[I32]);
                Ok::<_, String>([
                    import("atto_source_future_watch_v1", 3)?,
                    import("atto_source_future_state_v1", 2)?,
                    import("atto_source_task_end_cancelled_v1", 0)?,
                    import("atto_source_channel_is_closed_v1", 2)?,
                ])
            })
            .transpose()?;
        let channel_start = program
            .starts_channels
            .then(|| ChannelStartImports::declare(module))
            .transpose()?;
        let nio = program
            .uses_nio
            .then(|| NioImports::declare(module))
            .transpose()?;
        let files = program
            .uses_files
            .then(|| FileImports::declare(module))
            .transpose()?;
        let durable_calls = program
            .uses_durable_calls
            .then(|| DurableCallImports::declare(module))
            .transpose()?;
        let env = program
            .uses_env
            .then(|| EnvImports::declare(module))
            .transpose()?;
        let mail = (!program.mail_actors.is_empty())
            .then(|| MailImports::declare(module, program))
            .transpose()?;
        let task = (!program.tasks.is_empty() || program.starts_channels || program.uses_futures)
            .then(|| TaskImports::declare(module))
            .transpose()?;
        let read = declare(module, "ores_record_read", Linkage::Import, 4, &[I64, I64])?;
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
                contains: import("ores_string_contains_literal", 2, I64)?,
                scalar_length: import("ores_string_scalar_length", 1, I64)?,
                replace: import("ores_string_replace_literal", 3, I64)?,
                view: import("ores_string_region_view", 3, I32)?,
                rounds: if rounds & array_lifetime::TEXT != 0 {
                    Some(RoundImports {
                        mark: import("ores_string_region_mark", 0, I64)?,
                        release: import("ores_string_region_release", 3, I32)?,
                    })
                } else {
                    None
                },
            })
        } else {
            None
        };
        let stdout = if let Some(writev) = stdout_write {
            Some(PrintImports {
                writev,
                view: import("ores_string_region_view", 3, I32)?,
                from_int: import("ores_string_from_i64", 1, I64)?,
                from_bool: import("ores_string_from_bool", 1, I64)?,
            })
        } else {
            None
        };
        let from_double = uses_double_text
            .then(|| import("atto_string_from_double", 1, I64))
            .transpose()?;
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
                view: uses_array_view
                    .then(|| import("atto_int_array_view", 2, I64))
                    .transpose()?,
                decode_codepoints: if uses_codepoints {
                    Some(import("ores_string_region_decode_codepoints", 3, I32)?)
                } else {
                    None
                },
                split: if uses_split {
                    Some(import("ores_string_split_literal", 4, I32)?)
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
            from_double,
            begin: import("ores_record_region_begin", 0, I64)?,
            end: import("ores_record_region_end", 0, I64)?,
            stack_limit: import("atto_native_stack_limit_v1", 0, I64)?,
            rounds: if rounds & array_lifetime::RECORDS != 0 {
                Some(RoundImports {
                    mark: import("ores_record_region_mark", 0, I64)?,
                    release: import("ores_record_region_release", 1, I32)?,
                })
            } else {
                None
            },
            new: import("ores_record_new", 3, I64)?,
            new_mutable: import("ores_record_new_mutable", 4, I64)?,
            check: import("ores_record_check", 2, I64)?,
            check_shape: import("ores_record_check_shape", 3, I64)?,
            read,
            schema: uses_dispatch
                .then(|| import("ores_record_schema", 1, I64))
                .transpose()?,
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
            hand_over,
            hand_channel,
            keep,
            pipe,
            channel_probe,
            channel_start,
            futures,
            nio,
            files,
            durable_calls,
            env,
            probes: None,
            mail,
        })
    }
    fn references(
        &self,
        module: &mut ObjectModule,
        ctx: &mut cranelift_codegen::Context,
    ) -> Imports<FuncRef> {
        let http = self.http.as_ref().map(|http| http.references(module, ctx));
        let cli = self.cli.as_ref().map(|cli| cli.references(module, ctx));
        let keep = self
            .keep
            .map(|function| module.declare_func_in_func(function, &mut ctx.func));
        let generic_actor = self
            .generic_actor
            .as_ref()
            .map(|actor| actor.references(module, ctx));
        let task = self.task.as_ref().map(|task| task.references(module, ctx));
        let v2 = self.v2.as_ref().map(|v2| v2.references(module, ctx));
        let hand_over = self
            .hand_over
            .map(|function| module.declare_func_in_func(function, &mut ctx.func));
        let hand_channel = self
            .hand_channel
            .map(|function| module.declare_func_in_func(function, &mut ctx.func));
        let pipe = self.pipe.as_ref().map(|pipe| pipe.references(module, ctx));
        let channel_probe = self
            .channel_probe
            .map(|probe| probe.references(module, ctx));
        let nio = self.nio.as_ref().map(|nio| nio.references(module, ctx));
        let files = self
            .files
            .as_ref()
            .map(|files| files.references(module, ctx));
        let durable_calls = self
            .durable_calls
            .as_ref()
            .map(|calls| calls.references(module, ctx));
        let futures = self
            .futures
            .map(|all| all.map(|id| module.declare_func_in_func(id, &mut ctx.func)));
        let channel_start = self
            .channel_start
            .map(|start| start.references(module, ctx));
        let env = self.env.as_ref().map(|env| env.references(module, ctx));
        let mail = self.mail.map(|mail| mail.references(module, ctx));
        let probes = self.probes.map(|probes| probes.references(module, ctx));
        let mut reference = |id| module.declare_func_in_func(id, &mut ctx.func);
        Imports {
            http,
            cli,
            generic_actor,
            task,
            v2,
            hand_over,
            hand_channel,
            keep,
            pipe,
            channel_probe,
            channel_start,
            futures,
            nio,
            files,
            durable_calls,
            env,
            probes,
            mail,
            begin: reference(self.begin),
            end: reference(self.end),
            stack_limit: reference(self.stack_limit),
            rounds: self.rounds.map(|rounds| RoundImports {
                mark: reference(rounds.mark),
                release: reference(rounds.release),
            }),
            new: reference(self.new),
            new_mutable: reference(self.new_mutable),
            check: reference(self.check),
            check_shape: reference(self.check_shape),
            read: reference(self.read),
            schema: self.schema.map(&mut reference),
            get: reference(self.get),
            set: reference(self.set),
            from_double: self.from_double.map(&mut reference),
            process: self.process.as_ref().map(|process| ProcessImports {
                unique_id: reference(process.unique_id),
                monotonic_ns: reference(process.monotonic_ns),
                unix_ms: reference(process.unix_ms),
            }),
            stdout: self.stdout.as_ref().map(|stdout| PrintImports {
                view: reference(stdout.view),
                from_int: reference(stdout.from_int),
                from_bool: reference(stdout.from_bool),
                writev: reference(stdout.writev),
            }),
            arrays: self.arrays.as_ref().map(|arrays| ArrayImports {
                begin: reference(arrays.begin),
                new: reference(arrays.new),
                add: reference(arrays.add),
                size: reference(arrays.size),
                get: reference(arrays.get),
                pop: arrays.pop.map(&mut reference),
                set: arrays.set.map(&mut reference),
                view: arrays.view.map(&mut reference),
                decode_codepoints: arrays.decode_codepoints.map(&mut reference),
                split: arrays.split.map(&mut reference),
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
                contains: reference(text.contains),
                scalar_length: reference(text.scalar_length),
                replace: reference(text.replace),
                view: reference(text.view),
                rounds: text.rounds.map(|rounds| RoundImports {
                    mark: reference(rounds.mark),
                    release: reference(rounds.release),
                }),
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
    newline: bool,
}

/// The print that a body ends with, if only its return comes after it.
fn last_print(body: &[Instruction]) -> Option<usize> {
    let [before @ .., Instruction::Return(None)] = body else {
        return None;
    };
    // A written return has a counter.
    let print = before
        .iter()
        .rposition(|instruction| !matches!(instruction, Instruction::Cover(..)))?;
    matches!(before[print], Instruction::Eval(Guest::Print(..))).then_some(print)
}
fn tail_output(function: &Function) -> Option<PreparedOutput> {
    let print = last_print(&function.body)?;
    if function.result != Ty::Void || direct_output(&function.body[..print]) {
        return None;
    }
    match &function.body[print] {
        Instruction::Eval(Guest::Print(ty, stderr, newline, _)) => Some(PreparedOutput {
            ty: *ty,
            stderr: *stderr,
            newline: *newline,
        }),
        _ => None,
    }
}

/// The functions that this one can call, directly or through others.
fn reached_functions(edges: &[Vec<usize>], function: &Function) -> BTreeSet<usize> {
    let mut called = Vec::new();
    collect_code(&function.body, &mut BTreeMap::new(), &mut called);
    let mut reached = BTreeSet::new();
    while let Some(index) = called.pop() {
        if reached.insert(index) {
            called.extend(&edges[index]);
        }
    }
    reached
}

struct FunctionGraph<'a> {
    program: &'a Program,
    /// The functions that each function calls itself.
    edges: &'a [Vec<usize>],
    lifetimes: &'a array_lifetime::ArrayLifetimes,
    handles: &'a array_lifetime::ArrayLifetimes,
    ids: &'a [Option<FuncId>],
    prepared: &'a [Option<PreparedOutput>],
    serve: &'a BTreeMap<usize, (FuncId, FuncId)>,
    inline: &'a BTreeSet<usize>,
    /// Functions that can call themselves, directly or through others.
    recursive: &'a BTreeSet<usize>,
    tasks: &'a BTreeMap<usize, (FuncId, FuncId, FuncId)>,
    task_v2_prepare: &'a BTreeMap<usize, (FuncId, u64)>,
    layouts: &'a BTreeMap<ActorValueLayout, LayoutData>,
    threads: &'a [cranelift_module::DataId],
    array_access: Option<AccessIds<FuncId>>,
    counters: Counters<'a, cranelift_module::DataId>,
}
impl<'a> FunctionGraph<'a> {
    fn reached(&self, function: &Function) -> BTreeSet<usize> {
        reached_functions(self.edges, function)
    }
    /// The site counters for the body of an actor hook, a task or the root.
    fn counters(
        &self,
        module: &mut ObjectModule,
        ctx: &mut cranelift_codegen::Context,
    ) -> Counters<'a, cranelift_codegen::ir::GlobalValue> {
        match self.counters {
            Counters::Skipped => Counters::Skipped,
            Counters::Sites(list, rows, says) => {
                let list = module.declare_data_in_func(list, &mut ctx.func);
                Counters::Sites(list, rows, says)
            }
            Counters::At(data, order) => {
                Counters::At(module.declare_data_in_func(data, &mut ctx.func), order)
            }
            Counters::Calls(data, rows) => {
                Counters::Calls(module.declare_data_in_func(data, &mut ctx.func), rows)
            }
            Counters::Probes(places, rows) => Counters::Probes(
                places.map(|data| module.declare_data_in_func(data, &mut ctx.func)),
                rows,
            ),
            Counters::Refused => Counters::Refused,
        }
    }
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
/// The data one function refers to: value layouts, thread descriptors, and the
/// layout of each answer, by general actor and message.
#[derive(Default)]
struct ValueLayouts {
    layouts: BTreeMap<ActorValueLayout, cranelift_codegen::ir::GlobalValue>,
    threads: Vec<cranelift_codegen::ir::GlobalValue>,
    answers: Vec<Vec<cranelift_codegen::ir::GlobalValue>>,
}
type V2References = (
    BTreeMap<usize, (FuncRef, u64)>,
    ValueLayouts,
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
        .map(|(id, (f, handed))| {
            (
                *id,
                (module.declare_func_in_func(*f, &mut ctx.func), *handed),
            )
        })
        .collect();
    let layouts: BTreeMap<_, _> = graph
        .layouts
        .iter()
        .map(|(layout, data)| {
            (
                layout.clone(),
                module.declare_data_in_func(data.layout, &mut ctx.func),
            )
        })
        .collect();
    let answers = (graph.program.mail_actors.iter())
        .map(|actor| actor.answers.iter().map(|answer| layouts[answer]).collect())
        .collect();
    let access = graph.array_access.map(|ids| ids.references(module, ctx));
    let threads = graph
        .threads
        .iter()
        .map(|data| module.declare_data_in_func(*data, &mut ctx.func))
        .collect();
    let data = ValueLayouts {
        layouts,
        threads,
        answers,
    };
    (prepare, data, access)
}
/// How one function gives back the array slots it used.
#[derive(Clone, Copy)]
struct ArrayFrame<'a> {
    program: &'a Program,
    lifetimes: &'a array_lifetime::ArrayLifetimes,
    handles: &'a array_lifetime::ArrayLifetimes,
    function: usize,
    /// Where a return goes when it has arrays to free first.
    exit: Option<Block>,
}
/// The low bits of a handle count its place, those above name the region.
const REGION_SLOT_BITS: i64 = 17;
fn fields_in(mask: u64) -> impl Iterator<Item = usize> {
    (0..64).filter(move |field| mask & (1 << field) != 0)
}
/// The array slots that were in use at some point, and the list of free ones.
#[derive(Clone, Copy)]
struct ArrayMark {
    count: Value,
    freed: Value,
}
/// How the end of a round knows the arrays that the loop made.
#[derive(Clone)]
enum RoundArrays {
    /// Nothing stays, so they are all above the slots that were in use.
    Above(ArrayMark),
    /// Some stay, in slots that an earlier loop may have left free: these arrays
    /// have at least the generation `first`, and no slot below `low`.
    Younger {
        first: Value,
        low: Value,
        kept: Vec<KeptObject>,
    },
}
/// What was in use before a loop, for each table that its rounds can empty again.
#[derive(Clone, Default)]
struct Round {
    arrays: Option<RoundArrays>,
    handles: [Option<Value>; 2],
    frees: RoundFrees,
}
impl Round {
    fn frees(&self) -> bool {
        self.arrays.is_some() || self.handles.iter().any(Option::is_some)
    }
}
/// What a function does with `Instruction::Cover`.
#[derive(Clone, Copy)]
enum Counters<'a, T> {
    /// Fails, so that no lane can drop a counter silently.
    Refused,
    /// Emits nothing: used to prove that counters are the only difference.
    Skipped,
    /// The counter block, and the counter of each site.
    At(T, &'a [u32]),
    /// Three call counters for each row, and what each site is.
    Calls(T, &'a [CallSite]),
    /// No counters: spawns, sends and failures name their statement. The digest
    /// of the list of statements, and what each site is.
    Sites(T, &'a [SiteRow], Says),
    /// No counters: a debugger can stop at each statement while the program runs.
    /// What each site is.
    Probes(probes::Places<T>, &'a [Option<ProbeRow>]),
}
/// What a site is in an object with call counts: the entry of a function, with
/// its row, or something else.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum CallSite {
    Other,
    Function(u32),
    /// Of an actor. A frame can run two: `init`, then `on_start`.
    Hook(u32),
}
/// What a site is in an object for debugging.
#[derive(Clone, Copy)]
pub(crate) enum SiteRow {
    None,
    /// This row of the list of statements.
    Statement(u32),
    /// The start of a `catch`, which belongs to the statement around it.
    Catch,
}
/// One past the largest count of a profiler row, so that it means "more".
const CALLS_MAX: i64 = 1 << 32;
#[derive(Clone, Copy)]
enum CallEvent {
    Entered,
    Normal,
    Exceptional,
}
impl Counters<'_, cranelift_codegen::ir::GlobalValue> {
    /// The function that starts at this instruction.
    fn starts(&self, instruction: &Instruction) -> Option<CallSite> {
        let (Counters::Calls(_, sites), Instruction::Cover(site, _)) = (self, instruction) else {
            return None;
        };
        Some(sites[*site as usize]).filter(|site| *site != CallSite::Other)
    }
    /// The row of the function that this is the body of.
    fn row(&self, body: &[Instruction]) -> Option<u32> {
        match body.iter().find_map(|first| self.starts(first))? {
            CallSite::Function(row) | CallSite::Hook(row) => Some(row),
            CallSite::Other => None,
        }
    }
    /// How many of these statements, from the first on, are the body of one hook.
    fn hook(&self, code: &[Instruction]) -> Option<usize> {
        let (first, rest) = code.split_first()?;
        let CallSite::Hook(_) = self.starts(first)? else {
            return None;
        };
        let next = rest.iter().position(|next| self.starts(next).is_some());
        Some(next.map_or(code.len(), |next| next + 1))
    }
    fn call(&self, builder: &mut FunctionBuilder<'_>, row: Option<u32>, event: CallEvent) {
        if let (Counters::Calls(block, _), Some(row)) = (self, row) {
            let base = builder.ins().symbol_value(I64, *block);
            let counter = row * 3 + event as u32;
            crate::linked_native::count_to(builder, base, counter, CALLS_MAX);
        }
    }
}
/// A counted call whose body is part of a larger frame, and where its errors go.
struct OpenCall {
    row: u32,
    fail: Block,
    exception: Option<Block>,
    raised: Option<Block>,
}

struct Lower<'a, 'b> {
    builder: &'a mut FunctionBuilder<'b>,
    imports: Imports<FuncRef>,
    functions: Vec<Option<FuncRef>>,
    prepared_outputs: Vec<Option<PreparedOutput>>,
    serve_callbacks: BTreeMap<usize, (FuncRef, FuncRef)>,
    task_callbacks: BTreeMap<usize, (FuncRef, FuncRef, FuncRef)>,
    /// Also which captures are channels for one value, `TaskSignature::handed`.
    task_v2_prepare: BTreeMap<usize, (FuncRef, u64)>,
    value_layouts: ValueLayouts,
    array_access: Option<AccessIds<FuncRef>>,
    texts: BTreeMap<String, cranelift_codegen::ir::GlobalValue>,
    locals: LocalStorage,
    array_context: Option<Value>,
    array_frame: Option<ArrayFrame<'a>>,
    actor_heap: Option<[Value; 3]>,
    counters: Counters<'a, cranelift_codegen::ir::GlobalValue>,
    /// The counted function that this frame is, without those it calls in place.
    row: Option<u32>,
    /// The counted function whose first instruction comes next.
    entered: Option<u32>,
    statement: control::Statement,
    frames: probes::Frames,
    depth: Value,
    breaks: Vec<Block>,
    continues: Vec<Block>,
    fail: Block,
    /// Nearest handler of a thrown error; `fail` when there is none.
    exception: Option<Block>,
    /// Nearest region a raised error must pass. A catch is not one.
    raised: Option<Block>,
    protects: Vec<control::Protected>,
}
impl Lower<'_, '_> {
    /// Counts that `body` is entered. Its errors pass `leave_call` from here on.
    fn enter_call(&mut self, body: &[Instruction]) -> Option<OpenCall> {
        let row = self.counters.row(body)?;
        self.counters
            .call(self.builder, Some(row), CallEvent::Entered);
        self.entered = Some(row);
        let fail = self.builder.create_block();
        let exception = self.exception.map(|_| self.error_block());
        let raised = self.raised.map(|_| self.error_block());
        Some(OpenCall {
            row,
            fail: std::mem::replace(&mut self.fail, fail),
            exception: std::mem::replace(&mut self.exception, exception),
            raised: std::mem::replace(&mut self.raised, raised),
        })
    }
    /// Ends the body of `enter_call`, in a block that is complete: an error that
    /// leaves it is a failed call. Without an error the word at `cancelled` says
    /// whether the frame was cancelled, which is none.
    fn leave_call(&mut self, call: OpenCall, cancelled: Option<(Value, i32)>) {
        let fail = std::mem::replace(&mut self.fail, call.fail);
        let exception = std::mem::replace(&mut self.exception, call.exception);
        let raised = std::mem::replace(&mut self.raised, call.raised);
        let edges = [
            (Some(fail), Some(call.fail)),
            (exception, call.exception),
            (raised, call.raised),
        ];
        for (from, to) in edges {
            let (Some(from), Some(to)) = (from, to) else {
                continue;
            };
            self.builder.switch_to_block(from);
            self.builder.seal_block(from);
            let error = self.builder.block_params(from).first().copied();
            let args: Vec<_> = error.into_iter().map(BlockArg::Value).collect();
            if let (None, Some((storage, offset))) = (error, cancelled) {
                let flags = MemFlagsData::new();
                let cancelled = self.builder.ins().load(I64, flags, storage, offset);
                let failed = self.builder.create_block();
                self.builder.ins().brif(cancelled, to, &args, failed, &[]);
                self.builder.switch_to_block(failed);
                self.builder.seal_block(failed);
            }
            self.counters
                .call(self.builder, Some(call.row), CallEvent::Exceptional);
            self.builder.ins().jump(to, &args);
        }
    }
    /// As `leave_call`, where the body goes on with `value`: it has returned.
    fn return_call(
        &mut self,
        call: Option<OpenCall>,
        cancelled: Option<(Value, i32)>,
        value: Value,
    ) -> Value {
        let Some(call) = call else {
            self.back_in_frame();
            return value;
        };
        self.counters
            .call(self.builder, Some(call.row), CallEvent::Normal);
        let done = self.error_block();
        self.builder.ins().jump(done, &[BlockArg::Value(value)]);
        self.leave_call(call, cancelled);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        self.builder.block_params(done)[0]
    }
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
    fn healthy_text(&mut self) -> Result<(), String> {
        let text = self.imports.text.as_ref().ok_or("E_NOMINAL_TEXT_ABI")?;
        let good = call(self.builder, text.healthy, &[]);
        one_guard(self.builder, good, self.fail);
        Ok(())
    }
    /// Whether the text has exactly the bytes of `literal`, or whether not. This makes
    /// no text of the literal, so a loop round that only compares has nothing to free.
    fn text_is(&mut self, text: &Guest, literal: &str, not: bool) -> Result<Value, String> {
        let text = self.expression(text)?;
        let view = self.imports.text.as_ref().ok_or("E_NOMINAL_TEXT_ABI")?.view;
        let slot = self.builder.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            16,
            3,
        ));
        let bytes = self.builder.ins().stack_addr(I64, slot, 0);
        let length = self.builder.ins().iadd_imm_s(bytes, 8);
        let known = call(self.builder, view, &[text, bytes, length]);
        one_guard(self.builder, known, self.fail);
        let flags = MemFlagsData::new();
        let length = self.builder.ins().load(I64, flags, length, 0);
        let same_length = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::Equal, length, literal.len() as i64);
        let (compare, join) = (self.builder.create_block(), self.builder.create_block());
        self.builder.append_block_param(join, I64);
        let answer = |same: bool| i64::from(same != not);
        let other = constant(self.builder, answer(false));
        self.builder
            .ins()
            .brif(same_length, compare, &[], join, &[BlockArg::Value(other)]);
        self.builder.switch_to_block(compare);
        self.builder.seal_block(compare);
        let bytes = self.builder.ins().load(I64, flags, bytes, 0);
        // All bits that differ, eight bytes at a time and then in smaller parts.
        let (mut rest, mut at, mut differ) = (literal.as_bytes(), 0, None);
        while !rest.is_empty() {
            let (size, ty) = match rest.len() {
                8.. => (8, I64),
                4.. => (4, I32),
                2.. => (2, types::I16),
                _ => (1, types::I8),
            };
            let mut expected = [0; 8];
            expected[..size].copy_from_slice(&rest[..size]);
            let mut part = self.builder.ins().load(ty, flags, bytes, at);
            if ty != I64 {
                part = self.builder.ins().uextend(I64, part);
            }
            let expected = constant(self.builder, i64::from_le_bytes(expected));
            let part = self.builder.ins().bxor(part, expected);
            differ = Some(match differ {
                Some(before) => self.builder.ins().bor(before, part),
                None => part,
            });
            (rest, at) = (&rest[size..], at + size as i32);
        }
        let result = match differ {
            Some(differ) => {
                let code = if not { IntCC::NotEqual } else { IntCC::Equal };
                let test = self.builder.ins().icmp_imm_s(code, differ, 0);
                self.builder.ins().uextend(I64, test)
            }
            None => constant(self.builder, answer(true)),
        };
        self.builder.ins().jump(join, &[BlockArg::Value(result)]);
        self.builder.switch_to_block(join);
        self.builder.seal_block(join);
        Ok(self.builder.block_params(join)[0])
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
    /// Frees an array and empties its slot, so that the call's end skips it.
    fn drop_array(&mut self, array: Value, region: Value, token: Value) -> Result<(), String> {
        let arrays = self.imports.arrays.as_ref().ok_or("E_NOMINAL_ARRAY_ABI")?;
        self.builder.ins().call(arrays.drop, &[region, token]);
        let context = self.array_context.ok_or("E_NOMINAL_ARRAY_CONTEXT")?;
        let slot = self.builder.ins().band_imm_s(array, ARRAY_SLOT_MASK);
        let slot = self.builder.ins().iadd_imm_s(slot, -1);
        let address = indexed_address(self.builder, context, ARRAY_TOKENS, slot);
        let zero = constant(self.builder, 0);
        self.builder
            .ins()
            .store(MemFlagsData::new(), zero, address, 0);
        // The next array can have this slot.
        let freed = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), context, ARRAY_FREED);
        let listed = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::SignedGreaterThanOrEqual, freed, 0);
        let list = self.builder.create_block();
        let done = self.builder.create_block();
        self.builder.ins().brif(listed, list, &[], done, &[]);
        self.builder.switch_to_block(list);
        self.builder.seal_block(list);
        let address = indexed_address(self.builder, context, ARRAY_GENERATIONS, slot);
        self.builder
            .ins()
            .store(MemFlagsData::new(), freed, address, 0);
        let slot_one = self.builder.ins().iadd_imm_s(slot, 1);
        self.builder
            .ins()
            .store(MemFlagsData::new(), slot_one, context, ARRAY_FREED);
        self.builder.ins().jump(done, &[]);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        Ok(())
    }
    /// A slot for a new array: one that is free again, or else the next one.
    fn array_slot(&mut self, context: Value) -> Value {
        let flags = MemFlagsData::new;
        let freed = self.builder.ins().load(I64, flags(), context, ARRAY_FREED);
        let generation = self
            .builder
            .ins()
            .load(I64, flags(), context, ARRAY_GENERATION);
        let any = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::SignedGreaterThan, freed, 0);
        // An old handle of the slot must not name the new array.
        let renewable = self.builder.ins().icmp_imm_s(
            IntCC::UnsignedLessThan,
            generation,
            ARRAY_GENERATION_LIMIT,
        );
        let again = self.builder.ins().band(any, renewable);
        let reuse = self.builder.create_block();
        let fresh = self.builder.create_block();
        let ready = self.builder.create_block();
        let result = self.builder.append_block_param(ready, I64);
        self.builder.ins().brif(again, reuse, &[], fresh, &[]);
        self.builder.switch_to_block(reuse);
        self.builder.seal_block(reuse);
        let slot = self.builder.ins().iadd_imm_s(freed, -1);
        let address = indexed_address(self.builder, context, ARRAY_GENERATIONS, slot);
        let rest = self.builder.ins().load(I64, flags(), address, 0);
        self.builder
            .ins()
            .store(flags(), rest, context, ARRAY_FREED);
        let generation = self.builder.ins().iadd_imm_s(generation, 1);
        self.builder
            .ins()
            .store(flags(), generation, context, ARRAY_GENERATION);
        self.builder.ins().jump(ready, &[slot.into()]);
        self.builder.switch_to_block(fresh);
        self.builder.seal_block(fresh);
        let count = self.builder.ins().load(I64, flags(), context, ARRAY_COUNT);
        let limit = self.builder.ins().load(I64, flags(), context, ARRAY_LIMIT);
        let admitted = self
            .builder
            .ins()
            .icmp(IntCC::UnsignedLessThan, count, limit);
        guard(self.builder, admitted, self.fail);
        // Nothing to drop in it yet, if the array cannot be made.
        let address = indexed_address(self.builder, context, ARRAY_TOKENS, count);
        let zero = constant(self.builder, 0);
        self.builder.ins().store(flags(), zero, address, 0);
        let next = self.builder.ins().iadd_imm_s(count, 1);
        self.builder
            .ins()
            .store(flags(), next, context, ARRAY_COUNT);
        self.builder.ins().jump(ready, &[count.into()]);
        self.builder.switch_to_block(ready);
        self.builder.seal_block(ready);
        result
    }
    /// Removes the last element: whether there was one, and its bits.
    fn pop_element(&mut self, array: &Guest) -> Result<[Value; 2], String> {
        let array = self.expression(array)?;
        // Removing an element stores no reference, so a loop's scratch memory
        // cannot leak into an older array.
        let (region, token) = self.writable_array_typed(array, true)?;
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
        Ok([tag, payload])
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
        let first =
            self.builder
                .ins()
                .load(I64, MemFlagsData::new(), context, ARRAY_SCRATCH_GENERATION);
        let in_scratch =
            self.builder
                .ins()
                .icmp(IntCC::UnsignedGreaterThanOrEqual, generation, first);
        let writable = self.builder.ins().bor(no_scratch, in_scratch);
        guard(self.builder, writable, self.fail);
        Ok((region, token))
    }
    fn array_allocate(&mut self, values: &[Value]) -> Result<Value, String> {
        let context = self.array_context.ok_or("E_NOMINAL_ARRAY_CONTEXT")?;
        let slot = self.array_slot(context);
        let arrays = self.imports.arrays.as_ref().ok_or("E_NOMINAL_ARRAY_ABI")?;
        let region_slot = region_address(self.builder, context, slot);
        // Regions stay open when their arrays are freed, so this one may be open.
        let region_index = self.builder.ins().ushr_imm_s(slot, ARRAY_REGION_BITS);
        let opened = self
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), context, REGION_COUNT);
        let is_open = self
            .builder
            .ins()
            .icmp(IntCC::UnsignedLessThan, region_index, opened);
        let ready = self.builder.create_block();
        let create = self.builder.create_block();
        self.builder.ins().brif(is_open, ready, &[], create, &[]);
        self.builder.switch_to_block(create);
        self.builder.seal_block(create);
        let status = call(self.builder, arrays.begin, &[region_slot]);
        zero_guard(self.builder, status, self.fail);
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
        let address = indexed_address(self.builder, context, ARRAY_TOKENS, slot);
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
        let generation_slot = indexed_address(self.builder, context, ARRAY_GENERATIONS, slot);
        self.builder
            .ins()
            .store(MemFlagsData::new(), generation, generation_slot, 0);
        for value in values {
            let status = call(self.builder, arrays.add, &[region, token, *value]);
            zero_guard(self.builder, status, self.fail);
        }
        // The generation and slot are private compiler handle identity.
        // A new request generation can reuse retired physical array slots
        // without reviving any prior request's logical handle.
        let generation = self.builder.ins().ishl_imm_s(generation, ARRAY_SLOT_BITS);
        let slot_one = self.builder.ins().iadd_imm_s(slot, 1);
        Ok(self.builder.ins().bor(generation, slot_one))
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
        let admitted = self.builder.ins().icmp_imm_s(IntCC::NotEqual, admitted, 0);
        self.check(admitted, Reason::OutOfBounds);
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
    fn apart(&mut self, memory: Apart) -> MemFlagsData {
        let region = self.builder.func.dfg.alias_regions.insert(AliasRegionData {
            user_id: memory as u32,
            description: match memory {
                Apart::Elements => "array elements".into(),
                Apart::Views => "array views".into(),
            },
        });
        MemFlagsData::new().with_alias_region(Some(region))
    }
    fn view_size(&mut self, view: Value) -> Value {
        let flags = self.apart(Apart::Views);
        self.builder.ins().load(I64, flags, view, VIEW_LENGTH)
    }
    fn view_read(&mut self, view: usize, index: Value) -> Result<Value, String> {
        let address = self.view_element(view, index)?;
        let flags = self.apart(Apart::Elements);
        Ok(self.builder.ins().load(I64, flags, address, 0))
    }
    /// The address of one element of a viewed array; fails outside its length.
    /// The array may have grown since the view was taken, so both the length
    /// and the address of the elements are read here.
    fn view_element(&mut self, view: usize, index: Value) -> Result<Value, String> {
        let view = self.load_local(view)?;
        let length = self.view_size(view);
        let inside = self
            .builder
            .ins()
            .icmp(IntCC::UnsignedLessThan, index, length);
        self.check(inside, Reason::OutOfBounds);
        let flags = self.apart(Apart::Views);
        let elements = self.builder.ins().load(I64, flags, view, VIEW_ELEMENTS);
        let offset = self.builder.ins().ishl_imm_s(index, 3);
        Ok(self.builder.ins().iadd(elements, offset))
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
    /// Field `index` of a record with this schema and, if given, this many fields.
    fn read_field(
        &mut self,
        record: Value,
        schema: i64,
        fields: Option<usize>,
        index: Value,
    ) -> Value {
        let schema = constant(self.builder, schema);
        let fields = constant(self.builder, fields.map_or(-1, |count| count as i64));
        let read = self
            .builder
            .ins()
            .call(self.imports.read, &[record, schema, fields, index]);
        let value = self.builder.inst_results(read)[0];
        let status = self.builder.inst_results(read)[1];
        zero_guard(self.builder, status, self.fail);
        value
    }
    fn sum_tag(&mut self, schema: i64, sum: Value) -> Value {
        let index = constant(self.builder, 0);
        let tag = self.read_field(sum, schema, Some(2), index);
        let valid = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::UnsignedLessThanOrEqual, tag, 1);
        guard(self.builder, valid, self.fail);
        tag
    }
    /// Writes the `count` pieces (an address and a length each) at `pieces`, `total` bytes
    /// together, with one call. Another thread can write between two calls, so a line and its
    /// newline must not be apart. Only a system that takes less at a time needs more calls.
    fn write_pieces(&mut self, writev: FuncRef, fd: i64, pieces: Value, count: i32, total: Value) {
        let header = self.builder.create_block();
        let body = self.builder.create_block();
        let rest = self.builder.create_block();
        let done = self.builder.create_block();
        self.builder.append_block_param(header, I64);
        self.builder.ins().jump(header, &[BlockArg::Value(total)]);
        self.builder.switch_to_block(header);
        let remaining = self.builder.block_params(header)[0];
        self.builder.ins().brif(remaining, body, &[], done, &[]);
        self.builder.switch_to_block(body);
        self.builder.seal_block(body);
        let fd = self.builder.ins().iconst(I32, fd);
        let pieces_left = self.builder.ins().iconst(I32, i64::from(count));
        let wrote = call(self.builder, writev, &[fd, pieces, pieces_left]);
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
        let remaining = self.builder.ins().isub(remaining, wrote);
        self.builder.ins().brif(remaining, rest, &[], done, &[]);
        self.builder.switch_to_block(rest);
        self.builder.seal_block(rest);
        let mut wrote = wrote;
        for piece in 0..count {
            let (at, size) = (piece * 16, piece * 16 + 8);
            let flags = MemFlagsData::new();
            let pointer = self.builder.ins().load(I64, flags, pieces, at);
            let length = self.builder.ins().load(I64, flags, pieces, size);
            let fits = self
                .builder
                .ins()
                .icmp(IntCC::UnsignedLessThan, length, wrote);
            let taken = self.builder.ins().select(fits, length, wrote);
            let pointer = self.builder.ins().iadd(pointer, taken);
            let length = self.builder.ins().isub(length, taken);
            self.builder.ins().store(flags, pointer, pieces, at);
            self.builder.ins().store(flags, length, pieces, size);
            wrote = self.builder.ins().isub(wrote, taken);
        }
        self.builder
            .ins()
            .jump(header, &[BlockArg::Value(remaining)]);
        self.builder.seal_block(header);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
    }
    fn print(
        &mut self,
        ty: Ty,
        stderr: bool,
        newline: bool,
        value: Value,
    ) -> Result<Value, String> {
        if self.imports.http.is_some() {
            // Only a failed `expect` writes to stderr from here. An HTTP
            // program shows no text for a panic, so it goes without.
            if stderr {
                return Ok(constant(self.builder, 0));
            }
            return Err("E_HTTP_STDIO_CONTINUATION_UNIMPLEMENTED".into());
        }
        let fd = if stderr { 2 } else { 1 };
        let stdout = self.imports.stdout.as_ref().ok_or("E_NOMINAL_STDOUT_ABI")?;
        let writev = stdout.writev;
        let view = stdout.view;
        let handle = match ty {
            Ty::Text => value,
            Ty::Int => call(self.builder, stdout.from_int, &[value]),
            Ty::Bool => call(self.builder, stdout.from_bool, &[value]),
            Ty::Double => self.double_text(value)?,
            _ => return Err("E_NOMINAL_STDOUT_TYPE".into()),
        };
        one_guard(self.builder, handle, self.fail);
        let slot = self.builder.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            32,
            3,
        ));
        // Two `struct iovec`: the text, and the newline.
        let pieces = self.builder.ins().stack_addr(I64, slot, 0);
        let length_slot = self.builder.ins().iadd_imm_s(pieces, 8);
        let admitted = call(self.builder, view, &[handle, pieces, length_slot]);
        one_guard(self.builder, admitted, self.fail);
        let flags = MemFlagsData::new();
        let length = self.builder.ins().load(I64, flags, pieces, 8);
        if !newline {
            self.write_pieces(writev, fd, pieces, 1, length);
            return Ok(constant(self.builder, 0));
        }
        let newline = self
            .texts
            .get("\n")
            .copied()
            .ok_or("E_NOMINAL_STDOUT_NEWLINE")?;
        let ptr = self.builder.ins().symbol_value(I64, newline);
        let one = constant(self.builder, 1);
        self.builder.ins().store(flags, ptr, pieces, 16);
        self.builder.ins().store(flags, one, pieces, 24);
        let total = self.builder.ins().iadd(length, one);
        self.write_pieces(writev, fd, pieces, 2, total);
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
        let function = self.functions[function].ok_or_else(|| {
            format!(
                "E_OUTPUT_CALL_POSITION: function {function} prints, so its result must be \
                     bound to a local before it is used in a larger expression"
            )
        })?;
        self.check_stack();
        let emitted = self.builder.ins().call(function, &args);
        let value = self.builder.inst_results(emitted)[0];
        let status = self.builder.inst_results(emitted)[1];
        self.checked_call_status(value, status);
        Ok(value)
    }
    fn double_text(&mut self, value: Value) -> Result<Value, String> {
        let function = self.imports.from_double.ok_or("E_NOMINAL_DOUBLE_TEXT")?;
        Ok(call(self.builder, function, &[value]))
    }
    /// The bits of a number, which is how a `double` is kept.
    fn bits(&mut self, number: Value) -> Value {
        self.builder.ins().bitcast(I64, MemFlagsData::new(), number)
    }
    fn double(&mut self, op: DoubleOp, lhs: Value, rhs: Value) -> Value {
        let [lhs, rhs] =
            [lhs, rhs].map(|bits| self.builder.ins().bitcast(F64, MemFlagsData::new(), bits));
        let code = match op {
            DoubleOp::Add | DoubleOp::Sub | DoubleOp::Mul | DoubleOp::Div => {
                let ins = self.builder.ins();
                let number = match op {
                    DoubleOp::Add => ins.fadd(lhs, rhs),
                    DoubleOp::Sub => ins.fsub(lhs, rhs),
                    DoubleOp::Mul => ins.fmul(lhs, rhs),
                    _ => ins.fdiv(lhs, rhs),
                };
                return self.bits(number);
            }
            DoubleOp::Eq => FloatCC::Equal,
            DoubleOp::Ne => FloatCC::NotEqual,
            DoubleOp::Lt => FloatCC::LessThan,
            DoubleOp::Le => FloatCC::LessThanOrEqual,
            DoubleOp::Gt => FloatCC::GreaterThan,
            DoubleOp::Ge => FloatCC::GreaterThanOrEqual,
        };
        let test = self.builder.ins().fcmp(code, lhs, rhs);
        self.builder.ins().uextend(I64, test)
    }
    fn expression(&mut self, expr: &Guest) -> Result<Value, String> {
        let result = match expr {
            Guest::TrapCall(schema, is_result, operand) => {
                self.trap(*schema, *is_result, operand)?
            }
            Guest::TrapFlat(layers, value) => {
                let value = self.expression(value)?;
                self.trap_flat(*layers, value)?
            }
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
                        self.fault_if(overflow, control::OVERFLOW);
                        result
                    }
                    Unary::ToDouble => {
                        let number = self.builder.ins().fcvt_from_sint(F64, value);
                        self.bits(number)
                    }
                    Unary::NegateDouble => self.builder.ins().bxor_imm_s(value, i64::MIN),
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
            Guest::Binary(op, ..) if array_lifetime::compares_literal(expr).is_some() => {
                let (text, literal) =
                    array_lifetime::compares_literal(expr).ok_or("E_NOMINAL_TEXT_LITERAL")?;
                self.text_is(text, literal, *op == Binary::TextNe)?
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
                        self.fault_if(overflow, control::OVERFLOW);
                        value
                    }
                    Binary::Double(op) => self.double(*op, lhs, rhs),
                    Binary::BitAnd => self.builder.ins().band(lhs, rhs),
                    Binary::BitOr => self.builder.ins().bor(lhs, rhs),
                    Binary::BitXor => self.builder.ins().bxor(lhs, rhs),
                    Binary::Rem | Binary::Mod => {
                        self.fault_unless(rhs, control::ZERO_DIVISOR);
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
                        self.fault_unless(valid, control::SHIFT_COUNT);
                        match op {
                            Binary::ShiftLeft => self.builder.ins().ishl(lhs, rhs),
                            Binary::LogicalShiftRight => self.builder.ins().ushr(lhs, rhs),
                            _ => self.builder.ins().sshr(lhs, rhs),
                        }
                    }
                    Binary::Div => {
                        self.fault_unless(rhs, control::ZERO_DIVISOR);
                        let min = self.builder.ins().icmp_imm_s(IntCC::Equal, lhs, i64::MIN);
                        let negative_one = self.builder.ins().icmp_imm_s(IntCC::Equal, rhs, -1);
                        let bad = self.builder.ins().band(min, negative_one);
                        self.fault_if(bad, control::OVERFLOW);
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
            Guest::SumUnwrap(schema, expected, sum) => {
                let sum = self.expression(sum)?;
                let tag = self.sum_tag(*schema, sum);
                let equals = self.builder.ins().icmp_imm_s(IntCC::Equal, tag, *expected);
                self.unwrap_or_throw(equals, *schema);
                let schema = constant(self.builder, *schema);
                let field = constant(self.builder, 1);
                call(self.builder, self.imports.get, &[sum, schema, field])
            }
            // The object's own schema names its class; no wrapper is needed.
            Guest::InterfaceCast(object) => self.expression(object)?,
            Guest::InterfaceCall(targets, receiver, arguments) => {
                let targets = targets.list();
                let object = self.expression(receiver)?;
                let mut args = Vec::new();
                for argument in arguments {
                    args.push(self.expression(argument)?);
                }
                if targets.is_empty() {
                    // No concrete class in this closed graph can produce an
                    // interface owner. Any attempted call fails closed.
                    let rejected = self.builder.ins().iconst(I32, 0);
                    guard(self.builder, rejected, self.fail);
                    constant(self.builder, 0)
                } else {
                    let join = self.builder.create_block();
                    self.builder.append_block_param(join, I64);
                    // A failed `check` ends the program, so it cannot be used to try
                    // one class after another.
                    let found = if let [(class, _)] = targets.as_slice() {
                        let schema = constant(self.builder, *class as i64 + 1);
                        let status = call(self.builder, self.imports.check, &[object, schema]);
                        zero_guard(self.builder, status, self.fail);
                        schema
                    } else {
                        let schema = self.imports.schema.ok_or("E_NOMINAL_DISPATCH_ABI")?;
                        call(self.builder, schema, &[object])
                    };
                    for (class, function) in &targets {
                        let selected =
                            self.builder
                                .ins()
                                .icmp_imm_s(IntCC::Equal, found, *class as i64 + 1);
                        let target = self.builder.create_block();
                        let next = self.builder.create_block();
                        self.builder.ins().brif(selected, target, &[], next, &[]);
                        self.builder.switch_to_block(target);
                        self.builder.seal_block(target);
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
                        self.check_stack();
                        let emitted = self.builder.ins().call(function, &actuals);
                        let value = self.builder.inst_results(emitted)[0];
                        let status = self.builder.inst_results(emitted)[1];
                        self.checked_call_status(value, status);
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
                let index = constant(self.builder, *field as i64);
                match &self.imports.cli {
                    Some(cli) if matches!(expr, Guest::TextField(..)) => {
                        let schema = constant(self.builder, *class as i64 + 1);
                        let status = call(self.builder, self.imports.check, &[record, schema]);
                        zero_guard(self.builder, status, self.fail);
                        call(self.builder, cli.get_text, &[record, schema, index])
                    }
                    _ => self.read_field(record, *class as i64 + 1, None, index),
                }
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
                self.check(in_bounds, Reason::OutOfBounds);
                self.read_field(owner, *schema, Some(*count), index)
            }
            Guest::ArrayNew(elements) => {
                let mut values = Vec::new();
                for element in elements {
                    values.push(self.expression(element)?);
                }
                self.array_allocate(&values)?
            }
            Guest::ArrayView(array) => {
                let array = self.expression(array)?;
                let (region, token) = self.array_handle(array)?;
                let arrays = self.imports.arrays.as_ref().ok_or("E_NOMINAL_ARRAY_ABI")?;
                let view = arrays.view.ok_or("E_NOMINAL_ARRAY_VIEW_ABI")?;
                call(self.builder, view, &[region, token])
            }
            Guest::Viewed(_) => return Err("E_NOMINAL_ARRAY_VIEW_OPERAND".into()),
            Guest::ArraySize(array) => {
                if let Guest::Viewed(view) = **array {
                    let view = self.load_local(view)?;
                    return Ok(self.view_size(view));
                }
                let token = self.expression(array)?;
                self.array_size(token)?
            }
            Guest::ArrayGetCopy(schema, array, index) => {
                let view = match **array {
                    Guest::Viewed(view) => Some(view),
                    _ => None,
                };
                let array = match view {
                    Some(view) => self.load_local(view)?,
                    None => self.expression(array)?,
                };
                let index = self.expression(index)?;
                let count = match view {
                    Some(_) => self.view_size(array),
                    None => self.array_size(array)?,
                };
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
                let value = match view {
                    Some(view) => self.view_read(view, index)?,
                    None => self.array_read(array, index)?,
                };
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
                if let Guest::Viewed(view) = **array {
                    let index = self.expression(index)?;
                    return self.view_read(view, index);
                }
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
                if let Guest::Viewed(view) = **array {
                    let index = self.expression(index)?;
                    let element = self.expression(element)?;
                    let address = self.view_element(view, index)?;
                    let flags = self.apart(Apart::Elements);
                    self.builder.ins().store(flags, element, address, 0);
                    return Ok(constant(self.builder, 0));
                }
                let array = self.expression(array)?;
                let index = self.expression(index)?;
                let element = self.expression(element)?;
                let count = self.array_size(array)?;
                let valid = self
                    .builder
                    .ins()
                    .icmp(IntCC::UnsignedLessThan, index, count);
                self.check(valid, Reason::OutOfBounds);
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
                let popped = self.pop_element(array)?;
                self.allocate_record(*schema, 0, &popped)?
            }
            Guest::Row(..) => return Err("E_NOMINAL_ROW_PLACE".into()),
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
            | Guest::HeldAwait(..)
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
            Guest::Block(body, result) => self.block(body, result, "E_NOMINAL_BLOCK")?,
            Guest::ActorInline(body, result) => {
                const UNSUPPORTED: &str = "E_HTTP_ACTOR_INLINE_REQUIRES_CONTINUATION";
                if self.imports.v2.is_none() {
                    return Err(UNSUPPORTED.into());
                }
                let call = self.enter_call(body);
                let value = self.block(body, result, UNSUPPORTED)?;
                self.return_call(call, None, value)
            }
            Guest::StateGuard(body, result) => {
                const UNSUPPORTED: &str = "E_HTTP_ACTOR_STATE_GUARD";
                if self.actor_heap.is_none() && self.imports.v2.is_none() {
                    return Err(UNSUPPORTED.into());
                }
                self.block(body, result, UNSUPPORTED)?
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
                let function = match ty {
                    Ty::Bool => text.from_bool,
                    Ty::Double => self.imports.from_double.ok_or("E_NOMINAL_DOUBLE_TEXT")?,
                    _ => text.from_int,
                };
                let result = call(self.builder, function, &[value]);
                let valid = self.builder.ins().icmp_imm_s(IntCC::NotEqual, result, 0);
                guard(self.builder, valid, self.fail);
                result
            }
            Guest::Print(ty, stderr, newline, value) => {
                let value = self.expression(value)?;
                self.print(*ty, *stderr, *newline, value)?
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
            Guest::TextContains(receiver, needle) => {
                let receiver = self.expression(receiver)?;
                let needle = self.expression(needle)?;
                let runtime = self.imports.text.as_ref().ok_or("E_NOMINAL_TEXT_ABI")?;
                let result = call(self.builder, runtime.contains, &[receiver, needle]);
                self.healthy_text()?;
                result
            }
            Guest::TextSplit(receiver, separator) => {
                let receiver = self.expression(receiver)?;
                let separator = self.expression(separator)?;
                // The runtime ends the process on an empty separator; fail the guest instead.
                let runtime = self.imports.text.as_ref().ok_or("E_NOMINAL_TEXT_ABI")?;
                let length = call(self.builder, runtime.scalar_length, &[separator]);
                self.healthy_text()?;
                let valid = self.builder.ins().icmp_imm_s(IntCC::NotEqual, length, 0);
                guard(self.builder, valid, self.fail);
                let array = self.array_allocate(&[])?;
                let (region, token) = self.writable_array(array)?;
                let split = self
                    .imports
                    .arrays
                    .as_ref()
                    .and_then(|arrays| arrays.split)
                    .ok_or("E_NOMINAL_STRING_SPLIT_ABI")?;
                let status = call(self.builder, split, &[region, token, receiver, separator]);
                let ok = self.builder.ins().icmp_imm_s(IntCC::Equal, status, 0);
                guard(self.builder, ok, self.fail);
                array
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
    /// Marks what is in use before a loop whose rounds can free their own.
    fn round_mark(
        &mut self,
        condition: &Guest,
        step: &[Instruction],
        body: &[Instruction],
    ) -> Round {
        let Some(frame) = self.array_frame else {
            return Round::default();
        };
        let function = &frame.program.functions[frame.function];
        let frees = frame
            .handles
            .round_handles(frame.program, function, condition, step, body);
        let handles = self.handle_marks(frees.tables);
        let arrays = self.array_context.and_then(|context| {
            let kept = frame.lifetimes.round_frees(
                frame.program,
                frame.function,
                condition,
                step,
                body,
            )?;
            Some(if kept.is_empty() {
                RoundArrays::Above(array_mark(self.builder, context))
            } else {
                young_arrays(self.builder, context, kept)
            })
        });
        Round {
            arrays,
            handles,
            frees,
        }
    }
    fn end_round(&mut self, round: Round) -> Result<(), String> {
        // The objects that stay still have to be there for this.
        if let Some(arrays) = &round.arrays {
            self.free_round_arrays(arrays)?;
        }
        self.release_handles(round.handles, &round.frees)
    }
    fn free_round_arrays(&mut self, round: &RoundArrays) -> Result<(), String> {
        let context = self.array_context.ok_or("E_NOMINAL_ARRAY_CONTEXT")?;
        let (first, low, objects) = match round {
            RoundArrays::Above(mark) => {
                let arrays = self.imports.arrays.as_ref().ok_or("E_NOMINAL_ARRAY_ABI")?;
                release_arrays_to(self.builder, arrays, context, *mark);
                return Ok(());
            }
            RoundArrays::Younger { first, low, kept } => (*first, *low, kept),
        };
        let mut kept = Vec::new();
        for object in objects {
            self.kept_slots(object, &mut kept)?;
        }
        let header = self.builder.create_block();
        let slot = self.builder.append_block_param(header, I64);
        let look = self.builder.create_block();
        let free = self.builder.create_block();
        let next = self.builder.create_block();
        let done = self.builder.create_block();
        self.builder.ins().jump(header, &[low.into()]);
        self.builder.switch_to_block(header);
        let count = MemFlagsData::new();
        let count = self.builder.ins().load(I64, count, context, ARRAY_COUNT);
        let more = self
            .builder
            .ins()
            .icmp(IntCC::UnsignedLessThan, slot, count);
        self.builder.ins().brif(more, look, &[], done, &[]);
        self.builder.switch_to_block(look);
        self.builder.seal_block(look);
        let address = indexed_address(self.builder, context, ARRAY_TOKENS, slot);
        let flags = MemFlagsData::new();
        let token = self.builder.ins().load(I64, flags, address, 0);
        let live = self.builder.ins().icmp_imm_s(IntCC::NotEqual, token, 0);
        let address = indexed_address(self.builder, context, ARRAY_GENERATIONS, slot);
        let flags = MemFlagsData::new();
        let generation = self.builder.ins().load(I64, flags, address, 0);
        let young = self
            .builder
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, generation, first);
        let mut goes = self.builder.ins().band(live, young);
        let handle = self.builder.ins().iadd_imm_s(slot, 1);
        for kept in kept {
            let other = self.builder.ins().icmp(IntCC::NotEqual, handle, kept);
            goes = self.builder.ins().band(goes, other);
        }
        self.builder.ins().brif(goes, free, &[], next, &[]);
        self.builder.switch_to_block(free);
        self.builder.seal_block(free);
        let address = region_address(self.builder, context, slot);
        let flags = MemFlagsData::new();
        let region = self.builder.ins().load(I64, flags, address, 0);
        self.drop_array(handle, region, token)?;
        self.builder.ins().jump(next, &[]);
        self.builder.switch_to_block(next);
        self.builder.seal_block(next);
        self.builder.ins().jump(header, &[handle.into()]);
        self.builder.seal_block(header);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        Ok(())
    }
    /// The low bits of each array that the object in a variable owns, or 0.
    fn kept_slots(&mut self, object: &KeptObject, kept: &mut Vec<Value>) -> Result<(), String> {
        let owner = self.load_local(object.local)?;
        let read = self.builder.create_block();
        let done = self.builder.create_block();
        let zero = constant(self.builder, 0);
        let mut none = Vec::new();
        for _ in fields_in(object.plain.arrays) {
            kept.push(self.builder.append_block_param(done, I64));
            none.push(zero.into());
        }
        let set = self.builder.ins().icmp_imm_s(IntCC::NotEqual, owner, 0);
        self.builder.ins().brif(set, read, &[], done, &none);
        self.builder.switch_to_block(read);
        self.builder.seal_block(read);
        let schema = constant(self.builder, object.class as i64 + 1);
        let status = call(self.builder, self.imports.check, &[owner, schema]);
        zero_guard(self.builder, status, self.fail);
        let mut slots = Vec::new();
        for field in fields_in(object.plain.arrays) {
            let index = constant(self.builder, field as i64);
            let array = call(self.builder, self.imports.get, &[owner, schema, index]);
            let slot = self.builder.ins().band_imm_s(array, ARRAY_SLOT_MASK);
            slots.push(slot.into());
        }
        self.builder.ins().jump(done, &slots);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        Ok(())
    }
    /// After a loop, also one that a `break` left: nothing that a round made is
    /// reachable, and the slots that were free before can be used again.
    fn leave_rounds(&mut self, arrays: Option<RoundArrays>) -> Result<(), String> {
        let Some(round) = arrays else {
            return Ok(());
        };
        let context = self.array_context.ok_or("E_NOMINAL_ARRAY_CONTEXT")?;
        self.free_round_arrays(&round)?;
        if let RoundArrays::Above(mark) = round {
            restore_freed(self.builder, context, mark.freed);
        }
        Ok(())
    }
    /// Marks the text and the objects of the region, for the tables in use.
    fn handle_marks(&mut self, tables: u8) -> [Option<Value>; 2] {
        let text = self.imports.text.as_ref().and_then(|text| text.rounds);
        let text = text.filter(|_| tables & array_lifetime::TEXT != 0);
        let records = self.imports.rounds;
        let records = records.filter(|_| tables & array_lifetime::RECORDS != 0);
        [text, records].map(|rounds| rounds.map(|rounds| call(self.builder, rounds.mark, &[])))
    }
    /// The results only say whether anything was there to free.
    fn release_handles(
        &mut self,
        [text, records]: [Option<Value>; 2],
        frees: &RoundFrees,
    ) -> Result<(), String> {
        // The fields of an object that stays are read before its round goes, and
        // a new object takes them afterwards.
        let mut objects = Vec::new();
        for object in &frees.objects {
            let mark = records.ok_or("E_NOMINAL_ROUND_MARK")?;
            objects.push(self.take_apart(object, mark)?);
        }
        let rounds = self.imports.text.as_ref().and_then(|text| text.rounds);
        if let (Some(mark), Some(RoundImports { release, .. })) = (text, rounds) {
            let mut kept = Vec::new();
            for local in &frees.kept {
                kept.push(self.load_local(*local)?);
            }
            for (object, (.., fields)) in frees.objects.iter().zip(&objects) {
                kept.extend(fields_in(object.plain.text).map(|field| fields[field]));
            }
            let count = constant(self.builder, kept.len() as i64);
            if kept.is_empty() {
                call(self.builder, release, &[mark, count, count]);
            } else {
                let slot = self.builder.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    kept.len() as u32 * 8,
                    3,
                ));
                for (at, value) in kept.iter().enumerate() {
                    self.builder
                        .ins()
                        .stack_store(I64, *value, slot, at as i32 * 8);
                }
                let values = self.builder.ins().stack_addr(I64, slot, 0);
                call(self.builder, release, &[mark, values, count]);
                let mut at = 0;
                let mut moved = |lower: &mut Self| {
                    at += 8;
                    lower.builder.ins().stack_load(I64, I64, slot, at - 8)
                };
                for local in &frees.kept {
                    let value = moved(self);
                    self.store_local(*local, value)?;
                }
                for (object, (.., fields)) in frees.objects.iter().zip(&mut objects) {
                    for field in fields_in(object.plain.text) {
                        fields[field] = moved(self);
                    }
                }
            }
        }
        if let (Some(mark), Some(rounds)) = (records, self.imports.rounds) {
            call(self.builder, rounds.release, &[mark]);
        }
        let mut built = Vec::new();
        for (object, (old, made, fields)) in frees.objects.iter().zip(&objects) {
            let new = self.build_again(object, *old, *made, fields, &built)?;
            self.store_local(object.local, new)?;
            built.push((object.class, *old, new));
        }
        Ok(())
    }
    /// The object in a variable, whether it was made after the mark, and if so its
    /// fields. The fields are 0 otherwise.
    fn take_apart(
        &mut self,
        object: &KeptObject,
        mark: Value,
    ) -> Result<(Value, Value, Vec<Value>), String> {
        let old = self.load_local(object.local)?;
        let between = self.builder.ins().bxor(old, mark);
        let between = self.builder.ins().ushr_imm_s(between, REGION_SLOT_BITS);
        let same_region = self.builder.ins().icmp_imm_s(IntCC::Equal, between, 0);
        let later = self
            .builder
            .ins()
            .icmp(IntCC::UnsignedGreaterThan, old, mark);
        let made = self.builder.ins().band(same_region, later);
        let read = self.builder.create_block();
        let done = self.builder.create_block();
        for _ in 0..object.plain.fields {
            self.builder.append_block_param(done, I64);
        }
        let zero = constant(self.builder, 0);
        let none = vec![zero.into(); object.plain.fields];
        self.builder.ins().brif(made, read, &[], done, &none);
        self.builder.switch_to_block(read);
        self.builder.seal_block(read);
        let schema = constant(self.builder, object.class as i64 + 1);
        let status = call(self.builder, self.imports.check, &[old, schema]);
        zero_guard(self.builder, status, self.fail);
        let get_text = self.imports.cli.as_ref().map(|cli| cli.get_text);
        let mut fields = Vec::new();
        for field in 0..object.plain.fields {
            let text = object.plain.text & (1 << field) != 0;
            let get = get_text.filter(|_| text).unwrap_or(self.imports.get);
            let index = constant(self.builder, field as i64);
            fields.push(call(self.builder, get, &[old, schema, index]).into());
        }
        self.builder.ins().jump(done, &fields);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        let fields = self.builder.block_params(done).to_vec();
        Ok((old, made, fields))
    }
    /// Variables that shared an object share the new one too.
    fn build_again(
        &mut self,
        object: &KeptObject,
        old: Value,
        made: Value,
        fields: &[Value],
        built: &[(usize, Value, Value)],
    ) -> Result<Value, String> {
        let done = self.builder.create_block();
        let result = self.builder.append_block_param(done, I64);
        let mut next = self.builder.create_block();
        self.builder
            .ins()
            .brif(made, next, &[], done, &[old.into()]);
        for (_, other, new) in built.iter().filter(|(class, ..)| *class == object.class) {
            self.builder.switch_to_block(next);
            self.builder.seal_block(next);
            next = self.builder.create_block();
            let shared = self.builder.ins().icmp(IntCC::Equal, old, *other);
            let new = [(*new).into()];
            self.builder.ins().brif(shared, done, &new, next, &[]);
        }
        self.builder.switch_to_block(next);
        self.builder.seal_block(next);
        let schema = object.class as i64 + 1;
        let new = self.allocate_record(schema, object.plain.writable, fields)?;
        self.builder.ins().jump(done, &[new.into()]);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        Ok(result)
    }
    fn statements(&mut self, code: &[Instruction]) -> Result<bool, String> {
        let enclosing = self.begin_statements();
        let ended = self.statement_list(code);
        self.end_statements(enclosing);
        ended
    }
    /// The result of a block belongs to its last statement.
    fn block(
        &mut self,
        body: &[Instruction],
        result: &Guest,
        ended: &str,
    ) -> Result<Value, String> {
        let enclosing = self.begin_statements();
        if self.statement_list(body)? {
            return Err(ended.into());
        }
        let result = self.expression(result);
        self.end_statements(enclosing);
        result
    }
    fn cover(&mut self, site: u32, readable: &[Readable]) -> Result<(), String> {
        match self.counters {
            Counters::Refused => return Err("E_COVERAGE_UNSUPPORTED".into()),
            Counters::Skipped => {}
            // The frame that counts a call says so before its body. Without that
            // the function would read as never called.
            Counters::Calls(_, sites) => {
                if let CallSite::Function(row) | CallSite::Hook(row) = sites[site as usize]
                    && self.entered.take() != Some(row)
                {
                    return Err(
                        "E_PROFILE_UNSUPPORTED: a call whose body is spread over its caller".into(),
                    );
                }
            }
            Counters::Sites(_, rows, _) => match rows[site as usize] {
                SiteRow::Statement(row) => self.begin_statement(row)?,
                SiteRow::Catch => self.caught(),
                SiteRow::None => {}
            },
            Counters::At(block, order) => {
                let base = self.builder.ins().symbol_value(I64, block);
                let counter = order[site as usize];
                crate::linked_native::count_hit(self.builder, base, counter);
            }
            Counters::Probes(places, rows) => {
                if let Some(row) = &rows[site as usize] {
                    self.probe(places, row, readable)?;
                }
            }
        }
        Ok(())
    }
    /// The statements without leaving the last one.
    fn statement_list(&mut self, code: &[Instruction]) -> Result<bool, String> {
        for (position, instr) in code.iter().enumerate() {
            match instr {
                Instruction::Cover(site, readable) => self.cover(*site, readable)?,
                Instruction::Let(index, expr) | Instruction::Set(index, expr) => {
                    let value = self.expression(expr)?;
                    self.store_local(*index, value)?;
                }
                Instruction::For(init, condition, step, body, scoped_ingress) => {
                    self.statements(init)?;
                    // A scoped loop already frees each round with its turn.
                    let mark = if *scoped_ingress == LoopScratch::None {
                        self.round_mark(condition, step, body)
                    } else {
                        Round::default()
                    };
                    let marked = mark.arrays.clone();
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
                    self.end_round(mark)?;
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
                    self.leave_rounds(marked)?;
                }
                Instruction::ForEach(array_index, counter_index, element_index, array, body) => {
                    let token = self.expression(array)?;
                    let length = self.array_size(token)?;
                    self.store_local(*array_index, token)?;
                    let zero = constant(self.builder, 0);
                    self.store_local(*counter_index, zero)?;
                    let mark = self.round_mark(&Guest::Int(0), &[], body);
                    let marked = mark.arrays.clone();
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
                    self.end_round(mark)?;
                    self.builder.ins().jump(header, &[]);
                    self.builder.seal_block(header);
                    self.builder.switch_to_block(exit);
                    self.builder.seal_block(exit);
                    self.leave_rounds(marked)?;
                }
                Instruction::Loop(body, _) => {
                    let mark = self.round_mark(&Guest::Int(1), &[], body);
                    let header = self.builder.create_block();
                    let exit = self.builder.create_block();
                    let marked = mark.arrays.clone();
                    let round_end = mark.frees().then(|| self.builder.create_block());
                    self.builder.ins().jump(header, &[]);
                    self.builder.switch_to_block(header);
                    self.breaks.push(exit);
                    self.continues.push(round_end.unwrap_or(header));
                    let terminated = self.statements(body)?;
                    self.breaks.pop();
                    self.continues.pop();
                    if !terminated {
                        self.builder.ins().jump(round_end.unwrap_or(header), &[]);
                    }
                    if let Some(round_end) = round_end {
                        self.builder.switch_to_block(round_end);
                        self.builder.seal_block(round_end);
                        self.end_round(mark)?;
                        self.builder.ins().jump(header, &[]);
                    }
                    self.builder.seal_block(header);
                    self.builder.switch_to_block(exit);
                    self.builder.seal_block(exit);
                    self.leave_rounds(marked)?;
                    if position + 1 == code.len() && !loop_can_exit(body) {
                        self.builder.ins().jump(self.fail, &[]);
                        return Ok(true);
                    }
                }
                Instruction::Break => {
                    self.finish_loop_exit(false)?;
                    return Ok(true);
                }
                Instruction::Try(body, slot, catch) => {
                    if self.lower_try(body, *slot, catch)? {
                        return Ok(true);
                    }
                }
                Instruction::Protect(body, kind, value, cleanup, finally) => {
                    if self.lower_protect(body, *kind, *value, cleanup, *finally)? {
                        return Ok(true);
                    }
                }
                Instruction::SetField(class, field, ty, receiver, rhs, moved) => {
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
                        (!moved).then_some((current, region, token))
                    } else {
                        None
                    };
                    let setter = if matches!(ty, Ty::Int | Ty::Double | Ty::Bool | Ty::Enum(_)) {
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
                        self.drop_array(old, region, token)?;
                    }
                }
                Instruction::DropArray(old) => {
                    let old = self.expression(old)?;
                    let (region, token) = self.writable_array(old)?;
                    self.drop_array(old, region, token)?;
                }
                // An unused popped element needs no Option record.
                Instruction::Eval(Guest::ArrayPop(_, array)) => {
                    self.pop_element(array)?;
                }
                Instruction::Eval(expr) => {
                    self.expression(expr)?;
                }
                Instruction::Throw(error) => {
                    let error = self.expression(error)?;
                    self.throw(error);
                    return Ok(true);
                }
                Instruction::Raise(error) => {
                    let error = self.expression(error)?;
                    self.raise(error);
                    return Ok(true);
                }
                Instruction::Continue => {
                    self.finish_loop_exit(true)?;
                    return Ok(true);
                }
                Instruction::Panic(error) => {
                    let value = self.expression(error)?;
                    self.panic_with(error, value);
                    return Ok(true);
                }
                Instruction::Return(value) => {
                    if matches!(self.locals, LocalStorage::Root(..)) {
                        return Err("E_NOMINAL_NESTED_RETURN".into());
                    }
                    let value = match value {
                        Some(value) => Some(self.expression(value)?),
                        None => None,
                    };
                    self.finish_return(value)?;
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
        | Guest::ArrayView(value)
        | Guest::TextLength(value)
        | Guest::TextCodepoints(value)
        | Guest::SumTest(_, _, value)
        | Guest::SumUnwrap(_, _, value)
        | Guest::Print(_, _, _, value)
        | Guest::ToText(_, value)
        | Guest::InterfaceCast(value)
        | Guest::Await(_, value)
        | Guest::ArrayPop(_, value) => collect_expr(value, texts, calls),
        Guest::Binary(_, left, right)
        | Guest::Row(left, right)
        | Guest::ArrayGet(left, right)
        | Guest::ArrayGetCopy(_, left, right)
        | Guest::ProductIndex(_, _, left, right)
        | Guest::ArrayAdd(left, right, _)
        | Guest::FlatArrayAdd(_, left, right)
        | Guest::StartsWith(left, right)
        | Guest::TextContains(left, right)
        | Guest::TextSplit(left, right) => {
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
        Guest::StateGuard(body, value)
        | Guest::ActorInline(body, value)
        | Guest::Block(body, value) => {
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
        Guest::TrapFlat(_, value) => {
            control::absence_text(texts);
            collect_expr(value, texts, calls);
        }
        Guest::TrapAwait(_, value) | Guest::TrapCall(_, _, value) => {
            control::error_texts(texts);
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
        Guest::HeldAwait(future, _, targets) => {
            calls.extend(targets.iter().map(|(_, function, _)| *function));
            collect_expr(future, texts, calls);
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
        Guest::InterfaceCall(targets, receiver, args) => {
            calls.extend(targets.list().into_iter().map(|(_, function)| function));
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
        Guest::Int(_) | Guest::Local(_) | Guest::Viewed(_) | Guest::Process(_) => {}
    }
}
fn collect_code(code: &[Instruction], texts: &mut BTreeMap<String, ()>, calls: &mut Vec<usize>) {
    for instruction in code {
        match instruction {
            Instruction::Let(_, expr)
            | Instruction::Set(_, expr)
            | Instruction::Eval(expr)
            | Instruction::DropArray(expr)
            | Instruction::Return(Some(expr))
            | Instruction::Panic(expr)
            | Instruction::Raise(expr)
            | Instruction::Throw(expr) => collect_expr(expr, texts, calls),
            Instruction::If(condition, yes, no) => {
                collect_expr(condition, texts, calls);
                collect_code(yes, texts, calls);
                collect_code(no, texts, calls);
            }
            Instruction::Loop(body, _) => collect_code(body, texts, calls),
            Instruction::Break | Instruction::Continue | Instruction::Cover(..) => {}
            Instruction::Protect(body, _, _, cleanup, _) => {
                collect_code(body, texts, calls);
                collect_code(cleanup, texts, calls);
            }
            Instruction::Try(body, _failure_slot, catch) => {
                control::error_texts(texts);
                collect_code(body, texts, calls);
                collect_code(catch, texts, calls);
            }
            Instruction::ForEach(_, _, _, array, body) => {
                collect_expr(array, texts, calls);
                collect_code(body, texts, calls);
            }
            Instruction::SetField(_, _, _, receiver, value, _) => {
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
fn recursive_functions(edges: &[Vec<usize>]) -> BTreeSet<usize> {
    // Drop functions until each one left still calls another one left. Most
    // programs have none, so the search below only sees real candidates.
    let mut callers = vec![Vec::new(); edges.len()];
    let mut remaining = edges.iter().map(Vec::len).collect::<Vec<_>>();
    for (caller, targets) in edges.iter().enumerate() {
        for target in targets {
            callers[*target].push(caller);
        }
    }
    let mut ready = (0..edges.len())
        .filter(|index| remaining[*index] == 0)
        .collect::<Vec<_>>();
    while let Some(index) = ready.pop() {
        for caller in &callers[index] {
            remaining[*caller] -= 1;
            if remaining[*caller] == 0 {
                ready.push(*caller);
            }
        }
    }
    (0..edges.len())
        .filter(|index| {
            let mut pending = edges[*index].clone();
            let mut seen = BTreeSet::new();
            while let Some(next) = pending.pop() {
                if next == *index {
                    return true;
                }
                if remaining[next] > 0 && seen.insert(next) {
                    pending.extend(edges[next].iter().copied());
                }
            }
            false
        })
        .collect()
}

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
    let counters = graph.counters(module, &mut ctx);
    let row = counters.row(&function.body);
    let mut fbctx = FunctionBuilderContext::new();
    let mut builder = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = builder.create_block();
    let fail = builder.create_block();
    let exception = builder.create_block();
    let raised = builder.create_block();
    builder.append_block_param(exception, I64);
    builder.append_block_param(raised, I64);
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
    let (bounded, frame_check) = Lower::bounded_depth(&mut builder, depth);
    // A call past the limit never enters the function.
    let refused = match counters {
        Counters::Calls(..) => builder.create_block(),
        _ => fail,
    };
    guard(&mut builder, bounded, refused);
    counters.call(&mut builder, row, CallEvent::Entered);
    for (position, value) in parameters.into_iter().enumerate() {
        builder.def_var(locals[position], value);
    }
    let array_exit = match array_context {
        Some(context)
            if graph.prepared[index].is_none()
                && graph.lifetimes.call_frees(graph.program, index) =>
        {
            let mark = array_mark(&mut builder, context);
            Some((builder.create_block(), (context, mark)))
        }
        _ => None,
    };
    let array_exit_imports = imports.arrays;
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
        array_frame: Some(ArrayFrame {
            program: graph.program,
            lifetimes: graph.lifetimes,
            handles: graph.handles,
            function: index,
            exit: array_exit.map(|(exit, _)| exit),
        }),
        actor_heap: None,
        counters,
        row,
        entered: row,
        statement: Default::default(),
        frames: Default::default(),
        depth,
        breaks: Vec::new(),
        continues: Vec::new(),
        fail,
        exception: Some(exception),
        raised: Some(raised),
        protects: Vec::new(),
    };
    if graph.prepared[index].is_some() {
        let split = last_print(&function.body).ok_or("E_HTTP_STDIO_PREPARE")?;
        let Instruction::Eval(Guest::Print(_, _, _, value)) = &function.body[split] else {
            return Err("E_HTTP_STDIO_PREPARE".into());
        };
        let early = "E_HTTP_STDIO_PREPARE_EARLY_RETURN";
        let prepared = lower.block(&function.body[..split], value, early)?;
        // The caller prints the value, so a counted return is counted first.
        lower.statements(&function.body[split + 1..function.body.len() - 1])?;
        let success = lower.builder.ins().iconst(I32, 0);
        lower.builder.ins().return_(&[prepared, success]);
    } else if !lower.statements(&function.body)? {
        return Err("E_NOMINAL_MISSING_NATIVE_RETURN".into());
    }
    let brief = lower.frames.brief();
    if let Some((exit, (context, mark))) = array_exit {
        let arrays = array_exit_imports.as_ref().ok_or("E_NOMINAL_ARRAY_ABI")?;
        let value = builder.append_block_param(exit, I64);
        builder.switch_to_block(exit);
        builder.seal_block(exit);
        release_arrays_to(&mut builder, arrays, context, mark);
        restore_freed(&mut builder, context, mark.freed);
        let success = builder.ins().iconst(I32, 0);
        builder.ins().return_(&[value, success]);
    }
    builder.switch_to_block(fail);
    builder.seal_block(fail);
    counters.call(&mut builder, row, CallEvent::Exceptional);
    if refused != fail {
        let done = builder.create_block();
        builder.ins().jump(done, &[]);
        builder.switch_to_block(refused);
        builder.seal_block(refused);
        builder.ins().jump(done, &[]);
        builder.switch_to_block(done);
        builder.seal_block(done);
    }
    let zero = constant(&mut builder, 0);
    let failure = builder.ins().iconst(I32, 1);
    builder.ins().return_(&[zero, failure]);
    for (block, status) in [
        (exception, control::CALL_THROWN),
        (raised, control::CALL_RAISED),
    ] {
        builder.switch_to_block(block);
        builder.seal_block(block);
        counters.call(&mut builder, row, CallEvent::Exceptional);
        let error = builder.block_params(block)[0];
        if let Some((_, (context, mark))) = array_exit {
            let arrays = array_exit_imports.as_ref().ok_or("E_NOMINAL_ARRAY_ABI")?;
            release_arrays_to(&mut builder, arrays, context, mark);
            restore_freed(&mut builder, context, mark.freed);
        }
        let status = builder.ins().iconst(I32, status);
        builder.ins().return_(&[error, status]);
    }
    frame_check.complete(builder.func, brief);
    builder.finalize(module.target_config());
    module
        .define_function(function_id, &mut ctx)
        .map_err(|e| e.to_string())
}

/// Drops every array made since the mark. Its regions stay open for the next.
fn drop_arrays_to(
    builder: &mut FunctionBuilder<'_>,
    arrays: &ArrayImports<FuncRef>,
    context: Value,
    array_mark: Value,
) {
    let header = builder.create_block();
    let drop_block = builder.create_block();
    let dropped = builder.create_block();
    builder.ins().jump(header, &[]);
    builder.switch_to_block(header);
    let count = builder
        .ins()
        .load(I64, MemFlagsData::new(), context, ARRAY_COUNT);
    let pending = builder
        .ins()
        .icmp(IntCC::UnsignedGreaterThan, count, array_mark);
    builder.ins().brif(pending, drop_block, &[], dropped, &[]);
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
    builder.switch_to_block(dropped);
    builder.seal_block(dropped);
    // Some of the free slots may be above the count now.
    hide_freed(builder, context);
}
fn retire_arrays_to(
    builder: &mut FunctionBuilder<'_>,
    arrays: &ArrayImports<FuncRef>,
    context: Value,
    array_mark: Value,
    region_mark: Value,
) {
    drop_arrays_to(builder, arrays, context, array_mark);
    // Free every opened native region, including an empty last region
    // whose subsequent array allocation failed.
    let regions = builder.create_block();
    let close = builder.create_block();
    let end = builder.create_block();
    builder.ins().jump(regions, &[]);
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

/// The array slots in use. Until the mark is left, a new array gets a slot above
/// them, also if one below is free. So going back to the mark frees it.
fn array_mark(builder: &mut FunctionBuilder<'_>, context: Value) -> ArrayMark {
    let count = builder
        .ins()
        .load(I64, MemFlagsData::new(), context, ARRAY_COUNT);
    let freed = hide_freed(builder, context);
    ArrayMark { count, freed }
}
/// Empties the list of free slots, and returns what it was. One that is not in
/// use stays so.
fn hide_freed(builder: &mut FunctionBuilder<'_>, context: Value) -> Value {
    let freed = builder
        .ins()
        .load(I64, MemFlagsData::new(), context, ARRAY_FREED);
    let empty = builder.ins().sshr_imm_s(freed, 63);
    restore_freed(builder, context, empty);
    freed
}
fn restore_freed(builder: &mut FunctionBuilder<'_>, context: Value, freed: Value) {
    builder
        .ins()
        .store(MemFlagsData::new(), freed, context, ARRAY_FREED);
}
/// What the end of a round needs to find the arrays that the loop made. They take
/// slots that are free already, so a loop that runs again and again needs no more.
fn young_arrays(
    builder: &mut FunctionBuilder<'_>,
    context: Value,
    kept: Vec<KeptObject>,
) -> RoundArrays {
    let flags = MemFlagsData::new;
    let count = builder.ins().load(I64, flags(), context, ARRAY_COUNT);
    let freed = builder.ins().load(I64, flags(), context, ARRAY_FREED);
    let generation = builder.ins().load(I64, flags(), context, ARRAY_GENERATION);
    // Without a generation left to hand out, the arrays stay until the end.
    let first = builder.ins().iadd_imm_s(generation, 1);
    let limit = constant(builder, ARRAY_GENERATION_LIMIT);
    let next = lower_of(builder, first, limit);
    builder
        .ins()
        .store(flags(), next, context, ARRAY_GENERATION);
    // The lowest slot that is free now, or else the next new one.
    let walk = builder.create_block();
    let listed = builder.append_block_param(walk, I64);
    let lowest = builder.append_block_param(walk, I64);
    let look = builder.create_block();
    let done = builder.create_block();
    builder.ins().jump(walk, &[freed.into(), count.into()]);
    builder.switch_to_block(walk);
    let any = builder
        .ins()
        .icmp_imm_s(IntCC::SignedGreaterThan, listed, 0);
    builder.ins().brif(any, look, &[], done, &[]);
    builder.switch_to_block(look);
    builder.seal_block(look);
    let slot = builder.ins().iadd_imm_s(listed, -1);
    let low = lower_of(builder, lowest, slot);
    let address = indexed_address(builder, context, ARRAY_GENERATIONS, slot);
    let rest = builder.ins().load(I64, flags(), address, 0);
    builder.ins().jump(walk, &[rest.into(), low.into()]);
    builder.seal_block(walk);
    builder.switch_to_block(done);
    builder.seal_block(done);
    RoundArrays::Younger {
        first,
        low: lowest,
        kept,
    }
}
fn lower_of(builder: &mut FunctionBuilder<'_>, a: Value, b: Value) -> Value {
    let less = builder.ins().icmp(IntCC::UnsignedLessThan, a, b);
    builder.ins().select(less, a, b)
}
/// Frees every array made since the mark. The caller has shown that none can be
/// reached any more. The next arrays get a new generation, so a handle that
/// survived by mistake is refused instead of naming one of them.
fn release_arrays_to(
    builder: &mut FunctionBuilder<'_>,
    arrays: &ArrayImports<FuncRef>,
    context: Value,
    mark: ArrayMark,
) {
    let release = builder.create_block();
    let done = builder.create_block();
    let count = builder
        .ins()
        .load(I64, MemFlagsData::new(), context, ARRAY_COUNT);
    let generation = builder
        .ins()
        .load(I64, MemFlagsData::new(), context, ARRAY_GENERATION);
    let grown = builder
        .ins()
        .icmp(IntCC::UnsignedGreaterThan, count, mark.count);
    // Without a generation left to hand out, the arrays stay until the end.
    let renewable =
        builder
            .ins()
            .icmp_imm_s(IntCC::UnsignedLessThan, generation, ARRAY_GENERATION_LIMIT);
    let release_now = builder.ins().band(grown, renewable);
    builder.ins().brif(release_now, release, &[], done, &[]);
    builder.switch_to_block(release);
    builder.seal_block(release);
    drop_arrays_to(builder, arrays, context, mark.count);
    let next = builder.ins().iadd_imm_s(generation, 1);
    builder
        .ins()
        .store(MemFlagsData::new(), next, context, ARRAY_GENERATION);
    builder.ins().jump(done, &[]);
    builder.switch_to_block(done);
    builder.seal_block(done);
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
    init_array_context_for(builder, context, ROOT_ARRAY_LIMIT);
}
/// The same for tables with room for `limit` arrays.
fn init_array_context_for(builder: &mut FunctionBuilder<'_>, context: Value, limit: i64) {
    let limit = constant(builder, limit);
    builder
        .ins()
        .store(MemFlagsData::new(), limit, context, ARRAY_LIMIT);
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
        ARRAY_SCRATCH_GENERATION,
        ARRAY_FREED,
        ARRAY_MARK_FREED,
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
    counters: Counters<'_, cranelift_module::DataId>,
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
    probes::start(module, &mut builder, refs.probes, counters);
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
    let depth = control::entry_depth(&mut builder, &refs, 0);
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
        Instruction::If(_, yes, no)
        | Instruction::Try(yes, _, no)
        | Instruction::Protect(yes, _, _, no, _) => direct_output(yes) || direct_output(no),
        Instruction::For(init, _, step, body, _) => {
            direct_output(init) || direct_output(step) || direct_output(body)
        }
        Instruction::ForEach(_, _, _, _, body) | Instruction::Loop(body, _) => direct_output(body),
        _ => false,
    })
}

/// `threads` is for an object with variables of each thread.
fn object_module(threads: bool) -> Result<ObjectModule, String> {
    let mut flags = settings::builder();
    flags.set("is_pic", "true").map_err(|e| e.to_string())?;
    if threads {
        let model = if cfg!(target_os = "macos") {
            "macho"
        } else {
            "elf_gd"
        };
        flags.set("tls_model", model).map_err(|e| e.to_string())?;
    }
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
    emit_with(program, |_| Ok(Counters::Refused))
}

/// The object of a program from `parse_covered`. Site `i` is counter `order[i]`.
#[allow(dead_code)] // used by the CLI, not the library build
pub(crate) fn emit_covered(program: &Program, order: &[u32]) -> Result<Vec<u8>, String> {
    emit_with(program, |module| {
        let name = crate::linked_native::COVERAGE_COUNTERS;
        let block = crate::linked_native::counter_block(module, name, order.len())?;
        Ok(Counters::At(block, order))
    })
}

/// The object of a program from `parse_covered` that counts calls instead of
/// sites: `atto_prof_calls_v1[row * 3 + event]`, for the `rows` functions of `sites`.
#[allow(dead_code)] // used by the CLI, not the library build
pub(crate) fn emit_profiled(
    program: &Program,
    rows: usize,
    sites: &[CallSite],
) -> Result<Vec<u8>, String> {
    emit_with(program, |module| {
        let counters = rows * 3;
        let block = crate::linked_native::counter_block(module, "atto_prof_calls_v1", counters)?;
        Ok(Counters::Calls(block, sites))
    })
}

/// The object of a program from `parse_covered` whose spawns, sends and failures
/// tell the runtime their statement: site `i` is `rows[i]` in the list named `digest`.
#[allow(dead_code)] // used by the CLI, not the library build
pub(crate) fn emit_actor_sites(
    program: &Program,
    digest: [u8; 32],
    rows: &[SiteRow],
    says: Says,
) -> Result<Vec<u8>, String> {
    emit_with(program, |module| {
        let name = "atto_source_mail_sites_v1";
        let list = module
            .declare_data(name, Linkage::Local, false, false)
            .map_err(|e| e.to_string())?;
        let mut data = DataDescription::new();
        data.define(digest.into());
        module.define_data(list, &data).map_err(|e| e.to_string())?;
        Ok(Counters::Sites(list, rows, says))
    })
}

/// The program with what `add` puts next to it, and with the hooks of a fuzzer if it is for
/// one (docs/FUZZ_OBJECT_V1.md).
#[allow(dead_code)] // used by the CLI, not the library build
pub(crate) fn emit_hooked(
    program: &Program,
    coverage: bool,
    arrays: bool,
    add: impl FnOnce(&mut dyn Module) -> Result<(), String>,
) -> Result<Vec<u8>, String> {
    let (mut module, _) = build(program, false, |module| {
        if coverage {
            module.cover()?;
        }
        if arrays {
            module.watch_arrays()?;
        }
        Ok(Counters::Refused)
    })?;
    add(&mut module)?;
    module.close()?;
    module.finish().emit().map_err(|e| e.to_string())
}

/// The object of a program from `parse_covered` that a debugger can stop at each
/// statement while it runs (docs/LIVE_BREAKPOINTS.md).
#[allow(dead_code)] // used by the CLI, not the library build
pub(crate) fn emit_probed(program: &Program, table: &ProbeTable) -> Result<Vec<u8>, String> {
    finish(program, true, |module| {
        let places = probes::define(module, table)?;
        Ok(Counters::Probes(places, &table.rows))
    })
}

/// The same object without its counters: exactly the bytes of the plain program.
#[allow(dead_code)] // used by the CLI, not the library build
pub(crate) fn emit_uncounted(program: &Program) -> Result<Vec<u8>, String> {
    emit_with(program, |_| Ok(Counters::Skipped))
}

/// One line for the code outside the actors and one for each actor type: its
/// name and the SHA-256 of its code, as in `atto_source_mail_code_v1`.
#[allow(dead_code)] // used by the CLI, not the library build
pub(crate) fn actor_code(program: &Program) -> Result<String, String> {
    let (_, code) = build(program, false, |_| Ok(Counters::Refused))?;
    Ok(code
        .ok_or("E_ACTOR_CODE: the program has no general actors")?
        .to_string())
}

fn emit_with<'a>(
    program: &Program,
    counters: impl FnOnce(&mut ObjectModule) -> Result<Counters<'a, cranelift_module::DataId>, String>,
) -> Result<Vec<u8>, String> {
    finish(program, false, counters)
}
fn finish<'a>(
    program: &Program,
    threads: bool,
    counters: impl FnOnce(&mut ObjectModule) -> Result<Counters<'a, cranelift_module::DataId>, String>,
) -> Result<Vec<u8>, String> {
    if program.uses_durable_calls {
        return Err(
            "E_EVENT_SOURCED_CALL: this kind of object cannot have event-sourced actors so far"
                .into(),
        );
    }
    let (mut module, _) = build(program, threads, counters)?;
    module.close()?;
    module.finish().emit().map_err(|e| e.to_string())
}

fn build<'a>(
    program: &Program,
    threads: bool,
    counters: impl FnOnce(&mut ObjectModule) -> Result<Counters<'a, cranelift_module::DataId>, String>,
) -> Result<(ObjectModule, Option<actor_code::ActorCode>), String> {
    let mut module = object_module(threads)?;
    if !program.mail_actors.is_empty() {
        module.record();
    }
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
    if !program.tasks.is_empty() || program.uses_cli {
        control::error_texts(&mut literals);
        literals.extend(program.errors.iter().map(|(_, name)| (name.clone(), ())));
    }
    pending.extend(program.threads.iter().map(|thread| thread.function));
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
    let counters = counters(&mut module)?;
    if hosted && !program.uses_cli && matches!(counters, Counters::Calls(..)) {
        return Err("E_PROFILE_UNSUPPORTED: HTTP programs".into());
    }
    if hosted && !program.uses_cli && matches!(counters, Counters::Probes(..)) {
        return Err("E_DEBUG_UNSUPPORTED: HTTP programs".into());
    }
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
    let handles = array_lifetime::ArrayLifetimes::new(program, array_lifetime::Kind::Handles);
    let rounds = handles.tables(program);
    let mut imports = Imports::declare(&mut module, program, operations.as_ref(), rounds)?;
    if let (Counters::Sites(_, _, says), Some(mail)) = (counters, &mut imports.mail) {
        mail.declare_sites(&mut module, says)?;
    }
    if let Counters::Probes(..) = counters {
        imports.probes = Some(probes::Hooks::declare(
            &mut module,
            counters,
            imports.cli.is_some(),
        )?);
    }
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
                (
                    declare(
                        &mut module,
                        &format!("atto_task_prepare_{index}"),
                        Linkage::Local,
                        2,
                        &[I32],
                    )?,
                    task.handed,
                ),
            );
        }
    }
    let layouts = actor_v2::declare_layouts(&mut module, program)?;
    let threads = thread::declare_descriptors(&mut module, program)?;
    let array_access = if imports.v2.is_some() {
        let access = AccessIds::declare(&mut module)?;
        access.emit(&mut module, &imports)?;
        Some(access)
    } else {
        None
    };
    let recursive = recursive_functions(&edges);
    let lifetimes = array_lifetime::ArrayLifetimes::new(program, array_lifetime::Kind::Arrays);
    let graph = FunctionGraph {
        program,
        edges: &edges,
        lifetimes: &lifetimes,
        handles: &handles,
        ids: &ids,
        prepared: &prepared_outputs,
        serve: &serve_callbacks,
        inline: &inline_outputs,
        recursive: &recursive,
        tasks: &task_ids,
        task_v2_prepare: &task_v2_prepare,
        layouts: &layouts,
        threads: &threads,
        array_access,
        counters,
    };
    for (index, function) in program.functions.iter().enumerate() {
        if ids[index].is_some() {
            emit_function(&mut module, &imports, &graph, index, function, &texts)
                .map_err(|error| format!("{error} in native callable {index}"))?;
        }
    }
    let mut code = None;
    if hosted {
        http_program::emit_entries(&mut module, &imports, &graph, program, &texts)?;
        thread::emit_entries(&mut module, &imports, &graph)?;
        if !program.mail_actors.is_empty() {
            mail::emit_descriptors(&mut module, &graph, program)?;
            code = Some(mail::emit_code(&mut module, program)?);
        }
    } else {
        emit_wrapper(
            &mut module,
            &imports,
            ids[program.entry].ok_or("E_NOMINAL_ENTRY")?,
            counters,
        )?;
    }
    Ok((module, code))
}
