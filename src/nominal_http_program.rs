//! Native source-supervisor and stateless HTTP continuation entries. The
//! shared transport runtime alone owns socket readiness and wake admission.
//! Root and actor continuation PCs represent compiled guest control flow.
use super::array_lifetime::{RECORDS, RoundFrees, TEXT};
use super::resume_check::{self, Machine, Site};
use super::*;
use crate::nominal_frontend::{
    ActorSignature, CliOp, HttpOp, NioOp, SELECT_RESULT_SCHEMA, TrapLayers,
};

const ROOT_FAILED: i64 = 0;
const ROOT_SUSPENDED: i64 = 1;
const ROOT_COMPLETED: i64 = 2;
const ROOT_THROWN: i64 = 3;
const ROOT_RAISED: i64 = 4;
const AWAIT_READY: i64 = 1;
const AWAIT_PARKED: i64 = 2;
const AWAIT_THROW: i64 = 3;
const LOCAL_ALIGNMENT: i64 = 8;
const MAX_RESUME_POINTS: usize = 2048;
/// Each `select` of a function has a word in its frame, which keeps its turns fair.
const MAX_SELECTS: i32 = 256;
/// No handle has this value, so a run that used one would fail at once.
const UNSET_LOCAL: i64 = 0x7eee_dead_0000_0000;

struct ResumeTable {
    blocks: Vec<(i64, Block)>,
    /// Where a cancelled frame goes instead of a resume block.
    cancels: Vec<(Block, Block)>,
    /// What the check of the finished function needs to know about each point.
    sites: Vec<Site>,
    selects: i32,
}
impl ResumeTable {
    fn new() -> Self {
        Self {
            blocks: Vec::new(),
            cancels: Vec::new(),
            sites: Vec::new(),
            selects: 0,
        }
    }
    /// Notes the request that may suspend at `resume`, and the status that the
    /// code compares, or none for a request that always suspends.
    fn requested(&mut self, resume: Block, answer: Value, tested: Option<Value>) {
        if let Some((pc, _)) = self.blocks.iter().find(|(_, block)| *block == resume) {
            self.sites.push(Site {
                pc: *pc,
                resume,
                answer,
                tested,
            });
        }
    }
    fn select(&mut self) -> Result<i32, String> {
        if self.selects == MAX_SELECTS {
            return Err("E_SELECT_LIMIT: a function can have at most 256 selects".into());
        }
        self.selects += 1;
        Ok(self.selects - 1)
    }
    fn add(&mut self, builder: &mut FunctionBuilder<'_>) -> Result<(i64, Block), String> {
        if self.blocks.len() == MAX_RESUME_POINTS {
            return Err("E_HTTP_RESUME_POINT_LIMIT".into());
        }
        let pc = self.blocks.len() as i64 + 1;
        let block = builder.create_block();
        self.blocks.push((pc, block));
        Ok((pc, block))
    }
    fn dispatch(
        self,
        builder: &mut FunctionBuilder<'_>,
        dispatch: Block,
        initial: Block,
        pc: Value,
        cancelled: Option<Value>,
        fail: Block,
    ) -> Result<Machine, String> {
        if self.sites.len() != self.blocks.len() {
            return Err("E_RESUME_CHECK: a resume point has no request".into());
        }
        let machine = Machine {
            pc,
            dispatch,
            start: initial,
            fail,
            cancelled,
            cancels: self.cancels.clone(),
            sites: self.sites,
            storage: None,
            given: Vec::new(),
            unset: Vec::new(),
            suspended: None,
            slot_calls: None,
        };
        builder.switch_to_block(dispatch);
        builder.seal_block(dispatch);
        if let Some(cancelled) = cancelled {
            let normal = builder.create_block();
            let cancel = builder.create_block();
            builder.ins().brif(cancelled, cancel, &[], normal, &[]);
            builder.switch_to_block(cancel);
            builder.seal_block(cancel);
            for (resume, target) in &self.cancels {
                let Some((point, _)) = self.blocks.iter().find(|(_, block)| block == resume) else {
                    continue;
                };
                let next = builder.create_block();
                let selected = builder.ins().icmp_imm_s(IntCC::Equal, pc, *point);
                builder.ins().brif(selected, *target, &[], next, &[]);
                builder.switch_to_block(next);
                builder.seal_block(next);
            }
            builder.ins().jump(fail, &[]);
            builder.switch_to_block(normal);
            builder.seal_block(normal);
        }
        for (_, target) in &self.cancels {
            builder.seal_block(*target);
        }
        let mut options = Vec::with_capacity(self.blocks.len() + 1);
        options.push((0, initial));
        options.extend(self.blocks);
        for (value, block) in options {
            let next = builder.create_block();
            let selected = builder.ins().icmp_imm_s(IntCC::Equal, pc, value);
            builder.ins().brif(selected, block, &[], next, &[]);
            builder.seal_block(block);
            builder.switch_to_block(next);
            builder.seal_block(next);
        }
        builder.ins().jump(fail, &[]);
        Ok(machine)
    }
}

#[derive(Clone, Copy)]
struct RootLayout {
    bytes: i64,
    wait: i32,
    scratch: i32,
    initialized: i32,
    array_offset: Option<i32>,
    select_cursors: i32,
    /// Only with call counts: whether the frame was cancelled and is cleaning up.
    cancelled: Option<i32>,
}
/// The functions that run inside this frame: where their slots are, and how many.
type InlineSlots = BTreeMap<usize, (i32, usize)>;
/// The loops whose rounds free their text and objects: which, and where the
/// marks are. A loop is known by its place in the program.
type RoundSlots = BTreeMap<*const Instruction, (RoundFrees, i32)>;
impl RootLayout {
    /// Completes what the check needs to know about a frame of this layout.
    /// `prepared`: a callback started the array context before the first entry.
    fn checked(&self, mut machine: Machine, storage: Value, prepared: bool) -> Machine {
        machine.storage = Some(storage);
        // The runtime hands out zeroed storage. Only these words rely on it.
        let cursors_end = self.array_offset.map_or(self.bytes, i64::from);
        machine.given.push(i64::from(self.scratch)..cursors_end);
        if let (true, Some(arrays)) = (prepared, self.array_offset) {
            let started = ARRAY_CONTEXT_START.into_iter().chain([ARRAY_LIMIT]);
            let started = started.map(|at| i64::from(arrays) + i64::from(at));
            machine.given.extend(started.map(|at| at..at + 8));
        }
        machine.suspended = Some(ROOT_SUSPENDED);
        machine
    }
    fn for_function(
        function: &Function,
        arrays: bool,
        program: &Program,
        graph: &FunctionGraph<'_>,
    ) -> Result<(Self, InlineSlots, RoundSlots), String> {
        let mut inline_offsets = BTreeMap::new();
        let mut inline = graph.inline.clone();
        if program.uses_cli {
            inline.extend(
                program
                    .functions
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| f.suspends && f.actor.is_none())
                    .map(|(i, _)| i),
            );
        }
        // Only what this frame can call needs room in it. Otherwise every actor
        // would hold slots for main, and a change there would change them all.
        let reached = graph.reached(function);
        inline.retain(|index| reached.contains(index));
        // A round may end after a suspension, so its marks are in the frame. Those
        // of a function that calls itself are saved with its other slots.
        let mut rounds = RoundSlots::new();
        let mut mark = |function, mut words: usize, offset: i32| {
            for (at, frees) in graph.handles.rounds(program, function) {
                let slot = i32::try_from(words * 8).map_err(|e| e.to_string())?;
                let slot = offset
                    .checked_add(slot)
                    .ok_or("E_HTTP_ROOT_ROUND_STORAGE")?;
                rounds.insert(std::ptr::from_ref(at), (frees, slot));
                words += 2;
            }
            Ok::<_, String>(words)
        };
        let words = mark(function, function.locals, 0)?;
        let mut locals = i32::try_from(words * 8).map_err(|e| e.to_string())?;
        for index in &inline {
            let helper = &program.functions[*index];
            let words = mark(helper, helper.locals + FRAME_EXTRA_WORDS, locals)?;
            inline_offsets.insert(*index, (locals, words));
            locals = i32::try_from(words * 8)
                .ok()
                .and_then(|bytes| locals.checked_add(bytes))
                .ok_or("E_HTTP_ROOT_INLINE_STORAGE")?;
        }
        let counted = program.uses_cleanup && matches!(graph.counters, Counters::Calls(..));
        let select_cursors = locals + if counted { 32 } else { 24 };
        let array_offset = select_cursors + if program.uses_cli { MAX_SELECTS * 8 } else { 0 };
        Ok((
            Self {
                bytes: i64::from(array_offset + if arrays { ARRAY_CONTEXT_BYTES } else { 0 }),
                wait: locals,
                scratch: locals + 8,
                initialized: locals + 16,
                array_offset: arrays.then_some(array_offset),
                select_cursors,
                cancelled: counted.then_some(locals + 24),
            },
            inline_offsets,
            rounds,
        ))
    }
}

pub(super) fn begin_array_scratch(builder: &mut FunctionBuilder<'_>, context: Value, fail: Block) {
    let active = builder
        .ins()
        .load(I64, MemFlagsData::new(), context, ARRAY_SCRATCH_ACTIVE);
    zero_guard(builder, active, fail);
    let count = builder
        .ins()
        .load(I64, MemFlagsData::new(), context, ARRAY_COUNT);
    let opened = builder
        .ins()
        .load(I64, MemFlagsData::new(), context, REGION_COUNT);
    builder
        .ins()
        .store(MemFlagsData::new(), count, context, ARRAY_MARK_COUNT);
    builder
        .ins()
        .store(MemFlagsData::new(), opened, context, ARRAY_MARK_REGIONS);
    let freed = hide_freed(builder, context);
    builder
        .ins()
        .store(MemFlagsData::new(), freed, context, ARRAY_MARK_FREED);
    let generation = builder
        .ins()
        .load(I64, MemFlagsData::new(), context, ARRAY_GENERATION);
    let admitted =
        builder
            .ins()
            .icmp_imm_s(IntCC::UnsignedLessThan, generation, ARRAY_GENERATION_LIMIT);
    guard(builder, admitted, fail);
    let next = builder.ins().iadd_imm_s(generation, 1);
    builder
        .ins()
        .store(MemFlagsData::new(), next, context, ARRAY_GENERATION);
    builder
        .ins()
        .store(MemFlagsData::new(), next, context, ARRAY_SCRATCH_GENERATION);
    let one = constant(builder, 1);
    builder
        .ins()
        .store(MemFlagsData::new(), one, context, ARRAY_SCRATCH_ACTIVE);
}
pub(super) fn end_array_scratch(
    builder: &mut FunctionBuilder<'_>,
    arrays: &ArrayImports<FuncRef>,
    context: Value,
) {
    let active = builder
        .ins()
        .load(I64, MemFlagsData::new(), context, ARRAY_SCRATCH_ACTIVE);
    let retire = builder.create_block();
    let done = builder.create_block();
    builder.ins().brif(active, retire, &[], done, &[]);
    builder.switch_to_block(retire);
    builder.seal_block(retire);
    let count = builder
        .ins()
        .load(I64, MemFlagsData::new(), context, ARRAY_MARK_COUNT);
    let opened = builder
        .ins()
        .load(I64, MemFlagsData::new(), context, ARRAY_MARK_REGIONS);
    retire_arrays_to(builder, arrays, context, count, opened);
    let freed = builder
        .ins()
        .load(I64, MemFlagsData::new(), context, ARRAY_MARK_FREED);
    restore_freed(builder, context, freed);
    let zero = constant(builder, 0);
    builder
        .ins()
        .store(MemFlagsData::new(), zero, context, ARRAY_SCRATCH_ACTIVE);
    builder.ins().jump(done, &[]);
    builder.switch_to_block(done);
    builder.seal_block(done);
}

/// A function whose body is being lowered into this frame.
struct InlineFrame {
    index: usize,
    entry: Block,
    offset: i32,
    /// Its locals, the extra slots and the marks of its loops.
    words: usize,
    /// Where each recursive call continues, in the order of their numbers.
    sites: Vec<Block>,
}
/// Slots behind a function's locals: its task scope, its result, and the
/// number of the recursive call it returns to (zero for the first call).
const FRAME_EXTRA_WORDS: usize = 3;

struct RootLower<'a, 'b, 'p> {
    lower: Lower<'a, 'b>,
    context: Value,
    storage: Value,
    layout: RootLayout,
    resumes: ResumeTable,
    program: &'p Program,
    inline_offsets: InlineSlots,
    rounds: RoundSlots,
    inline_active: Vec<InlineFrame>,
    recursive: BTreeSet<usize>,
    lane_callback: bool,
    pipe_stage: bool,
    task_result: Option<Value>,
    inline_returns: Vec<Block>,
    scratch_loop_depth: usize,
    channel_scratch_depth: usize,
    inline_scratch_bases: Vec<usize>,
}
impl RootLower<'_, '_, '_> {
    /// Counts the calls of the function that is this whole frame. The hooks of
    /// an actor are counted where they start.
    fn enter_frame(&mut self, body: &[Instruction]) -> Option<OpenCall> {
        let counters = &self.lower.counters;
        let first = body.iter().find_map(|first| counters.starts(first))?;
        if let CallSite::Hook(_) = first {
            return None;
        }
        let call = self.lower.enter_call(body);
        self.lower.row = call.as_ref().map(|call| call.row);
        call
    }
    fn leave_frame(&mut self, call: Option<OpenCall>) {
        if let Some(call) = call {
            self.lower.leave_call(call, self.cancelled());
        }
    }
    /// The body of one hook, up to the end of these statements or to the next hook.
    fn hook(&mut self, code: &[Instruction]) -> Result<bool, String> {
        let call = self.lower.enter_call(code).ok_or("E_PROFILE_INVENTORY")?;
        let outer = self.lower.row.replace(call.row);
        let ended = self.statement_list(code)?;
        self.lower.row = outer;
        if ended {
            self.lower.leave_call(call, self.cancelled());
        } else {
            let none = constant(self.lower.builder, 0);
            self.lower.return_call(Some(call), self.cancelled(), none);
        }
        Ok(ended)
    }
    /// Where the frame keeps whether it was cancelled.
    fn cancelled(&self) -> Option<(Value, i32)> {
        self.layout.cancelled.map(|offset| (self.storage, offset))
    }
    fn completed(&mut self) {
        self.lower
            .counters
            .call(self.lower.builder, self.lower.row, CallEvent::Normal);
        self.return_status(ROOT_COMPLETED);
    }
    /// Whether the rounds of this loop free what they made.
    fn mark_round(&mut self, at: &Instruction) -> bool {
        let Some((frees, slot)) = self.rounds.get(&std::ptr::from_ref(at)) else {
            return false;
        };
        let marks = self.lower.handle_marks(frees.tables);
        for (mark, offset) in marks.into_iter().zip([*slot, *slot + 8]) {
            if let Some(mark) = mark {
                let flags = MemFlagsData::new();
                self.lower
                    .builder
                    .ins()
                    .store(flags, mark, self.storage, offset);
            }
        }
        true
    }
    fn end_round(&mut self, at: &Instruction) -> Result<(), String> {
        let Some((frees, slot)) = self.rounds.get(&std::ptr::from_ref(at)) else {
            return Ok(());
        };
        let marks = [(TEXT, *slot), (RECORDS, *slot + 8)].map(|(table, offset)| {
            (frees.tables & table != 0).then(|| {
                let flags = MemFlagsData::new();
                self.lower
                    .builder
                    .ins()
                    .load(I64, flags, self.storage, offset)
            })
        });
        self.lower.release_handles(marks, frees)
    }
    fn return_status(&mut self, status: i64) {
        let status = constant(self.lower.builder, status);
        self.lower.builder.ins().return_(&[status]);
    }
    fn put_wait(&mut self, value: Value) {
        self.lower
            .builder
            .ins()
            .store(MemFlagsData::new(), value, self.storage, self.layout.wait);
    }
    fn get_wait(&mut self) -> Value {
        self.lower
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), self.storage, self.layout.wait)
    }
    fn begin_scratch(&mut self) -> Result<(), String> {
        let scratch = self.lower.builder.ins().load(
            I64,
            MemFlagsData::new(),
            self.storage,
            self.layout.scratch,
        );
        zero_guard(self.lower.builder, scratch, self.lower.fail);
        let begin = if self.task_result.is_some()
            && let Some(v2) = &self.lower.imports.v2
        {
            v2.task_begin
        } else if let Some(cli) = &self.lower.imports.cli {
            cli.scratch_begin
        } else {
            self.lower
                .imports
                .http
                .as_ref()
                .ok_or("E_HTTP_ROOT_RUNTIME")?
                .request_begin
        };
        let status = call(self.lower.builder, begin, &[self.context]);
        self.lower.http_status(status);
        let active = constant(self.lower.builder, 1);
        self.lower.builder.ins().store(
            MemFlagsData::new(),
            active,
            self.storage,
            self.layout.scratch,
        );
        if let Some(context) = self.lower.array_context {
            begin_array_scratch(self.lower.builder, context, self.lower.fail);
        }
        Ok(())
    }
    /// Starts one scoped loop iteration. A suspension before the loop leaves
    /// its scratch region open, so the first iteration takes that region over
    /// instead of opening a second one. Later iterations always find it closed.
    fn enter_loop_scratch(&mut self) -> Result<(), String> {
        let active = self.lower.builder.ins().load(
            I64,
            MemFlagsData::new(),
            self.storage,
            self.layout.scratch,
        );
        let fresh = self.lower.builder.create_block();
        let ready = self.lower.builder.create_block();
        self.lower
            .builder
            .ins()
            .brif(active, ready, &[], fresh, &[]);
        self.lower.builder.switch_to_block(fresh);
        self.lower.builder.seal_block(fresh);
        self.begin_scratch()?;
        self.lower.builder.ins().jump(ready, &[]);
        self.lower.builder.switch_to_block(ready);
        self.lower.builder.seal_block(ready);
        Ok(())
    }
    fn retire_lane_arrays(&mut self) {
        if self.lane_callback
            && let (Some(context), Some(arrays)) =
                (self.lower.array_context, &self.lower.imports.arrays)
        {
            end_array_scratch(self.lower.builder, arrays, context);
        }
    }
    fn end_scratch(&mut self) -> Result<(), String> {
        if self.lane_callback {
            return Ok(());
        }
        let active = self.lower.builder.ins().load(
            I64,
            MemFlagsData::new(),
            self.storage,
            self.layout.scratch,
        );
        let retire = self.lower.builder.create_block();
        let done = self.lower.builder.create_block();
        self.lower
            .builder
            .ins()
            .brif(active, retire, &[], done, &[]);
        self.lower.builder.switch_to_block(retire);
        self.lower.builder.seal_block(retire);
        if let (Some(context), Some(arrays)) =
            (self.lower.array_context, &self.lower.imports.arrays)
        {
            let count =
                self.lower
                    .builder
                    .ins()
                    .load(I64, MemFlagsData::new(), context, ARRAY_MARK_COUNT);
            let opened = self.lower.builder.ins().load(
                I64,
                MemFlagsData::new(),
                context,
                ARRAY_MARK_REGIONS,
            );
            retire_arrays_to(self.lower.builder, arrays, context, count, opened);
            let freed =
                self.lower
                    .builder
                    .ins()
                    .load(I64, MemFlagsData::new(), context, ARRAY_MARK_FREED);
            restore_freed(self.lower.builder, context, freed);
            let zero = constant(self.lower.builder, 0);
            self.lower.builder.ins().store(
                MemFlagsData::new(),
                zero,
                context,
                ARRAY_SCRATCH_ACTIVE,
            );
        }
        let end = if self.task_result.is_some()
            && let Some(v2) = &self.lower.imports.v2
        {
            v2.task_end
        } else if let Some(cli) = &self.lower.imports.cli {
            cli.scratch_end
        } else {
            self.lower
                .imports
                .http
                .as_ref()
                .ok_or("E_HTTP_ROOT_RUNTIME")?
                .request_end
        };
        let status = call(self.lower.builder, end, &[self.context]);
        self.lower.http_status(status);
        let zero = constant(self.lower.builder, 0);
        self.lower.builder.ins().store(
            MemFlagsData::new(),
            zero,
            self.storage,
            self.layout.scratch,
        );
        self.lower.builder.ins().jump(done, &[]);
        self.lower.builder.switch_to_block(done);
        self.lower.builder.seal_block(done);
        Ok(())
    }
    fn await_stage(&mut self, status: Value, resume: Block) {
        let tested = self.lower.await_commit(status);
        self.resumes.requested(resume, status, Some(tested));
        self.wait_stage(tested, resume, true);
    }
    /// Waiting for output is not an `await`: it never ends a receive's step.
    fn output_stage(&mut self, status: Value, resume: Block) {
        self.resumes.requested(resume, status, Some(status));
        self.wait_stage(status, resume, false);
    }
    fn wait_stage(&mut self, status: Value, resume: Block, awaits: bool) {
        let ready = self
            .lower
            .builder
            .ins()
            .icmp_imm_s(IntCC::Equal, status, AWAIT_READY);
        let not_ready = self.lower.builder.create_block();
        self.lower
            .builder
            .ins()
            .brif(ready, resume, &[], not_ready, &[]);
        self.lower.builder.switch_to_block(not_ready);
        self.lower.builder.seal_block(not_ready);
        let parked = self
            .lower
            .builder
            .ins()
            .icmp_imm_s(IntCC::Equal, status, AWAIT_PARKED);
        let park = self.lower.builder.create_block();
        let rejected = self.lower.builder.create_block();
        self.lower
            .builder
            .ins()
            .brif(parked, park, &[], rejected, &[]);
        self.lower.builder.switch_to_block(park);
        self.lower.builder.seal_block(park);
        self.retire_lane_arrays();
        if awaits {
            self.lower.waits();
        }
        self.return_status(ROOT_SUSPENDED);
        self.lower.builder.switch_to_block(rejected);
        self.lower.builder.seal_block(rejected);
        self.lower.failure(control::Reason::Other);
        let thrown = self
            .lower
            .builder
            .ins()
            .icmp_imm_s(IntCC::Equal, status, AWAIT_THROW);
        let error = constant(self.lower.builder, control::HOST_FAILURE);
        let (target, args) = self.lower.edge(self.lower.exception, error);
        self.lower
            .builder
            .ins()
            .brif(thrown, target, &args, self.lower.fail, &[]);
        if self.program.uses_cleanup {
            // Cancellation passes every catch and trap, like a panic.
            let cancel = self.lower.builder.create_block();
            self.lower.builder.switch_to_block(cancel);
            self.lower.builder.ins().jump(self.lower.fail, &[]);
            self.resumes.cancels.push((resume, cancel));
        }
        // This block also has a direct runtime-dispatch predecessor. It is
        // sealed only when the complete PC table has been emitted.
        self.lower.builder.switch_to_block(resume);
    }
    fn await_value(&mut self, ty: Ty, expression: &Guest) -> Result<Value, String> {
        if let Guest::SuspCall(function, args) = expression {
            return self.await_helper(*function, args);
        }
        if let Guest::HeldAwait(future, local, calls) = expression {
            return self.start_held(future, *local, calls);
        }
        if let Guest::StreamSink(source, stages, lease, max_bytes, newline, result, option) =
            expression
        {
            return self.stream_sink(
                source, stages, *lease, *max_bytes, *newline, *result, *option,
            );
        }

        let (pc, resume) = self.resumes.add(self.lower.builder)?;
        if let Guest::Cli(CliOp::Nio(op), args) = expression {
            return self.nio_await_operation(*op, args, pc, resume, None);
        }
        if let Guest::Cli(op @ (CliOp::PipeEmit | CliOp::PipeAwaitDone(_)), args) = expression {
            let mut values = vec![];
            for arg in args {
                values.push(self.lower.expression(arg)?);
            }
            values.push(constant(self.lower.builder, pc));
            let imports = self.lower.imports.pipe.as_ref().ok_or("E_PIPE_RUNTIME")?;
            let function = if *op == CliOp::PipeEmit {
                if !self.pipe_stage {
                    return Err("E_PIPE_EMIT_CONTEXT".into());
                }
                imports.emit
            } else {
                imports.await_done
            };
            let status = call(self.lower.builder, function, &values);
            self.await_stage(status, resume);
            let imports = self.lower.imports.pipe.as_ref().unwrap();
            if let CliOp::PipeAwaitDone(schema) = op {
                return self.lower.cli_checked(
                    imports.done_result,
                    vec![],
                    *schema,
                    crate::nominal_frontend::PIPE_ERROR_SCHEMA,
                    false,
                );
            }
            let status = call(self.lower.builder, imports.emit_result, &[]);
            self.lower.cli_success(status);
            return Ok(constant(self.lower.builder, 0));
        }
        if let Guest::Cli(CliOp::StreamNext(result, option), args) = expression {
            let [lease] = args.as_slice() else {
                return Err("E_STREAM_NEXT_ARITY".into());
            };
            let lease = self.lower.expression(lease)?;
            let function = self
                .lower
                .imports
                .v2
                .as_ref()
                .ok_or("E_STREAM_RUNTIME")?
                .stream_next;
            let pc = constant(self.lower.builder, pc);
            let status = call(self.lower.builder, function, &[lease, pc]);
            self.await_stage(status, resume);
            return Ok(self.lower.cli_line_result(*result, *option)?.1);
        }
        if let Guest::Cli(CliOp::ActorAwaitSpawn, args) = expression {
            let [future] = args.as_slice() else {
                return Err("E_ACTOR_SPAWN_AWAIT_ARITY".into());
            };
            let future = self.lower.expression(future)?;
            let pc = constant(self.lower.builder, pc);
            let function = self
                .lower
                .imports
                .v2
                .as_ref()
                .ok_or("E_V2_RUNTIME")?
                .await_spawn;
            let status = call(self.lower.builder, function, &[future, pc]);
            self.await_stage(status, resume);
            let function = self
                .lower
                .imports
                .v2
                .as_ref()
                .ok_or("E_V2_RUNTIME")?
                .spawn_result;
            let out = self.lower.cli_stack(1);
            let error = self.lower.cli_stack(2);
            let status = call(self.lower.builder, function, &[out, error]);
            self.lower.receipt_status(status, error)?;
            return Ok(self
                .lower
                .builder
                .ins()
                .load(I64, MemFlagsData::new(), out, 0));
        }
        if let Guest::Cli(op @ (CliOp::ChannelRead | CliOp::ChannelWrite), args) = expression {
            let mut values = Vec::new();
            for arg in args {
                values.push(self.lower.expression(arg)?);
            }
            let pc = constant(self.lower.builder, pc);
            if *op == CliOp::ChannelWrite {
                let access = self.lower.value_access()?;
                values.push(access);
            }
            values.push(pc);
            let runtime = self.lower.imports.v2.as_ref().ok_or("E_V2_RUNTIME")?;
            let function = if *op == CliOp::ChannelRead {
                runtime.channel_read
            } else {
                runtime.channel_write
            };
            let status = call(self.lower.builder, function, &values);
            self.await_stage(status, resume);
            if let Some(probe) = self.lower.imports.channel_probe {
                let error = self.lower.cli_stack(2);
                if *op == CliOp::ChannelRead {
                    let access = self.lower.value_access()?;
                    let out = self.lower.cli_stack(1);
                    let status = call(self.lower.builder, probe.read_result, &[access, out, error]);
                    self.lower.receipt_status(status, error)?;
                    return Ok(self
                        .lower
                        .builder
                        .ins()
                        .load(I64, MemFlagsData::new(), out, 0));
                }
                let status = call(self.lower.builder, probe.write_result, &[error]);
                self.lower.receipt_status(status, error)?;
                return Ok(constant(self.lower.builder, 0));
            }
            if *op == CliOp::ChannelRead {
                let access = self.lower.value_access()?;
                let function = self.lower.imports.v2.as_ref().unwrap().channel_read_result;
                return Ok(self.lower.http_out(function, vec![access]));
            }
            let function = self.lower.imports.v2.as_ref().unwrap().channel_write_result;
            let status = call(self.lower.builder, function, &[]);
            self.lower.cli_success(status);
            return Ok(constant(self.lower.builder, 0));
        }
        if let Guest::Cli(CliOp::TaskAwait, args) = expression {
            let [future] = args.as_slice() else {
                return Err("E_TASK_AWAIT_ARITY".into());
            };
            let future = self.lower.expression(future)?;
            let pc = constant(self.lower.builder, pc);
            let function = self
                .lower
                .imports
                .task
                .as_ref()
                .ok_or("E_TASK_RUNTIME")?
                .await_task;
            let status = call(self.lower.builder, function, &[future, pc]);
            self.await_stage(status, resume);
            let out = self.lower.cli_stack(1);
            let error = self.lower.cli_stack(2);
            let status = if let Some(v2) = &self.lower.imports.v2 {
                let function = v2.task_result;
                let access = self.lower.value_access()?;
                call(self.lower.builder, function, &[access, out, error])
            } else {
                let function = self
                    .lower
                    .imports
                    .task
                    .as_ref()
                    .ok_or("E_TASK_RUNTIME")?
                    .result;
                call(self.lower.builder, function, &[out, error])
            };
            self.lower.receipt_status(status, error)?;
            return Ok(self
                .lower
                .builder
                .ins()
                .load(I64, MemFlagsData::new(), out, 0));
        }
        if let Guest::Cli(
            op @ (CliOp::ActorAwaitRequest(_)
            | CliOp::ActorAwaitRequestV2(_)
            | CliOp::ActorAwaitDone),
            args,
        ) = expression
        {
            let [value] = args.as_slice() else {
                return Err("E_GENERIC_ACTOR_AWAIT_ARITY".into());
            };
            let value = self.lower.expression(value)?;
            let runtime = self
                .lower
                .imports
                .generic_actor
                .as_ref()
                .ok_or("E_GENERIC_ACTOR_RUNTIME")?;
            let function = if matches!(op, CliOp::ActorAwaitDone) {
                runtime.await_done
            } else {
                runtime.await_request
            };
            let pc = constant(self.lower.builder, pc);
            let status = call(self.lower.builder, function, &[value, pc]);
            self.await_stage(status, resume);
            if let CliOp::ActorAwaitRequest(schema) = op {
                return self.lower.generic_request_result(*schema);
            }
            if let CliOp::ActorAwaitRequestV2(schema) = op {
                return self.lower.actor_request_result_v2(*schema);
            }
            let function = self
                .lower
                .imports
                .generic_actor
                .as_ref()
                .ok_or("E_GENERIC_ACTOR_RUNTIME")?
                .done_result;
            let error = self.lower.cli_stack(2);
            let status = call(self.lower.builder, function, &[error]);
            self.lower.receipt_status(status, error)?;
            return Ok(constant(self.lower.builder, 0));
        }
        if let Guest::Cli(op @ (CliOp::Read(..) | CliOp::Select(..)), args) = expression {
            let (result_schema, option_schema, select) = match op {
                CliOp::Read(r, o) => (*r, *o, false),
                CliOp::Select(r, o) => (*r, *o, true),
                _ => unreachable!(),
            };
            let [stream] = args.as_slice() else {
                return Err("E_CLI_READ_ARITY".into());
            };
            // What the program made before this wait can still be in use after
            // it. Only a loop that keeps nothing may free it, in `end_scratch`
            // or `end_round`.
            let stream = self.lower.expression(stream)?;
            let runtime = self.lower.imports.cli.as_ref().ok_or("E_CLI_RUNTIME")?;
            let function = if select { runtime.select } else { runtime.read };
            let pc = constant(self.lower.builder, pc);
            let status = call(self.lower.builder, function, &[stream, pc]);
            self.await_stage(status, resume);
            let (ordinal, result) = self.lower.cli_line_result(result_schema, option_schema)?;
            return if select {
                self.lower
                    .allocate_record(SELECT_RESULT_SCHEMA, 0, &[ordinal, result])
            } else {
                Ok(result)
            };
        }
        if let Guest::Http(HttpOp::Accept, args) = expression {
            let [server] = args.as_slice() else {
                return Err("E_HTTP_ACCEPT_ARITY".into());
            };
            self.end_scratch()?;
            let server = self.lower.expression(server)?;
            self.put_wait(server);
            let pc = constant(self.lower.builder, pc);
            let function = self
                .lower
                .imports
                .http
                .as_ref()
                .ok_or("E_HTTP_ROOT_RUNTIME")?
                .accept;
            let status = call(self.lower.builder, function, &[server, pc]);
            self.await_stage(status, resume);
            self.begin_scratch()?;
            let server = self.get_wait();
            let function = self
                .lower
                .imports
                .http
                .as_ref()
                .ok_or("E_HTTP_ROOT_RUNTIME")?
                .accept_result;
            return Ok(self.lower.http_out(function, vec![server]));
        }
        if let Guest::Http(HttpOp::Shutdown, args) = expression {
            let [server, timeout] = args.as_slice() else {
                return Err("E_HTTP_SHUTDOWN_ARITY".into());
            };
            self.end_scratch()?;
            let server = self.lower.expression(server)?;
            let timeout = self.lower.expression(timeout)?;
            self.put_wait(server);
            let pc = constant(self.lower.builder, pc);
            let function = self
                .lower
                .imports
                .http
                .as_ref()
                .ok_or("E_HTTP_ROOT_RUNTIME")?
                .shutdown;
            let status = call(self.lower.builder, function, &[server, timeout, pc]);
            self.await_stage(status, resume);
            let server = self.get_wait();
            let function = self
                .lower
                .imports
                .http
                .as_ref()
                .ok_or("E_HTTP_ROOT_RUNTIME")?
                .shutdown_result;
            let status = call(self.lower.builder, function, &[server]);
            self.lower.http_status(status);
            return Ok(constant(self.lower.builder, 0));
        }
        let future = self.lower.expression(expression)?;
        self.put_wait(future);
        let pc = constant(self.lower.builder, pc);
        let function = self
            .lower
            .imports
            .http
            .as_ref()
            .ok_or("E_HTTP_ROOT_RUNTIME")?
            .await_future;
        let status = call(self.lower.builder, function, &[future, pc]);
        self.await_stage(status, resume);
        let future = self.get_wait();
        let runtime = self
            .lower
            .imports
            .http
            .as_ref()
            .ok_or("E_HTTP_ROOT_RUNTIME")?;
        match ty {
            Ty::Void => {
                let status = call(self.lower.builder, runtime.take_void, &[future]);
                self.lower.http_status(status);
                Ok(constant(self.lower.builder, 0))
            }
            Ty::Text => {
                let function = runtime.take_string;
                Ok(self.lower.http_out(function, vec![future]))
            }
            _ => Err(format!("E_HTTP_ROOT_AWAIT_TYPE {ty:?}")),
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn stream_sink(
        &mut self,
        source: &Guest,
        stages: &[crate::nominal_frontend::StreamStage],
        lease_local: usize,
        max_bytes: i64,
        newline: bool,
        result_schema: i64,
        option_schema: i64,
    ) -> Result<Value, String> {
        let endpoint = self.lower.expression(source)?;
        let max_bytes = constant(self.lower.builder, max_bytes);
        let function = self
            .lower
            .imports
            .v2
            .as_ref()
            .ok_or("E_STREAM_RUNTIME")?
            .stream_subscribe;
        let lease = self.lower.http_out(function, vec![endpoint, max_bytes]);
        self.lower.store_local(lease_local, lease)?;
        let outer_exception = self.lower.exception;
        let outer_raised = self.lower.raised;
        let sink_error = self.lower.error_block();
        let sink_raised = self.lower.error_block();
        self.lower.exception = Some(sink_error);
        self.lower.raised = Some(sink_raised);
        let header = self.lower.builder.create_block();
        let eof = self.lower.builder.create_block();
        let item = self.lower.builder.create_block();
        let done = self.lower.builder.create_block();
        self.lower.builder.ins().jump(header, &[]);
        self.lower.builder.switch_to_block(header);
        self.end_scratch()?;
        let lease = self.lower.load_local(lease_local)?;
        let one = constant(self.lower.builder, 1);
        let error = self.lower.cli_stack(2);
        let function = self.lower.imports.v2.as_ref().unwrap().stream_request;
        let status = call(self.lower.builder, function, &[lease, one, error]);
        self.lower.receipt_status(status, error)?;
        let (pc, resume) = self.resumes.add(self.lower.builder)?;
        let pc = constant(self.lower.builder, pc);
        let function = self.lower.imports.v2.as_ref().unwrap().stream_next;
        let status = call(self.lower.builder, function, &[lease, pc]);
        self.await_stage(status, resume);
        self.begin_scratch()?;
        let (_, result) = self.lower.cli_line_result(result_schema, option_schema)?;
        let tag = self.lower.sum_tag(result_schema, result);
        let ok = self.lower.builder.ins().icmp_imm_s(IntCC::Equal, tag, 1);
        let schema = constant(self.lower.builder, result_schema);
        let payload_index = constant(self.lower.builder, 1);
        let received = self.lower.builder.create_block();
        let refused = self.lower.builder.create_block();
        self.lower
            .builder
            .ins()
            .brif(ok, received, &[], refused, &[]);
        self.lower.builder.switch_to_block(refused);
        self.lower.builder.seal_block(refused);
        let error = call(
            self.lower.builder,
            self.lower.imports.get,
            &[result, schema, payload_index],
        );
        self.lower.throw(error);
        self.lower.builder.switch_to_block(received);
        self.lower.builder.seal_block(received);
        let option = call(
            self.lower.builder,
            self.lower.imports.get,
            &[result, schema, payload_index],
        );
        let tag = self.lower.sum_tag(option_schema, option);
        let some = self.lower.builder.ins().icmp_imm_s(IntCC::Equal, tag, 1);
        self.lower.builder.ins().brif(some, item, &[], eof, &[]);
        self.lower.builder.switch_to_block(item);
        self.lower.builder.seal_block(item);
        let schema = constant(self.lower.builder, option_schema);
        let mut value = call(
            self.lower.builder,
            self.lower.imports.get,
            &[option, schema, payload_index],
        );
        for stage in stages {
            self.lower.store_local(stage.local, value)?;
            let stage_value = self.root_value(&stage.expression)?;
            if stage.filter {
                let kept = self.lower.builder.create_block();
                self.lower
                    .builder
                    .ins()
                    .brif(stage_value, kept, &[], header, &[]);
                self.lower.builder.switch_to_block(kept);
                self.lower.builder.seal_block(kept);
                value = self.lower.load_local(stage.local)?;
            } else {
                value = stage_value;
            }
        }
        self.cli_write(1, newline, value)?;
        self.lower.builder.ins().jump(header, &[]);
        self.lower.builder.seal_block(header);
        self.lower.exception = outer_exception;
        self.lower.raised = outer_raised;
        self.lower.builder.switch_to_block(eof);
        self.lower.builder.seal_block(eof);
        self.close_stream(lease_local)?;
        self.end_scratch()?;
        self.lower.builder.ins().jump(done, &[]);
        // The scratch region stays open: it holds the error.
        for (block, raises) in [(sink_error, false), (sink_raised, true)] {
            self.lower.builder.switch_to_block(block);
            self.lower.builder.seal_block(block);
            let error = self.lower.builder.block_params(block)[0];
            self.close_stream(lease_local)?;
            if raises {
                self.lower.raise(error);
            } else {
                self.lower.throw(error);
            }
        }
        self.lower.builder.switch_to_block(done);
        self.lower.builder.seal_block(done);
        Ok(constant(self.lower.builder, 0))
    }
    fn close_stream(&mut self, local: usize) -> Result<(), String> {
        let lease = self.lower.load_local(local)?;
        let function = self
            .lower
            .imports
            .v2
            .as_ref()
            .ok_or("E_STREAM_RUNTIME")?
            .stream_close;
        let status = call(self.lower.builder, function, &[lease]);
        self.lower.cli_success(status);
        Ok(())
    }
    fn root_value(&mut self, value: &Guest) -> Result<Value, String> {
        match value {
            Guest::Await(ty, expr) => self.await_value(*ty, expr),
            Guest::CliStaticSelect(result, option, streams, arms) => {
                self.cli_static_select(*result, *option, streams, arms)
            }
            Guest::CliMixedSelect(streams, arms, result, option) => {
                self.cli_mixed_select(streams, arms, *result, *option)
            }
            Guest::TrapAwait(schema, awaited) => self.trap_task(*schema, awaited),
            Guest::TrapFlat(layers, value) => {
                let value = self.value(value)?;
                self.lower.trap_flat(*layers, value)
            }
            Guest::TrapCall(schema, is_result, operand) => self.trap(*schema, *is_result, operand),
            Guest::Call(function, args) if self.suspends(value) => {
                self.inline_suspend(*function, args)
            }
            Guest::InterfaceCall(targets, receiver, args) if self.suspends(value) => {
                self.dispatch_output(&targets.list(), receiver, args)
            }
            Guest::Block(code, result) if self.suspends(value) => {
                if self.statements(code)? {
                    return Err("E_NOMINAL_BLOCK".into());
                }
                self.root_value(result)
            }
            _ => self.lower.expression(value),
        }
    }
    /// A recursive function keeps its temporaries across its own calls, so
    /// its loops must not retire them between iterations.
    fn may_scope_loop(&self) -> bool {
        self.scratch_loop_depth == 0
            && !self
                .inline_active
                .iter()
                .any(|frame| self.recursive.contains(&frame.index))
    }
    fn frame_memory(&mut self, words: usize, push: bool) -> Result<Value, String> {
        let cli = self
            .lower
            .imports
            .cli
            .as_ref()
            .ok_or("E_CLI_RECURSIVE_SUSPENDING_HELPER")?;
        let function = if push { cli.frame_push } else { cli.frame_pop };
        let bytes = constant(self.lower.builder, (words * 8) as i64);
        let out = self.lower.cli_stack(1);
        let status = call(self.lower.builder, function, &[bytes, out]);
        self.lower.cli_success(status);
        Ok(self
            .lower
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), out, 0))
    }
    /// Calls a function that is already active in this frame. Its slots move
    /// to the task's frame stack on the heap, the function starts over in the
    /// same slots, and the caller's come back when it is done. Recursion costs
    /// heap memory only: neither the native stack nor another task.
    fn recurse(&mut self, position: usize, values: Vec<Value>) -> Result<Value, String> {
        let ranges = self.inline_active[position..]
            .iter()
            .map(|frame| (frame.offset, frame.words))
            .collect::<Vec<_>>();
        let words = ranges.iter().map(|(_, words)| words).sum::<usize>();
        let saved = self.frame_memory(words, true)?;
        self.copy_frames(&ranges, saved, true);
        let arrive = self.lower.builder.create_block();
        let status = self.lower.builder.append_block_param(arrive, I64);
        let value = self.lower.builder.append_block_param(arrive, I64);
        let frame = &mut self.inline_active[position];
        frame.sites.push(arrive);
        let (site, entry, offset) = (frame.sites.len(), frame.entry, frame.offset);
        let site_offset = self.site_offset(position);
        let site = constant(self.lower.builder, site as i64);
        self.lower
            .builder
            .ins()
            .store(MemFlagsData::new(), site, self.storage, site_offset);
        for (index, value) in values.into_iter().enumerate() {
            self.lower.builder.ins().store(
                MemFlagsData::new(),
                value,
                self.storage,
                offset + (index * 8) as i32,
            );
        }
        self.lower.builder.ins().jump(entry, &[]);
        self.lower.builder.switch_to_block(arrive);
        let saved = self.frame_memory(words, false)?;
        self.copy_frames(&ranges, saved, false);
        self.lower.checked_call_status(value, status);
        Ok(value)
    }
    fn site_offset(&self, position: usize) -> i32 {
        let frame = &self.inline_active[position];
        let locals = self.program.functions[frame.index].locals;
        frame.offset + ((locals + FRAME_EXTRA_WORDS - 1) * 8) as i32
    }
    fn copy_frames(&mut self, ranges: &[(i32, usize)], saved: Value, save: bool) {
        let mut position = 0;
        for (offset, words) in ranges {
            for word in 0..*words {
                let slot = offset + (word * 8) as i32;
                let (from, to) = if save {
                    ((self.storage, slot), (saved, position))
                } else {
                    ((saved, position), (self.storage, slot))
                };
                let word = self
                    .lower
                    .builder
                    .ins()
                    .load(I64, MemFlagsData::new(), from.0, from.1);
                self.lower
                    .builder
                    .ins()
                    .store(MemFlagsData::new(), word, to.0, to.1);
                position += 8;
            }
        }
    }
    /// The helper's last step ends when it returns, throws or raises.
    fn await_helper(&mut self, index: usize, args: &[Guest]) -> Result<Value, String> {
        if self.lower.imports.mail.is_none() {
            return self.inline_suspend(index, args);
        }
        let thrown = self.lower.error_block();
        let raised = self.lower.error_block();
        let outer_exception = self.lower.exception.replace(thrown);
        let outer_raised = self.lower.raised.replace(raised);
        let value = self.inline_suspend(index, args)?;
        self.lower.exception = outer_exception;
        self.lower.raised = outer_raised;
        let ready = constant(self.lower.builder, AWAIT_READY);
        self.lower.await_commit(ready);
        let done = self.lower.builder.create_block();
        self.lower.builder.append_block_param(done, I64);
        self.lower
            .builder
            .ins()
            .jump(done, &[BlockArg::Value(value)]);
        for (left, outer) in [(thrown, outer_exception), (raised, outer_raised)] {
            self.lower.builder.switch_to_block(left);
            self.lower.builder.seal_block(left);
            let error = self.lower.builder.block_params(left)[0];
            let failed = constant(self.lower.builder, AWAIT_THROW);
            self.lower.await_commit(failed);
            let (target, args) = self.lower.edge(outer, error);
            self.lower.builder.ins().jump(target, &args);
        }
        self.lower.builder.switch_to_block(done);
        self.lower.builder.seal_block(done);
        Ok(self.lower.builder.block_params(done)[0])
    }
    /// Runs a kept call. The record's schema names the function it was made for.
    fn start_held(
        &mut self,
        future: &Guest,
        local: usize,
        calls: &[(i64, usize, Vec<Guest>)],
    ) -> Result<Value, String> {
        let record = self.root_value(future)?;
        self.lower.store_local(local, record)?;
        if let [(_, function, args)] = calls {
            return self.await_helper(*function, args);
        }
        let schema = self.lower.imports.schema.ok_or("E_NOMINAL_DISPATCH_ABI")?;
        let found = call(self.lower.builder, schema, &[record]);
        let join = self.lower.builder.create_block();
        self.lower.builder.append_block_param(join, I64);
        for (schema, function, args) in calls {
            let selected = self
                .lower
                .builder
                .ins()
                .icmp_imm_s(IntCC::Equal, found, *schema);
            let target = self.lower.builder.create_block();
            let next = self.lower.builder.create_block();
            self.lower
                .builder
                .ins()
                .brif(selected, target, &[], next, &[]);
            self.lower.builder.switch_to_block(target);
            self.lower.builder.seal_block(target);
            let value = self.await_helper(*function, args)?;
            self.lower
                .builder
                .ins()
                .jump(join, &[BlockArg::Value(value)]);
            self.lower.builder.switch_to_block(next);
            self.lower.builder.seal_block(next);
        }
        self.lower.builder.ins().jump(self.lower.fail, &[]);
        self.lower.builder.switch_to_block(join);
        self.lower.builder.seal_block(join);
        Ok(self.lower.builder.block_params(join)[0])
    }
    /// Calls an interface method, or a function value, that prints in at least
    /// one of its implementations. The front end keeps the operands in locals.
    fn dispatch_output(
        &mut self,
        targets: &[(usize, usize)],
        receiver: &Guest,
        args: &[Guest],
    ) -> Result<Value, String> {
        let object = self.lower.expression(receiver)?;
        let found = if let [(class, _)] = targets {
            let schema = constant(self.lower.builder, *class as i64 + 1);
            let status = call(
                self.lower.builder,
                self.lower.imports.check,
                &[object, schema],
            );
            zero_guard(self.lower.builder, status, self.lower.fail);
            schema
        } else {
            let schema = self.lower.imports.schema.ok_or("E_NOMINAL_DISPATCH_ABI")?;
            call(self.lower.builder, schema, &[object])
        };
        let operands: Vec<Guest> = std::iter::once(receiver).chain(args).cloned().collect();
        let join = self.lower.builder.create_block();
        self.lower.builder.append_block_param(join, I64);
        for (class, function) in targets {
            let selected =
                self.lower
                    .builder
                    .ins()
                    .icmp_imm_s(IntCC::Equal, found, *class as i64 + 1);
            let target = self.lower.builder.create_block();
            let next = self.lower.builder.create_block();
            self.lower
                .builder
                .ins()
                .brif(selected, target, &[], next, &[]);
            self.lower.builder.switch_to_block(target);
            self.lower.builder.seal_block(target);
            let value = if self.inline_offsets.contains_key(function) {
                self.inline_suspend(*function, &operands)?
            } else {
                let value = self.lower.call_guest(*function, &operands)?;
                match self.lower.prepared_outputs[*function] {
                    // It gives the text it ends with, and has no result.
                    Some(output) => {
                        self.print_value(output.ty, output.stderr, output.newline, value)?;
                        constant(self.lower.builder, 0)
                    }
                    None => value,
                }
            };
            self.lower
                .builder
                .ins()
                .jump(join, &[BlockArg::Value(value)]);
            self.lower.builder.switch_to_block(next);
            self.lower.builder.seal_block(next);
        }
        self.lower.builder.ins().jump(self.lower.fail, &[]);
        self.lower.builder.switch_to_block(join);
        self.lower.builder.seal_block(join);
        Ok(self.lower.builder.block_params(join)[0])
    }
    fn inline_suspend(&mut self, index: usize, args: &[Guest]) -> Result<Value, String> {
        let function = &self.program.functions[index];
        if args.len() != function.parameters {
            return Err("E_CLI_SUSPENDING_HELPER_SIGNATURE".into());
        }
        if self.lane_callback && !function.suspends {
            return Err("E_HTTP_SERVE_INLINE_OUTPUT_OWNERSHIP".into());
        }
        // No value may live only in a register while another argument suspends.
        let suspending = args.iter().filter(|arg| self.suspends(arg)).count();
        let simple = |arg: &Guest| matches!(arg, Guest::Local(_) | Guest::Int(_) | Guest::Text(_));
        if suspending > 1
            || (suspending == 1 && !args.iter().all(|arg| self.suspends(arg) || simple(arg)))
        {
            return Err(
                "E_CLI_ARGUMENT_CONTINUATION: bind the suspending argument to a local first".into(),
            );
        }
        let mut values = vec![None; args.len()];
        for pass in [true, false] {
            for (position, arg) in args.iter().enumerate() {
                if self.suspends(arg) == pass {
                    values[position] = Some(self.root_value(arg)?);
                }
            }
        }
        let values = values.into_iter().flatten().collect::<Vec<_>>();
        if let Some(position) = self
            .inline_active
            .iter()
            .position(|frame| frame.index == index)
        {
            return self.recurse(position, values);
        }
        let (offset, words) = *self
            .inline_offsets
            .get(&index)
            .ok_or("E_CLI_SUSPENDING_HELPER_STORAGE")?;
        for (position, value) in values.into_iter().enumerate() {
            self.lower.builder.ins().store(
                MemFlagsData::new(),
                value,
                self.storage,
                offset + (position * 8) as i32,
            );
        }
        let entry = self.lower.builder.create_block();
        self.inline_active.push(InlineFrame {
            index,
            entry,
            offset,
            words,
            sites: Vec::new(),
        });
        if !self.recursive.contains(&index) {
            self.lower.builder.ins().jump(entry, &[]);
            self.lower.builder.switch_to_block(entry);
            self.lower.builder.seal_block(entry);
            let value = self.inline_body(function, offset)?;
            self.inline_active.pop();
            return Ok(value);
        }
        // Every way out of a recursive function meets in one block, which
        // continues at the call this invocation came from.
        let site_offset = self.site_offset(self.inline_active.len() - 1);
        let first = constant(self.lower.builder, 0);
        self.lower
            .builder
            .ins()
            .store(MemFlagsData::new(), first, self.storage, site_offset);
        self.lower.builder.ins().jump(entry, &[]);
        self.lower.builder.switch_to_block(entry);
        let leave = self.lower.builder.create_block();
        let status = self.lower.builder.append_block_param(leave, I64);
        let result = self.lower.builder.append_block_param(leave, I64);
        let thrown = self.lower.error_block();
        let raised = self.lower.error_block();
        let failed = self.lower.builder.create_block();
        let outer_exception = self.lower.exception.replace(thrown);
        let outer_raised = self.lower.raised.replace(raised);
        let outer_fail = std::mem::replace(&mut self.lower.fail, failed);
        let value = self.inline_body(function, offset)?;
        self.lower.exception = outer_exception;
        self.lower.raised = outer_raised;
        self.lower.fail = outer_fail;
        let ok = constant(self.lower.builder, 0);
        let exit = [BlockArg::Value(ok), BlockArg::Value(value)];
        self.lower.builder.ins().jump(leave, &exit);
        for (block, status) in [
            (thrown, control::CALL_THROWN),
            (raised, control::CALL_RAISED),
            (failed, 1),
        ] {
            self.lower.builder.switch_to_block(block);
            self.lower.builder.seal_block(block);
            let status = constant(self.lower.builder, status);
            let error = if block == failed {
                constant(self.lower.builder, 0)
            } else {
                self.lower.builder.block_params(block)[0]
            };
            let exit = [BlockArg::Value(status), BlockArg::Value(error)];
            self.lower.builder.ins().jump(leave, &exit);
        }
        let frame = self
            .inline_active
            .pop()
            .ok_or("E_CLI_SUSPENDING_HELPER_STORAGE")?;
        self.lower.builder.seal_block(entry);
        self.lower.builder.switch_to_block(leave);
        self.lower.builder.seal_block(leave);
        let site =
            self.lower
                .builder
                .ins()
                .load(I64, MemFlagsData::new(), self.storage, site_offset);
        for (number, arrive) in frame.sites.into_iter().enumerate() {
            let next = self.lower.builder.create_block();
            let here = self
                .lower
                .builder
                .ins()
                .icmp_imm_s(IntCC::Equal, site, number as i64 + 1);
            let exit = [BlockArg::Value(status), BlockArg::Value(result)];
            self.lower
                .builder
                .ins()
                .brif(here, arrive, &exit, next, &[]);
            self.lower.builder.seal_block(arrive);
            self.lower.builder.switch_to_block(next);
            self.lower.builder.seal_block(next);
        }
        self.lower.checked_call_status(result, status);
        Ok(result)
    }
    /// One invocation of an inlined function, from its stored arguments.
    fn inline_body(&mut self, function: &Function, offset: i32) -> Result<Value, String> {
        let scope_offset = offset + (function.locals * 8) as i32;
        let result_offset = scope_offset + 8;
        let scoped = function.spawns_tasks && self.lower.imports.v2.is_some();
        let counted = self.lower.enter_call(&function.body);
        let outer_exception = self.lower.exception;
        let outer_raised = self.lower.raised;
        let edges = if scoped {
            let function = self.lower.imports.v2.as_ref().unwrap().scope_begin;
            let scope = self.lower.http_out(function, vec![]);
            self.lower
                .builder
                .ins()
                .store(MemFlagsData::new(), scope, self.storage, scope_offset);
            let error = self.lower.error_block();
            let raised = self.lower.error_block();
            self.lower.exception = Some(error);
            self.lower.raised = Some(raised);
            Some((error, raised))
        } else {
            None
        };
        let caller = std::mem::replace(
            &mut self.lower.locals,
            LocalStorage::Root(self.storage, offset),
        );
        let join = self.lower.error_block();
        let protects = std::mem::take(&mut self.lower.protects);
        self.inline_returns.push(join);
        self.inline_scratch_bases.push(self.channel_scratch_depth);
        let terminated = self.statements(&function.body)?;
        if !terminated {
            return Err("E_CLI_SUSPENDING_HELPER_RETURN".into());
        }
        self.inline_returns.pop();
        self.inline_scratch_bases.pop();
        self.lower.locals = caller;
        self.lower.protects = protects;
        self.lower.exception = outer_exception;
        self.lower.raised = outer_raised;
        self.lower.builder.switch_to_block(join);
        self.lower.builder.seal_block(join);
        let value = self.lower.builder.block_params(join)[0];
        if let Some((error, raised)) = edges {
            self.lower
                .builder
                .ins()
                .store(MemFlagsData::new(), value, self.storage, result_offset);
            if function.gives_task {
                let hand_over = self.lower.imports.hand_over.ok_or("E_TASK_RUNTIME")?;
                let status = call(self.lower.builder, hand_over, &[value]);
                self.lower.cli_success(status);
            }
            self.finish_task_scope(scope_offset)?;
            let done = self.lower.builder.create_block();
            self.lower.builder.ins().jump(done, &[]);
            for (block, raises) in [(error, false), (raised, true)] {
                self.lower.builder.switch_to_block(block);
                self.lower.builder.seal_block(block);
                let error = self.lower.builder.block_params(block)[0];
                self.lower.builder.ins().store(
                    MemFlagsData::new(),
                    error,
                    self.storage,
                    result_offset,
                );
                // Joining the children can fail as well. The first error wins.
                let joined = self.lower.error_block();
                self.lower.exception = Some(joined);
                self.lower.raised = Some(joined);
                self.finish_task_scope(scope_offset)?;
                self.lower.exception = outer_exception;
                self.lower.raised = outer_raised;
                let zero = constant(self.lower.builder, 0);
                self.lower
                    .builder
                    .ins()
                    .jump(joined, &[BlockArg::Value(zero)]);
                self.lower.builder.switch_to_block(joined);
                self.lower.builder.seal_block(joined);
                let error = self.lower.builder.ins().load(
                    I64,
                    MemFlagsData::new(),
                    self.storage,
                    result_offset,
                );
                if raises {
                    self.lower.raise(error);
                } else {
                    self.lower.throw(error);
                }
            }
            self.lower.builder.switch_to_block(done);
            self.lower.builder.seal_block(done);
            let value = self.lower.builder.ins().load(
                I64,
                MemFlagsData::new(),
                self.storage,
                result_offset,
            );
            return Ok(self.lower.return_call(counted, self.cancelled(), value));
        }
        Ok(self.lower.return_call(counted, self.cancelled(), value))
    }
    fn finish_task_scope(&mut self, offset: i32) -> Result<(), String> {
        let scope = self
            .lower
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), self.storage, offset);
        let (pc, resume) = self.resumes.add(self.lower.builder)?;
        let pc = constant(self.lower.builder, pc);
        let function = self
            .lower
            .imports
            .v2
            .as_ref()
            .ok_or("E_V2_RUNTIME")?
            .scope_finish;
        let status = call(self.lower.builder, function, &[scope, pc]);
        self.await_stage(status, resume);
        let function = self.lower.imports.v2.as_ref().unwrap().scope_result;
        let status = call(self.lower.builder, function, &[]);
        let next = self.lower.builder.create_block();
        let raised = self.lower.builder.ins().icmp_imm_s(IntCC::Equal, status, 3);
        let error = constant(self.lower.builder, control::HOST_FAILURE);
        let (target, args) = self.lower.edge(self.lower.raised, error);
        self.lower
            .builder
            .ins()
            .brif(raised, target, &args, next, &[]);
        self.lower.builder.switch_to_block(next);
        self.lower.builder.seal_block(next);
        self.lower.http_status(status);
        Ok(())
    }
    fn nio_await_operation(
        &mut self,
        op: NioOp,
        args: &[Guest],
        pc: i64,
        resume: Block,
        trap_schema: Option<i64>,
    ) -> Result<Value, String> {
        let mut values = Vec::new();
        for arg in args {
            values.push(self.lower.expression(arg)?);
        }
        values.push(constant(self.lower.builder, pc));
        let imports = self.lower.imports.nio.as_ref().ok_or("E_NIO_RUNTIME")?;
        let (begin, result, has_out) = match op {
            NioOp::Listen => (imports.listen, imports.listen_result, true),
            NioOp::LocalPort => (imports.local_port, imports.local_port_result, true),
            NioOp::Accept => (imports.accept, imports.accept_result, true),
            NioOp::Read => (imports.read, imports.read_result, true),
            NioOp::Write => (imports.write, imports.write_result, false),
            NioOp::Close => (imports.close, imports.close_result, false),
            NioOp::Sleep => (imports.sleep, imports.sleep_result, false),
            NioOp::ThreadJoin(_) => (imports.thread_join, imports.thread_join_result, true),
            NioOp::DurableCall => {
                let calls = self.lower.imports.durable_calls.as_ref();
                let calls = calls.ok_or("E_EVENT_SOURCED_CALL_RUNTIME")?;
                (calls.call, calls.call_result, true)
            }
            NioOp::ReadText | NioOp::WriteText => {
                let files = self.lower.imports.files.as_ref().ok_or("E_FILE_RUNTIME")?;
                if op == NioOp::ReadText {
                    (files.read_text, files.read_text_result, true)
                } else {
                    (files.write_text, files.write_text_result, false)
                }
            }
            NioOp::HttpGet => {
                return Err("E_CAPABILITY_UNAVAILABLE: http.get works only in a TenantVM so far, whose host has a web client".into());
            }
            NioOp::Split => return Err("E_NIO_SPLIT_IS_SYNCHRONOUS".into()),
        };
        let status = call(self.lower.builder, begin, &values);
        self.await_stage(status, resume);
        // A joined result is copied into the heap of the one that waited.
        let mut args = Vec::new();
        if matches!(op, NioOp::ThreadJoin(_)) {
            args.push(self.lower.value_access()?);
        }
        if let Some(schema) = trap_schema {
            return self.lower.cli_checked(
                result,
                args,
                schema,
                crate::nominal_frontend::ERROR_SCHEMA,
                has_out,
            );
        }
        let error = self.lower.cli_stack(2);
        if has_out {
            let out = self.lower.cli_stack(1);
            args.extend([out, error]);
            let status = call(self.lower.builder, result, &args);
            self.lower.receipt_status(status, error)?;
            return Ok(self
                .lower
                .builder
                .ins()
                .load(I64, MemFlagsData::new(), out, 0));
        }
        let status = call(self.lower.builder, result, &[error]);
        self.lower.receipt_status(status, error)?;
        Ok(constant(self.lower.builder, 0))
    }
    fn trap_task(&mut self, schema: i64, awaited: &Guest) -> Result<Value, String> {
        let Guest::Await(_, pending) = awaited else {
            return Err("E_TRAP_AWAIT_PROFILE".into());
        };
        if let Guest::Cli(CliOp::Nio(op), args) = pending.as_ref() {
            let (pc, resume) = self.resumes.add(self.lower.builder)?;
            return self.nio_await_operation(*op, args, pc, resume, Some(schema));
        }
        if let Guest::Cli(op @ (CliOp::ChannelRead | CliOp::ChannelWrite), args) = pending.as_ref()
            && let Some(probe) = self.lower.imports.channel_probe
        {
            let (pc, resume) = self.resumes.add(self.lower.builder)?;
            let mut values = Vec::new();
            for arg in args {
                values.push(self.lower.expression(arg)?);
            }
            if *op == CliOp::ChannelWrite {
                values.push(self.lower.value_access()?);
            }
            values.push(constant(self.lower.builder, pc));
            let runtime = self.lower.imports.v2.as_ref().ok_or("E_V2_RUNTIME")?;
            let (begin, done, has_out) = if *op == CliOp::ChannelRead {
                (runtime.channel_read, probe.read_result, true)
            } else {
                (runtime.channel_write, probe.write_result, false)
            };
            let status = call(self.lower.builder, begin, &values);
            self.await_stage(status, resume);
            let args = if has_out {
                vec![self.lower.value_access()?]
            } else {
                vec![]
            };
            return self.lower.cli_checked(
                done,
                args,
                schema,
                crate::nominal_frontend::ERROR_SCHEMA,
                has_out,
            );
        }
        let Guest::Cli(CliOp::TaskAwait, args) = pending.as_ref() else {
            return self.trap(schema, false, awaited);
        };
        let [future] = args.as_slice() else {
            return Err("E_TASK_AWAIT_ARITY".into());
        };
        let future = self.lower.expression(future)?;
        let (pc, resume) = self.resumes.add(self.lower.builder)?;
        let pc = constant(self.lower.builder, pc);
        let function = self
            .lower
            .imports
            .task
            .as_ref()
            .ok_or("E_TASK_RUNTIME")?
            .await_task;
        let status = call(self.lower.builder, function, &[future, pc]);
        self.await_stage(status, resume);
        if let Some(v2) = &self.lower.imports.v2 {
            let function = v2.task_result;
            let access = self.lower.value_access()?;
            self.lower.cli_checked(
                function,
                vec![access],
                schema,
                crate::nominal_frontend::ERROR_SCHEMA,
                true,
            )
        } else {
            let function = self.lower.imports.task.as_ref().unwrap().result;
            self.lower.cli_checked(
                function,
                vec![],
                schema,
                crate::nominal_frontend::ERROR_SCHEMA,
                true,
            )
        }
    }
    fn cli_mixed_select(
        &mut self,
        streams: &[(i64, Guest)],
        arms: &[(usize, Guest)],
        result_schema: i64,
        option_schema: i64,
    ) -> Result<Value, String> {
        let mut operands = Vec::new();
        for (kind, stream) in streams {
            operands.push(constant(self.lower.builder, *kind));
            operands.push(self.lower.expression(stream)?);
        }
        let (ptr, resume_pc) = (
            self.lower.cli_stack_values(&operands),
            self.resumes.add(self.lower.builder)?,
        );
        let (pc, resume) = resume_pc;
        let cursor_offset = self.layout.select_cursors + self.resumes.select()? * 8;
        let cursor =
            self.lower
                .builder
                .ins()
                .load(I64, MemFlagsData::new(), self.storage, cursor_offset);
        let count = constant(self.lower.builder, arms.len() as i64);
        let pc = constant(self.lower.builder, pc);
        let function = self
            .lower
            .imports
            .v2
            .as_ref()
            .ok_or("E_V2_RUNTIME")?
            .mixed_select;
        let status = call(self.lower.builder, function, &[ptr, count, cursor, pc]);
        self.await_stage(status, resume);
        let access = self.lower.value_access()?;
        let receipt = self.lower.cli_stack(6);
        let function = self.lower.imports.v2.as_ref().unwrap().mixed_result;
        let status = call(self.lower.builder, function, &[access, receipt]);
        self.lower.cli_success(status);
        let ordinal = self
            .lower
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), receipt, 0);
        let kind = self
            .lower
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), receipt, 8);
        let status = self
            .lower
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), receipt, 16);
        let payload = self
            .lower
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), receipt, 24);
        let valid = self.lower.builder.ins().icmp_imm_s(
            IntCC::UnsignedLessThan,
            ordinal,
            arms.len() as i64,
        );
        guard(self.lower.builder, valid, self.lower.fail);
        let next = self.lower.builder.ins().iadd_imm_s(ordinal, 1);
        let count = constant(self.lower.builder, arms.len() as i64);
        let cursor = self.lower.builder.ins().urem(next, count);
        self.lower
            .builder
            .ins()
            .store(MemFlagsData::new(), cursor, self.storage, cursor_offset);
        let join = self.lower.builder.create_block();
        self.lower.builder.append_block_param(join, I64);
        for (i, (local, arm)) in arms.iter().enumerate() {
            let selected = self
                .lower
                .builder
                .ins()
                .icmp_imm_s(IntCC::Equal, ordinal, i as i64);
            let yes = self.lower.builder.create_block();
            let no = self.lower.builder.create_block();
            self.lower.builder.ins().brif(selected, yes, &[], no, &[]);
            self.lower.builder.switch_to_block(yes);
            self.lower.builder.seal_block(yes);
            let expected = streams[i].0;
            let valid = self
                .lower
                .builder
                .ins()
                .icmp_imm_s(IntCC::Equal, kind, expected);
            guard(self.lower.builder, valid, self.lower.fail);
            let value = if expected == 1 {
                self.mixed_line(status, payload, receipt, result_schema, option_schema)?
            } else {
                if expected == 3 || self.lower.imports.channel_probe.is_some() {
                    self.select_failure(status, receipt, expected == 3)?;
                }
                let valid = self.lower.builder.ins().icmp_imm_s(IntCC::Equal, status, 1);
                guard(self.lower.builder, valid, self.lower.fail);
                payload
            };
            self.lower.store_local(*local, value)?;
            let value = self.root_value(arm)?;
            self.lower
                .builder
                .ins()
                .jump(join, &[BlockArg::Value(value)]);
            self.lower.builder.switch_to_block(no);
            self.lower.builder.seal_block(no);
        }
        self.lower.builder.ins().jump(self.lower.fail, &[]);
        self.lower.builder.switch_to_block(join);
        self.lower.builder.seal_block(join);
        Ok(self.lower.builder.block_params(join)[0])
    }
    /// A closed channel throws. A failed task throws or raises its error;
    /// a panicked one is refused by the runtime before any arm runs.
    fn select_failure(&mut self, status: Value, receipt: Value, task: bool) -> Result<(), String> {
        for (failure, raises) in [(2, false), (4, true)] {
            if raises && !task {
                continue;
            }
            let failed = self.lower.builder.create_block();
            let open = self.lower.builder.create_block();
            let this = self
                .lower
                .builder
                .ins()
                .icmp_imm_s(IntCC::Equal, status, failure);
            self.lower.builder.ins().brif(this, failed, &[], open, &[]);
            self.lower.builder.switch_to_block(failed);
            self.lower.builder.seal_block(failed);
            let error = self
                .lower
                .cli_error(crate::nominal_frontend::ERROR_SCHEMA, receipt, 32)?;
            if raises {
                self.lower.raise(error);
            } else {
                self.lower.throw(error);
            }
            self.lower.builder.switch_to_block(open);
            self.lower.builder.seal_block(open);
        }
        Ok(())
    }
    fn mixed_line(
        &mut self,
        status: Value,
        payload: Value,
        receipt: Value,
        result_schema: i64,
        option_schema: i64,
    ) -> Result<Value, String> {
        let success = self.lower.builder.create_block();
        let failure = self.lower.builder.create_block();
        let join = self.lower.builder.create_block();
        self.lower.builder.append_block_param(join, I64);
        let error = self.lower.builder.ins().icmp_imm_s(IntCC::Equal, status, 2);
        self.lower
            .builder
            .ins()
            .brif(error, failure, &[], success, &[]);
        self.lower.builder.switch_to_block(success);
        self.lower.builder.seal_block(success);
        let some = self.lower.builder.ins().icmp_imm_s(IntCC::Equal, status, 1);
        let eof = self.lower.builder.ins().icmp_imm_s(IntCC::Equal, status, 3);
        let valid = self.lower.builder.ins().bor(some, eof);
        guard(self.lower.builder, valid, self.lower.fail);
        let tag = self.lower.builder.ins().uextend(I64, some);
        let zero = constant(self.lower.builder, 0);
        let payload = self.lower.builder.ins().select(some, payload, zero);
        let option = self
            .lower
            .allocate_record(option_schema, 0, &[tag, payload])?;
        let tag = constant(self.lower.builder, 1);
        let result = self
            .lower
            .allocate_record(result_schema, 0, &[tag, option])?;
        self.lower
            .builder
            .ins()
            .jump(join, &[BlockArg::Value(result)]);
        self.lower.builder.switch_to_block(failure);
        self.lower.builder.seal_block(failure);
        let code = self
            .lower
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), receipt, 32);
        let message = self
            .lower
            .builder
            .ins()
            .load(I64, MemFlagsData::new(), receipt, 40);
        one_guard(self.lower.builder, message, self.lower.fail);
        let error = self.lower.allocate_record(
            crate::nominal_frontend::IO_ERROR_SCHEMA,
            0,
            &[code, message],
        )?;
        let tag = constant(self.lower.builder, 0);
        let result = self
            .lower
            .allocate_record(result_schema, 0, &[tag, error])?;
        self.lower
            .builder
            .ins()
            .jump(join, &[BlockArg::Value(result)]);
        self.lower.builder.switch_to_block(join);
        self.lower.builder.seal_block(join);
        Ok(self.lower.builder.block_params(join)[0])
    }
    fn cli_static_select(
        &mut self,
        result_schema: i64,
        option_schema: i64,
        streams: &[Guest],
        arms: &[(usize, Guest)],
    ) -> Result<Value, String> {
        let mut operands = Vec::new();
        for stream in streams {
            operands.push(self.lower.expression(stream)?);
        }
        let (pc, resume) = self.resumes.add(self.lower.builder)?;
        let cursor_offset = self.layout.select_cursors + self.resumes.select()? * 8;
        let cursor =
            self.lower
                .builder
                .ins()
                .load(I64, MemFlagsData::new(), self.storage, cursor_offset);
        let ptr = self.lower.cli_stack_values(&operands);
        let count = constant(self.lower.builder, operands.len() as i64);
        let pc = constant(self.lower.builder, pc);
        let function = self
            .lower
            .imports
            .cli
            .as_ref()
            .ok_or("E_CLI_RUNTIME")?
            .select_once;
        let status = call(self.lower.builder, function, &[ptr, count, cursor, pc]);
        self.await_stage(status, resume);
        let (ordinal, result) = self.lower.cli_line_result(result_schema, option_schema)?;
        let valid = self.lower.builder.ins().icmp_imm_s(
            IntCC::UnsignedLessThan,
            ordinal,
            arms.len() as i64,
        );
        guard(self.lower.builder, valid, self.lower.fail);
        let next = self.lower.builder.ins().iadd_imm_s(ordinal, 1);
        let count = constant(self.lower.builder, arms.len() as i64);
        let cursor = self.lower.builder.ins().urem(next, count);
        self.lower
            .builder
            .ins()
            .store(MemFlagsData::new(), cursor, self.storage, cursor_offset);
        let join = self.lower.builder.create_block();
        self.lower.builder.append_block_param(join, I64);
        for (index, (local, arm)) in arms.iter().enumerate() {
            let selected = self
                .lower
                .builder
                .ins()
                .icmp_imm_s(IntCC::Equal, ordinal, index as i64);
            let yes = self.lower.builder.create_block();
            let no = self.lower.builder.create_block();
            self.lower.builder.ins().brif(selected, yes, &[], no, &[]);
            self.lower.builder.switch_to_block(yes);
            self.lower.builder.seal_block(yes);
            self.lower.store_local(*local, result)?;
            let value = self.lower.expression(arm)?;
            self.lower
                .builder
                .ins()
                .jump(join, &[BlockArg::Value(value)]);
            self.lower.builder.switch_to_block(no);
            self.lower.builder.seal_block(no);
        }
        self.lower.builder.ins().jump(self.lower.fail, &[]);
        self.lower.builder.switch_to_block(join);
        self.lower.builder.seal_block(join);
        Ok(self.lower.builder.block_params(join)[0])
    }
    fn cli_write(&mut self, channel: i64, newline: bool, value: Value) -> Result<(), String> {
        let (pc, resume) = self.resumes.add(self.lower.builder)?;
        let channel = constant(self.lower.builder, channel);
        let newline = constant(self.lower.builder, i64::from(newline));
        let pc = constant(self.lower.builder, pc);
        let function = self
            .lower
            .imports
            .cli
            .as_ref()
            .ok_or("E_CLI_RUNTIME")?
            .write;
        let status = call(self.lower.builder, function, &[channel, value, newline, pc]);
        self.output_stage(status, resume);
        let function = self
            .lower
            .imports
            .cli
            .as_ref()
            .ok_or("E_CLI_RUNTIME")?
            .write_result;
        let error = self.lower.cli_stack(2);
        let status = call(self.lower.builder, function, &[error]);
        self.lower.cli_success(status);
        Ok(())
    }
    fn print_value(
        &mut self,
        ty: Ty,
        stderr: bool,
        newline: bool,
        value: Value,
    ) -> Result<(), String> {
        let stdout = self
            .lower
            .imports
            .stdout
            .as_ref()
            .ok_or("E_HTTP_ROOT_STDOUT")?;
        let text = match ty {
            Ty::Text => value,
            Ty::Int => call(self.lower.builder, stdout.from_int, &[value]),
            Ty::Bool => call(self.lower.builder, stdout.from_bool, &[value]),
            Ty::Double => self.lower.double_text(value)?,
            _ => return Err("E_HTTP_ROOT_STDOUT_TYPE".into()),
        };
        one_guard(self.lower.builder, text, self.lower.fail);
        if self.lower.imports.cli.is_some() {
            return self.cli_write(if stderr { 2 } else { 1 }, newline, text);
        }
        if !newline {
            return Err(WHOLE_LINES.into());
        }
        let (pc, resume) = self.resumes.add(self.lower.builder)?;
        let pc = constant(self.lower.builder, pc);
        let runtime = self
            .lower
            .imports
            .http
            .as_ref()
            .ok_or("E_HTTP_ROOT_RUNTIME")?;
        let function = if stderr { runtime.log } else { runtime.println };
        let status = call(self.lower.builder, function, &[text, pc]);
        self.output_stage(status, resume);
        let function = self
            .lower
            .imports
            .http
            .as_ref()
            .ok_or("E_HTTP_ROOT_RUNTIME")?
            .println_result;
        let status = call(self.lower.builder, function, &[]);
        self.lower.http_status(status);
        Ok(())
    }
    /// Values that may suspend this frame while they are computed. A
    /// function that prints is one: it is inlined, and output can park.
    fn suspends(&self, value: &Guest) -> bool {
        match value {
            Guest::Await(..)
            | Guest::CliStaticSelect(..)
            | Guest::CliMixedSelect(..)
            | Guest::TrapAwait(..) => true,
            Guest::Call(function, _) | Guest::CallOrdered(function, _, _) => {
                self.inline_offsets.contains_key(function)
            }
            Guest::InterfaceCall(targets, _, _) => targets.list().iter().any(|(_, function)| {
                self.inline_offsets.contains_key(function)
                    || self.lower.prepared_outputs[*function].is_some()
            }),
            Guest::TrapCall(_, _, value) | Guest::TrapFlat(_, value) => self.suspends(value),
            Guest::Block(code, result) => self.code_suspends(code) || self.suspends(result),
            _ => false,
        }
    }
    fn code_suspends(&self, code: &[Instruction]) -> bool {
        code.iter().any(|instruction| match instruction {
            Instruction::Let(_, value) | Instruction::Set(_, value) => self.suspends(value),
            Instruction::If(condition, yes, no) => {
                self.suspends(condition) || self.code_suspends(yes) || self.code_suspends(no)
            }
            _ => false,
        })
    }
    fn statements(&mut self, code: &[Instruction]) -> Result<bool, String> {
        let enclosing = self.lower.begin_statements();
        let ended = self.statement_list(code);
        self.lower.end_statements(enclosing);
        ended
    }
    fn statement_list(&mut self, code: &[Instruction]) -> Result<bool, String> {
        for (position, instruction) in code.iter().enumerate() {
            if self.lower.entered.is_none()
                && let Some(length) = self.lower.counters.hook(&code[position..])
            {
                let (hook, rest) = code[position..].split_at(length);
                return Ok(self.hook(hook)? || self.statement_list(rest)?);
            }
            match instruction {
                Instruction::Cover(site) => self.lower.cover(*site)?,
                Instruction::Let(index, value) | Instruction::Set(index, value)
                    if self.suspends(value) =>
                {
                    let value = self.root_value(value)?;
                    self.lower.store_local(*index, value)?;
                }
                Instruction::Eval(Guest::Cli(CliOp::Write(channel, newline), args)) => {
                    let [text] = args.as_slice() else {
                        return Err("E_CLI_WRITE_ARITY".into());
                    };
                    let text = self.root_value(text)?;
                    self.cli_write(*channel, *newline, text)?;
                }
                Instruction::Eval(Guest::Print(ty, stderr, newline, expression)) => {
                    let value = self.root_value(expression)?;
                    self.print_value(*ty, *stderr, *newline, value)?;
                }
                Instruction::Eval(Guest::Call(function, args))
                    if self.lower.prepared_outputs[*function].is_some() =>
                {
                    let output = self.lower.prepared_outputs[*function].unwrap();
                    let value = self.lower.call_guest(*function, args)?;
                    self.print_value(output.ty, output.stderr, output.newline, value)?;
                }
                Instruction::Eval(value) if self.suspends(value) => {
                    self.root_value(value)?;
                }
                Instruction::Throw(error) => {
                    let error = self.lower.expression(error)?;
                    self.lower.throw(error);
                    return Ok(true);
                }
                Instruction::Raise(error) => {
                    let error = self.lower.expression(error)?;
                    self.lower.raise(error);
                    return Ok(true);
                }
                Instruction::Panic(error) => {
                    let value = self.lower.expression(error)?;
                    self.lower.panic_with(error, value);
                    return Ok(true);
                }
                Instruction::Return(value) => {
                    let value = match value {
                        Some(value) => Some(self.root_value(value)?),
                        None => None,
                    };
                    self.finish_return(value)?;
                    return Ok(true);
                }
                Instruction::Loop(body, scoped) => {
                    let scoped = *scoped && self.may_scope_loop();
                    let frees = !scoped && self.mark_round(instruction);
                    let header = self.lower.builder.create_block();
                    let exit = self.lower.builder.create_block();
                    let next = if scoped || frees {
                        self.lower.builder.create_block()
                    } else {
                        header
                    };
                    self.lower.builder.ins().jump(header, &[]);
                    self.lower.builder.switch_to_block(header);
                    if scoped {
                        self.enter_loop_scratch()?;
                        self.scratch_loop_depth += 1;
                        self.channel_scratch_depth += 1;
                    }
                    self.lower.breaks.push(exit);
                    self.lower.continues.push(next);
                    let terminated = self.statements(body)?;
                    self.lower.breaks.pop();
                    self.lower.continues.pop();
                    if scoped {
                        self.scratch_loop_depth -= 1;
                        self.channel_scratch_depth -= 1;
                    }
                    if !terminated {
                        self.lower.builder.ins().jump(next, &[]);
                    }
                    if scoped || frees {
                        self.lower.builder.switch_to_block(next);
                        self.lower.builder.seal_block(next);
                        if scoped {
                            self.end_scratch()?;
                        } else {
                            self.end_round(instruction)?;
                        }
                        self.lower.builder.ins().jump(header, &[]);
                    }
                    self.lower.builder.seal_block(header);
                    self.lower.builder.switch_to_block(exit);
                    self.lower.builder.seal_block(exit);
                    if scoped {
                        self.end_scratch()?;
                    }
                    if position + 1 == code.len() && !loop_can_exit(body) {
                        self.lower.builder.ins().jump(self.lower.fail, &[]);
                        return Ok(true);
                    }
                }
                Instruction::Continue => {
                    self.finish_loop_exit(true)?;
                    return Ok(true);
                }
                Instruction::Break => {
                    self.finish_loop_exit(false)?;
                    return Ok(true);
                }
                Instruction::If(condition, yes, no) => {
                    let condition = self.root_value(condition)?;
                    let yes_block = self.lower.builder.create_block();
                    let no_block = self.lower.builder.create_block();
                    let join = self.lower.builder.create_block();
                    self.lower
                        .builder
                        .ins()
                        .brif(condition, yes_block, &[], no_block, &[]);
                    self.lower.builder.switch_to_block(yes_block);
                    self.lower.builder.seal_block(yes_block);
                    let yes_returns = self.statements(yes)?;
                    if !yes_returns {
                        self.lower.builder.ins().jump(join, &[]);
                    }
                    self.lower.builder.switch_to_block(no_block);
                    self.lower.builder.seal_block(no_block);
                    let no_returns = self.statements(no)?;
                    if !no_returns {
                        self.lower.builder.ins().jump(join, &[]);
                    }
                    if yes_returns && no_returns {
                        return Ok(true);
                    }
                    self.lower.builder.switch_to_block(join);
                    self.lower.builder.seal_block(join);
                }
                Instruction::For(init, condition, step, body, scoped) => {
                    let channel_scope = *scoped == LoopScratch::Channel;
                    let scoped = *scoped != LoopScratch::None && self.may_scope_loop();
                    self.statements(init)?;
                    let frees = !scoped && self.mark_round(instruction);
                    let header = self.lower.builder.create_block();
                    let loop_body = self.lower.builder.create_block();
                    let step_block = self.lower.builder.create_block();
                    let exit = self.lower.builder.create_block();
                    self.lower.builder.ins().jump(header, &[]);
                    self.lower.builder.switch_to_block(header);
                    let condition = self.root_value(condition)?;
                    self.lower
                        .builder
                        .ins()
                        .brif(condition, loop_body, &[], exit, &[]);
                    self.lower.builder.switch_to_block(loop_body);
                    self.lower.builder.seal_block(loop_body);
                    if scoped {
                        self.enter_loop_scratch()?;
                        self.scratch_loop_depth += 1;
                        self.channel_scratch_depth += usize::from(channel_scope);
                    }
                    self.lower.breaks.push(exit);
                    self.lower.continues.push(step_block);
                    let terminated = self.statements(body)?;
                    self.lower.breaks.pop();
                    self.lower.continues.pop();
                    if !terminated {
                        self.lower.builder.ins().jump(step_block, &[]);
                    }
                    self.lower.builder.switch_to_block(step_block);
                    self.lower.builder.seal_block(step_block);
                    self.statements(step)?;
                    if scoped {
                        self.scratch_loop_depth -= 1;
                        self.channel_scratch_depth -= usize::from(channel_scope);
                        self.end_scratch()?;
                    }
                    if frees {
                        self.end_round(instruction)?;
                    }
                    self.lower.builder.ins().jump(header, &[]);
                    self.lower.builder.seal_block(header);
                    self.lower.builder.switch_to_block(exit);
                    self.lower.builder.seal_block(exit);
                    if scoped {
                        self.end_scratch()?;
                    }
                }
                Instruction::ForEach(array_index, counter_index, element_index, array, body) => {
                    let token = self.root_value(array)?;
                    self.lower.store_local(*array_index, token)?;
                    let zero = constant(self.lower.builder, 0);
                    self.lower.store_local(*counter_index, zero)?;
                    let frees = self.mark_round(instruction);
                    let header = self.lower.builder.create_block();
                    let loop_body = self.lower.builder.create_block();
                    let step = self.lower.builder.create_block();
                    let exit = self.lower.builder.create_block();
                    self.lower.builder.ins().jump(header, &[]);
                    self.lower.builder.switch_to_block(header);
                    let token = self.lower.load_local(*array_index)?;
                    let counter = self.lower.load_local(*counter_index)?;
                    let len = self.lower.array_size(token)?;
                    let valid =
                        self.lower
                            .builder
                            .ins()
                            .icmp(IntCC::UnsignedLessThan, counter, len);
                    self.lower
                        .builder
                        .ins()
                        .brif(valid, loop_body, &[], exit, &[]);
                    self.lower.builder.switch_to_block(loop_body);
                    self.lower.builder.seal_block(loop_body);
                    let value = self.lower.array_read(token, counter)?;
                    self.lower.store_local(*element_index, value)?;
                    self.lower.breaks.push(exit);
                    self.lower.continues.push(step);
                    let terminated = self.statements(body)?;
                    self.lower.breaks.pop();
                    self.lower.continues.pop();
                    if !terminated {
                        self.lower.builder.ins().jump(step, &[]);
                    }
                    self.lower.builder.switch_to_block(step);
                    self.lower.builder.seal_block(step);
                    let counter = self.lower.load_local(*counter_index)?;
                    let next = self.lower.builder.ins().iadd_imm_s(counter, 1);
                    self.lower.store_local(*counter_index, next)?;
                    if frees {
                        self.end_round(instruction)?;
                    }
                    self.lower.builder.ins().jump(header, &[]);
                    self.lower.builder.seal_block(header);
                    self.lower.builder.switch_to_block(exit);
                    self.lower.builder.seal_block(exit);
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
                _ => {
                    if self.lower.statements(std::slice::from_ref(instruction))? {
                        return Err("E_HTTP_ROOT_UNEXPECTED_TERMINATOR".into());
                    }
                }
            }
        }
        Ok(false)
    }
}

impl<'a, 'b: 'a> Control<'a, 'b> for RootLower<'a, 'b, '_> {
    fn core(&mut self) -> &mut Lower<'a, 'b> {
        &mut self.lower
    }
    fn panics_skip_cleanup(&mut self) -> Value {
        // Only the runtime knows how this entry began. A scope that refuses a
        // task stops its body in the middle of one.
        let (in_actor, _) = cleanup_state(
            self.lower.builder,
            &self.lower.imports,
            self.program,
            self.context,
        );
        in_actor
    }
    fn cleanup_running(&mut self, begins: bool) {
        let Some(cli) = &self.lower.imports.cli else {
            return;
        };
        let runtime = cli.cleanup_running;
        let begins = constant(self.lower.builder, i64::from(begins));
        call(self.lower.builder, runtime, &[begins]);
    }
    fn close_task_scope(&mut self, scope: &Guest, cancel: Value) -> Result<(), String> {
        let runtime = self.lower.imports.v2.as_ref().ok_or("E_V2_RUNTIME")?;
        let (close, result) = (runtime.scope_close, runtime.scope_result);
        // The slot of the handle outlives a suspension, its value does not.
        let interrupted = self.lower.builder.create_block();
        let outer = std::mem::replace(&mut self.lower.fail, interrupted);
        let handle = self.value(scope)?;
        let (pc, resume) = self.resumes.add(self.lower.builder)?;
        let pc = constant(self.lower.builder, pc);
        let status = call(self.lower.builder, close, &[handle, cancel, pc]);
        self.await_stage(status, resume);
        let ready = self.lower.builder.create_block();
        self.lower.builder.ins().jump(ready, &[]);
        // Cancelled, or stopped by an outer scope, in the middle of the wait:
        // the tasks still end before any cleanup outside the scope.
        self.lower.fail = outer;
        self.lower.builder.switch_to_block(interrupted);
        self.lower.builder.seal_block(interrupted);
        let handle = self.value(scope)?;
        let (pc, resume) = self.resumes.add(self.lower.builder)?;
        let pc = constant(self.lower.builder, pc);
        let yes = constant(self.lower.builder, 1);
        let status = call(self.lower.builder, close, &[handle, yes, pc]);
        self.await_stage(status, resume);
        call(self.lower.builder, result, &[]);
        self.lower.builder.ins().jump(outer, &[]);
        self.lower.builder.switch_to_block(ready);
        self.lower.builder.seal_block(ready);
        let status = call(self.lower.builder, result, &[]);
        let failed = self.lower.builder.create_block();
        let done = self.lower.builder.create_block();
        let builder = &mut *self.lower.builder;
        let ended = builder.ins().icmp_imm_s(IntCC::Equal, status, 1);
        builder.ins().brif(ended, done, &[], failed, &[]);
        builder.switch_to_block(failed);
        builder.seal_block(failed);
        // The scope was stopped, and not the frame: what follows is a failure.
        if let Some((storage, offset)) = self.cancelled() {
            let none = constant(self.lower.builder, 0);
            let flags = MemFlagsData::new();
            self.lower.builder.ins().store(flags, none, storage, offset);
        }
        // Status 2 is what a task threw, 3 what it raised.
        for (kind, raises) in [(2, false), (3, true)] {
            let builder = &mut *self.lower.builder;
            let fails = builder.create_block();
            let next = builder.create_block();
            let this = builder.ins().icmp_imm_s(IntCC::Equal, status, kind);
            builder.ins().brif(this, fails, &[], next, &[]);
            builder.switch_to_block(fails);
            builder.seal_block(fails);
            // Cleanup outside the scope may replace the last host failure.
            let error = self.lower.cli_trapped_error()?;
            if raises {
                self.lower.raise(error);
            } else {
                self.lower.throw(error);
            }
            self.lower.builder.switch_to_block(next);
            self.lower.builder.seal_block(next);
        }
        self.lower.builder.ins().jump(self.lower.fail, &[]);
        self.lower.builder.switch_to_block(done);
        self.lower.builder.seal_block(done);
        Ok(())
    }
    fn run(&mut self, code: &[Instruction]) -> Result<bool, String> {
        self.statements(code)
    }
    fn value(&mut self, value: &Guest) -> Result<Value, String> {
        self.root_value(value)
    }
    fn complete(&mut self, value: Option<Value>) -> Result<(), String> {
        if let Some(join) = self.inline_returns.last().copied() {
            let value = value.unwrap_or_else(|| constant(self.lower.builder, 0));
            if self.channel_scratch_depth > self.inline_scratch_bases.last().copied().unwrap_or(0) {
                self.end_scratch()?;
            }
            self.lower
                .builder
                .ins()
                .jump(join, &[BlockArg::Value(value)]);
            return Ok(());
        }
        if let Some(out) = self.task_result {
            let value = value.unwrap_or_else(|| constant(self.lower.builder, 0));
            self.lower
                .builder
                .ins()
                .store(MemFlagsData::new(), value, out, 0);
            self.completed();
            return Ok(());
        }
        let Some(value) = value else {
            if !self.pipe_stage {
                self.retire_lane_arrays();
                self.end_scratch()?;
            }
            self.completed();
            return Ok(());
        };
        if self.lane_callback || self.pipe_stage {
            return Err("E_HTTP_SERVE_NONVOID_RETURN".into());
        }
        let set_exit = if let Some(cli) = &self.lower.imports.cli {
            cli.set_exit_code
        } else {
            self.lower
                .imports
                .http
                .as_ref()
                .ok_or("E_HTTP_ROOT_RUNTIME")?
                .set_exit_code
        };
        let status = call(self.lower.builder, set_exit, &[value]);
        self.lower.http_status(status);
        self.end_scratch()?;
        self.completed();
        Ok(())
    }
}
const WHOLE_LINES: &str = "E_HTTP_STDIO_PRINT: this runtime writes whole lines; use stdio.println";

fn refs_for_helpers(
    module: &mut ObjectModule,
    ctx: &mut cranelift_codegen::Context,
    ids: &[Option<FuncId>],
) -> Vec<Option<FuncRef>> {
    ids.iter()
        .map(|id| id.map(|id| module.declare_func_in_func(id, &mut ctx.func)))
        .collect()
}
fn refs_for_text(
    module: &mut ObjectModule,
    ctx: &mut cranelift_codegen::Context,
    texts: &BTreeMap<String, cranelift_module::DataId>,
) -> BTreeMap<String, cranelift_codegen::ir::GlobalValue> {
    texts
        .iter()
        .map(|(text, data)| {
            (
                text.clone(),
                module.declare_data_in_func(*data, &mut ctx.func),
            )
        })
        .collect()
}
fn root_storage(
    builder: &mut FunctionBuilder<'_>,
    runtime: FuncRef,
    context: Value,
    layout: RootLayout,
    fail: Block,
) -> Value {
    let slot =
        builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 3));
    let out = builder.ins().stack_addr(I64, slot, 0);
    let size = constant(builder, layout.bytes);
    let alignment = constant(builder, LOCAL_ALIGNMENT);
    let status = call(builder, runtime, &[context, size, alignment, out]);
    let success = builder.ins().icmp_imm_s(IntCC::Equal, status, 1);
    guard(builder, success, fail);
    builder.ins().load(I64, MemFlagsData::new(), out, 0)
}
/// Asks the runtime what a frame with cleanup needs to know on every entry:
/// whether it is code of an actor, as the mark in a call depth, and whether this
/// entry only delivers a cancellation. Asking also tells the runtime that
/// cancelling the frame has cleanup to run.
fn cleanup_state(
    b: &mut FunctionBuilder<'_>,
    refs: &Imports<FuncRef>,
    program: &Program,
    context: Value,
) -> (Value, Option<Value>) {
    let Some(cli) = refs.cli.as_ref().filter(|_| program.uses_cleanup) else {
        return (constant(b, 0), None);
    };
    let state = call(b, cli.cleanup_state, &[context]);
    let state = b.ins().uextend(I64, state);
    let in_actor = b.ins().band_imm_s(state, 1);
    let in_actor = b
        .ins()
        .ishl_imm_s(in_actor, control::IN_ACTOR.trailing_zeros() as i64);
    (in_actor, Some(b.ins().band_imm_s(state, 2)))
}
/// Keeps for the rest of the frame that this entry delivers a cancellation.
fn keep_cancelled(
    b: &mut FunctionBuilder<'_>,
    layout: RootLayout,
    storage: Value,
    cancelled: Option<Value>,
) {
    if let (Some(offset), Some(cancelled)) = (layout.cancelled, cancelled) {
        let flags = MemFlagsData::new();
        let before = b.ins().load(I64, flags, storage, offset);
        let cancelled = b.ins().bor(before, cancelled);
        b.ins().store(flags, cancelled, storage, offset);
    }
}

fn emit_root(
    module: &mut ObjectModule,
    imports: &Imports<FuncId>,
    graph: &FunctionGraph<'_>,
    program: &Program,
    texts: &BTreeMap<String, cranelift_module::DataId>,
) -> Result<(), String> {
    let function = &program.functions[program.entry];
    if function.parameters != 0 || !matches!(function.result, Ty::Void | Ty::Int) {
        return Err("E_HTTP_ROOT_SIGNATURE".into());
    }
    let (layout, inline_offsets, rounds) =
        RootLayout::for_function(function, imports.arrays.is_some(), program, graph)?;
    let step = declare(module, "atto_http_root_step_v1", Linkage::Local, 2, &[I64])?;
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(step)
        .signature
        .clone();
    let refs = imports.references(module, &mut ctx);
    let functions = refs_for_helpers(module, &mut ctx, graph.ids);
    let serve_callbacks = serve_refs(module, &mut ctx, graph);
    let task_callbacks = task_refs(module, &mut ctx, graph);
    let (task_v2_prepare, value_layouts, array_access) = v2_refs(module, &mut ctx, graph);
    let counters = graph.counters(module, &mut ctx);
    let text = refs_for_text(module, &mut ctx, texts);
    let mut fbctx = FunctionBuilderContext::new();
    let mut builder = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = builder.create_block();
    let dispatch = builder.create_block();
    let start = builder.create_block();
    let fail = builder.create_block();
    let uncaught = builder.create_block();
    builder.append_block_param(uncaught, I64);
    builder.append_block_params_for_function_params(entry);
    builder.switch_to_block(entry);
    builder.seal_block(entry);
    let context = builder.block_params(entry)[0];
    let pc = builder.block_params(entry)[1];
    let storage = root_storage(
        &mut builder,
        if let Some(cli) = &refs.cli {
            cli.root_storage
        } else {
            refs.http
                .as_ref()
                .ok_or("E_HTTP_ROOT_RUNTIME")?
                .root_storage
        },
        context,
        layout,
        fail,
    );
    let array_context = layout
        .array_offset
        .map(|offset| builder.ins().iadd_imm_s(storage, i64::from(offset)));
    let (in_actor, cancelled) = cleanup_state(&mut builder, &refs, program, context);
    keep_cancelled(&mut builder, layout, storage, cancelled);
    let depth = control::entry_depth(&mut builder, &refs, 0);
    let depth = builder.ins().bor(depth, in_actor);
    builder.ins().jump(dispatch, &[]);
    builder.switch_to_block(start);
    let initialized = builder
        .ins()
        .load(I64, MemFlagsData::new(), storage, layout.initialized);
    zero_guard(&mut builder, initialized, fail);
    let one = constant(&mut builder, 1);
    builder
        .ins()
        .store(MemFlagsData::new(), one, storage, layout.initialized);
    if let Some(arrays) = array_context {
        init_array_context(&mut builder, arrays);
        if program.uses_cli {
            let scratch = builder.ins().iadd_imm_s(storage, i64::from(layout.scratch));
            builder
                .ins()
                .store(MemFlagsData::new(), context, arrays, ARRAY_CLI_ROOT);
            builder
                .ins()
                .store(MemFlagsData::new(), scratch, arrays, ARRAY_CLI_SCRATCH);
        }
    }
    let lower = Lower {
        builder: &mut builder,
        imports: refs,
        functions,
        prepared_outputs: graph.prepared.to_vec(),
        serve_callbacks,
        task_callbacks,
        task_v2_prepare,
        value_layouts,
        array_access,
        texts: text,
        locals: LocalStorage::Root(storage, 0),
        array_context,
        array_frame: None,
        actor_heap: None,
        counters,
        row: None,
        entered: None,
        statement: Default::default(),
        depth,
        breaks: Vec::new(),
        continues: Vec::new(),
        fail,
        exception: program.uses_cli.then_some(uncaught),
        raised: program.uses_cli.then_some(uncaught),
        protects: Vec::new(),
    };
    let mut root = RootLower {
        lower,
        context,
        storage,
        layout,
        resumes: ResumeTable::new(),
        program,
        inline_offsets,
        rounds,
        inline_active: Vec::new(),
        recursive: graph.recursive.clone(),
        lane_callback: false,
        pipe_stage: false,
        task_result: None,
        inline_returns: vec![],
        scratch_loop_depth: 0,
        channel_scratch_depth: 0,
        inline_scratch_bases: vec![],
    };
    let counted = root.enter_frame(&function.body);
    if !root
        .statements(&function.body)
        .map_err(|error| format!("{error} in root main"))?
    {
        return Err("E_HTTP_ROOT_MISSING_TERMINATOR".into());
    }
    root.leave_frame(counted);
    if program.uses_cli {
        // The root has no parent: record what ended it for the report.
        let lower = &mut root.lower;
        lower.builder.switch_to_block(uncaught);
        lower.builder.seal_block(uncaught);
        lower.exception = None;
        lower.raised = None;
        let error = lower.builder.block_params(uncaught)[0];
        let error = lower.caught_error(error)?;
        let name = lower.error_name(&program.errors, error)?;
        let report = lower
            .imports
            .cli
            .as_ref()
            .ok_or("E_CLI_RUNTIME")?
            .root_error;
        call(lower.builder, report, &[error, name]);
        lower.builder.ins().jump(fail, &[]);
    }
    let resumes = root.resumes;
    let machine = resumes.dispatch(&mut builder, dispatch, start, pc, cancelled, fail)?;
    let machine = layout.checked(machine, storage, false);
    builder.switch_to_block(fail);
    builder.seal_block(fail);
    let failed = constant(&mut builder, ROOT_FAILED);
    builder.ins().return_(&[failed]);
    builder.finalize(module.target_config());
    resume_check::check(module.declarations(), step, &ctx.func, &machine)?;
    module
        .define_function(step, &mut ctx)
        .map_err(|e| e.to_string())?;
    let entries = if program.uses_cli {
        [
            ("oreslang_source_main_init", 1),
            ("oreslang_source_main_resume", 2),
        ]
    } else {
        [
            ("oreslang_source_http_main_init", 1),
            ("oreslang_source_http_main_resume", 2),
        ]
    };
    for (name, parameters) in entries {
        let id = declare(module, name, Linkage::Export, parameters, &[I64])?;
        let mut ctx = module.make_context();
        ctx.func.signature = module
            .declarations()
            .get_function_decl(id)
            .signature
            .clone();
        let step = module.declare_func_in_func(step, &mut ctx.func);
        let mut fbctx = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
        let entry = builder.create_block();
        let fail = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        builder.switch_to_block(entry);
        builder.seal_block(entry);
        let context = builder.block_params(entry)[0];
        let pc = if parameters == 1 {
            constant(&mut builder, 0)
        } else {
            let pc = builder.block_params(entry)[1];
            let positive = builder.ins().icmp_imm_s(IntCC::SignedGreaterThan, pc, 0);
            guard(&mut builder, positive, fail);
            pc
        };
        let result = call(&mut builder, step, &[context, pc]);
        builder.ins().return_(&[result]);
        builder.switch_to_block(fail);
        builder.seal_block(fail);
        let result = constant(&mut builder, ROOT_FAILED);
        builder.ins().return_(&[result]);
        builder.finalize(module.target_config());
        module
            .define_function(id, &mut ctx)
            .map_err(|e| e.to_string())?;
    }
    emit_root_retire(module, imports, layout)?;
    for index in &program.serve_callbacks {
        emit_serve_lane(module, imports, graph, program, *index, layout, texts)?;
    }
    Ok(())
}
fn emit_serve_lane(
    module: &mut ObjectModule,
    imports: &Imports<FuncId>,
    graph: &FunctionGraph<'_>,
    program: &Program,
    index: usize,
    parent_layout: RootLayout,
    texts: &BTreeMap<String, cranelift_module::DataId>,
) -> Result<(), String> {
    let function = &program.functions[index];
    if function.parameters != 2
        || !function.suspends
        || function.result != Ty::Void
        || !matches!(function.local_types[0], Ty::Class(_))
        || function.local_types[1] != Ty::HttpExchange
        || function.local_types.iter().skip(2).any(|ty| {
            !matches!(
                ty,
                Ty::Int
                    | Ty::Text
                    | Ty::Bool
                    | Ty::Double
                    | Ty::HttpExchange
                    | Ty::HttpServer
                    | Ty::HttpHandler
                    | Ty::Future(_)
            )
        })
    {
        return Err("E_HTTP_SERVE_LANE_LOCAL_OWNERSHIP".into());
    }
    let (layout, inline_offsets, rounds) =
        RootLayout::for_function(function, false, program, graph)?;
    let (step, retire) = *graph.serve.get(&index).ok_or("E_HTTP_SERVE_CALLBACK")?;
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(step)
        .signature
        .clone();
    let refs = imports.references(module, &mut ctx);
    let functions = refs_for_helpers(module, &mut ctx, graph.ids);
    let serve_callbacks = serve_refs(module, &mut ctx, graph);
    let task_callbacks = task_refs(module, &mut ctx, graph);
    let (task_v2_prepare, value_layouts, array_access) = v2_refs(module, &mut ctx, graph);
    let counters = graph.counters(module, &mut ctx);
    let text = refs_for_text(module, &mut ctx, texts);
    let mut fbctx = FunctionBuilderContext::new();
    let mut builder = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = builder.create_block();
    let dispatch = builder.create_block();
    let start = builder.create_block();
    let fail = builder.create_block();
    builder.append_block_params_for_function_params(entry);
    builder.switch_to_block(entry);
    builder.seal_block(entry);
    let context = builder.block_params(entry)[0];
    let receiver = builder.block_params(entry)[1];
    let exchange = builder.block_params(entry)[2];
    let pc = builder.block_params(entry)[3];
    let http = refs.http.as_ref().ok_or("E_HTTP_SERVE_RUNTIME")?;
    let storage = root_storage(&mut builder, http.root_storage, context, layout, fail);
    let array_context = if let Some(offset) = parent_layout.array_offset {
        let parent = root_storage(
            &mut builder,
            http.root_parent_storage,
            context,
            parent_layout,
            fail,
        );
        let table = builder.ins().iadd_imm_s(parent, i64::from(offset));
        begin_array_scratch(&mut builder, table, fail);
        Some(table)
    } else {
        None
    };
    let depth = control::entry_depth(&mut builder, &refs, 0);
    builder.ins().jump(dispatch, &[]);
    builder.switch_to_block(start);
    let initialized = builder
        .ins()
        .load(I64, MemFlagsData::new(), storage, layout.initialized);
    zero_guard(&mut builder, initialized, fail);
    let one = constant(&mut builder, 1);
    builder
        .ins()
        .store(MemFlagsData::new(), one, storage, layout.initialized);
    builder
        .ins()
        .store(MemFlagsData::new(), receiver, storage, 0);
    builder
        .ins()
        .store(MemFlagsData::new(), exchange, storage, 8);
    let lower = Lower {
        builder: &mut builder,
        imports: refs,
        functions,
        prepared_outputs: graph.prepared.to_vec(),
        serve_callbacks,
        task_callbacks,
        task_v2_prepare,
        value_layouts,
        array_access,
        texts: text,
        locals: LocalStorage::Root(storage, 0),
        array_context,
        array_frame: None,
        actor_heap: None,
        counters,
        row: None,
        entered: None,
        statement: Default::default(),
        depth,
        breaks: Vec::new(),
        continues: Vec::new(),
        fail,
        exception: None,
        raised: None,
        protects: Vec::new(),
    };
    let mut lane = RootLower {
        lower,
        context,
        storage,
        layout,
        resumes: ResumeTable::new(),
        program,
        inline_offsets,
        rounds,
        inline_active: Vec::new(),
        recursive: graph.recursive.clone(),
        lane_callback: true,
        pipe_stage: false,
        task_result: None,
        inline_returns: vec![],
        scratch_loop_depth: 0,
        channel_scratch_depth: 0,
        inline_scratch_bases: vec![],
    };
    if !lane
        .statements(&function.body)
        .map_err(|error| format!("{error} in serve callback {index}"))?
    {
        return Err("E_HTTP_SERVE_LANE_TERMINATOR".into());
    }
    let resumes = lane.resumes;
    let machine = resumes.dispatch(&mut builder, dispatch, start, pc, None, fail)?;
    let machine = layout.checked(machine, storage, false);
    builder.switch_to_block(fail);
    builder.seal_block(fail);
    let failed = constant(&mut builder, ROOT_FAILED);
    builder.ins().return_(&[failed]);
    builder.finalize(module.target_config());
    resume_check::check(module.declarations(), step, &ctx.func, &machine)?;
    module
        .define_function(step, &mut ctx)
        .map_err(|e| e.to_string())?;
    // On cancellation/failure the adapter retires the exact lane before
    // admitting another physical dispatch. An active compiler array mark
    // can therefore belong only to this terminating segment.
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(retire)
        .signature
        .clone();
    let refs = imports.references(module, &mut ctx);
    let mut fbctx = FunctionBuilderContext::new();
    let mut builder = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = builder.create_block();
    let done = builder.create_block();
    builder.append_block_params_for_function_params(entry);
    builder.switch_to_block(entry);
    builder.seal_block(entry);
    if let (Some(offset), Some(arrays)) = (parent_layout.array_offset, &refs.arrays) {
        let context = builder.block_params(entry)[0];
        let parent = root_storage(
            &mut builder,
            refs.http
                .as_ref()
                .ok_or("E_HTTP_SERVE_RUNTIME")?
                .root_parent_storage,
            context,
            parent_layout,
            done,
        );
        let table = builder.ins().iadd_imm_s(parent, i64::from(offset));
        end_array_scratch(&mut builder, arrays, table);
    }
    builder.ins().jump(done, &[]);
    builder.switch_to_block(done);
    builder.seal_block(done);
    builder.ins().return_(&[]);
    builder.finalize(module.target_config());
    module
        .define_function(retire, &mut ctx)
        .map_err(|e| e.to_string())
}

fn emit_root_retire(
    module: &mut ObjectModule,
    imports: &Imports<FuncId>,
    layout: RootLayout,
) -> Result<(), String> {
    let id = declare(
        module,
        if imports.cli.is_some() {
            "oreslang_source_main_retire"
        } else {
            "oreslang_source_http_main_retire"
        },
        Linkage::Export,
        1,
        &[],
    )?;
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(id)
        .signature
        .clone();
    let refs = imports.references(module, &mut ctx);
    let mut fbctx = FunctionBuilderContext::new();
    let mut builder = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = builder.create_block();
    let done = builder.create_block();
    builder.append_block_params_for_function_params(entry);
    builder.switch_to_block(entry);
    builder.seal_block(entry);
    let context = builder.block_params(entry)[0];
    let storage = root_storage(
        &mut builder,
        if let Some(cli) = &refs.cli {
            cli.root_storage
        } else {
            refs.http
                .as_ref()
                .ok_or("E_HTTP_ROOT_RUNTIME")?
                .root_storage
        },
        context,
        layout,
        done,
    );
    if let (Some(offset), Some(arrays)) = (layout.array_offset, &refs.arrays) {
        let array_context = builder.ins().iadd_imm_s(storage, i64::from(offset));
        close_arrays(&mut builder, arrays, array_context);
    }
    builder.ins().jump(done, &[]);
    builder.switch_to_block(done);
    builder.seal_block(done);
    builder.ins().return_(&[]);
    builder.finalize(module.target_config());
    module
        .define_function(id, &mut ctx)
        .map_err(|e| e.to_string())
}

fn local_reads(expression: &Guest, reads: &mut BTreeSet<usize>) {
    match expression {
        Guest::StateGuard(body, value)
        | Guest::ActorInline(body, value)
        | Guest::Block(body, value) => {
            local_reads(value, reads);
            statement_reads(body, reads);
        }
        Guest::Local(index) | Guest::Viewed(index) => {
            reads.insert(*index);
        }
        Guest::HttpServe(_, server, receiver, lanes) => {
            for value in [server, receiver, lanes] {
                local_reads(value, reads);
            }
        }
        Guest::Unary(_, value)
        | Guest::Field(_, _, value)
        | Guest::TextField(_, _, value)
        | Guest::ArraySize(value)
        | Guest::ArrayView(value)
        | Guest::TextLength(value)
        | Guest::TextCodepoints(value)
        | Guest::TextFromCodepoints(_, value)
        | Guest::SumTest(_, _, value)
        | Guest::SumUnwrap(_, _, value)
        | Guest::Print(_, _, _, value)
        | Guest::ToText(_, value)
        | Guest::InterfaceCast(value)
        | Guest::Await(_, value)
        | Guest::ArrayPop(_, value) => local_reads(value, reads),
        Guest::Binary(_, lhs, rhs)
        | Guest::Row(lhs, rhs)
        | Guest::ArrayGet(lhs, rhs)
        | Guest::ArrayGetCopy(_, lhs, rhs)
        | Guest::ProductIndex(_, _, lhs, rhs)
        | Guest::ArrayAdd(lhs, rhs, _)
        | Guest::FlatArrayAdd(_, lhs, rhs)
        | Guest::StartsWith(lhs, rhs)
        | Guest::TextContains(lhs, rhs)
        | Guest::TextSplit(lhs, rhs) => {
            local_reads(lhs, reads);
            local_reads(rhs, reads);
        }
        Guest::Choose(condition, yes, no)
        | Guest::Replace(condition, yes, no)
        | Guest::ArraySet(condition, yes, no, _)
        | Guest::FlatArraySet(_, condition, yes, no) => {
            local_reads(condition, reads);
            local_reads(yes, reads);
            local_reads(no, reads);
        }
        Guest::InterfaceCall(_, receiver, args) => {
            local_reads(receiver, reads);
            for arg in args {
                local_reads(arg, reads);
            }
        }
        Guest::PipeOpen(source, actors, _, _) => {
            local_reads(source, reads);
            for actor in actors {
                local_reads(actor, reads);
            }
        }
        Guest::StreamSink(source, stages, _, _, _, _, _) => {
            local_reads(source, reads);
            for stage in stages {
                local_reads(&stage.expression, reads);
                reads.remove(&stage.local);
            }
        }
        Guest::CliStaticSelect(_, _, streams, arms) => {
            for stream in streams {
                local_reads(stream, reads);
            }
            for (local, arm) in arms {
                local_reads(arm, reads);
                reads.remove(local);
            }
        }
        Guest::ChannelNew(_, value)
        | Guest::TrapCall(_, _, value)
        | Guest::TrapFlat(_, value)
        | Guest::TrapAwait(_, value) => local_reads(value, reads),
        Guest::HeldAwait(future, _, _) => local_reads(future, reads),
        Guest::CliMixedSelect(streams, arms, _, _) => {
            for (_, stream) in streams {
                local_reads(stream, reads);
            }
            for (local, arm) in arms {
                local_reads(arm, reads);
                reads.remove(local);
            }
        }
        Guest::SuspCall(_, args)
        | Guest::TaskSpawnV3(_, _, _, _, _, _, args)
        | Guest::TaskSpawnV2(_, _, _, _, _, args)
        | Guest::TaskSpawn(_, _, _, _, args)
        | Guest::Cli(_, args)
        | Guest::Call(_, args)
        | Guest::CallOrdered(_, args, _)
        | Guest::New(_, _, args)
        | Guest::ArrayNew(args)
        | Guest::Product(_, args)
        | Guest::Http(_, args) => {
            for arg in args {
                local_reads(arg, reads);
            }
        }
        Guest::Sum(_, _, payload) => {
            if let Some(value) = payload {
                local_reads(value, reads);
            }
        }
        Guest::Int(_) | Guest::Text(_) | Guest::Process(_) => {}
    }
}
fn statement_reads(code: &[Instruction], reads: &mut BTreeSet<usize>) {
    // Guard bodies are synchronous and do not bind locals.
    let next = live_before(code, reads, reads);
    *reads = next;
}

fn loop_live(body: &[Instruction], after: &BTreeSet<usize>) -> BTreeSet<usize> {
    let mut live = after.clone();
    loop {
        let mut next = live_before(body, &live, after);
        next.extend(after);
        if next == live {
            return next;
        }
        live = next;
    }
}

fn for_live(
    condition: &Guest,
    step: &[Instruction],
    body: &[Instruction],
    after: &BTreeSet<usize>,
) -> BTreeSet<usize> {
    let mut live = after.clone();
    local_reads(condition, &mut live);
    loop {
        let step_live = live_before(step, &live, after);
        let mut next = live_before(body, &step_live, after);
        next.extend(after);
        local_reads(condition, &mut next);
        if next == live {
            return next;
        }
        live = next;
    }
}

fn live_before(
    code: &[Instruction],
    after: &BTreeSet<usize>,
    break_exit: &BTreeSet<usize>,
) -> BTreeSet<usize> {
    let mut live = after.clone();
    for statement in code.iter().rev() {
        match statement {
            Instruction::Let(index, value) | Instruction::Set(index, value) => {
                live.remove(index);
                local_reads(value, &mut live);
            }
            Instruction::Eval(value) | Instruction::DropArray(value) => {
                local_reads(value, &mut live)
            }
            Instruction::Return(value) => {
                live.clear();
                if let Some(value) = value {
                    local_reads(value, &mut live);
                }
            }
            Instruction::Panic(value) | Instruction::Throw(value) | Instruction::Raise(value) => {
                live.clear();
                local_reads(value, &mut live);
            }
            Instruction::SetField(_, _, _, receiver, value, _) => {
                local_reads(receiver, &mut live);
                local_reads(value, &mut live);
            }
            Instruction::If(condition, yes, no) => {
                let mut joined = live_before(yes, &live, break_exit);
                joined.extend(live_before(no, &live, break_exit));
                local_reads(condition, &mut joined);
                live = joined;
            }
            Instruction::Loop(body, _) => live = loop_live(body, &live),
            Instruction::Cover(_) => {}
            Instruction::Break | Instruction::Continue => live = break_exit.clone(),
            // These general loop/catch forms are not yet suspendable actor
            // control regions. Keep their analysis conservative.
            Instruction::For(init, condition, step, body, _) => {
                let header = for_live(condition, step, body, &live);
                live = live_before(init, &header, break_exit);
            }
            Instruction::ForEach(_, _, _, array, body) => {
                live.extend(live_before(body, &live, break_exit));
                local_reads(array, &mut live);
            }
            Instruction::Protect(body, kind, value, cleanup, _) => {
                // Every exit of the body runs the cleanup.
                live.extend(break_exit.iter().copied());
                let mut cleanup = live_before(cleanup, &live, break_exit);
                cleanup.remove(kind);
                cleanup.remove(value);
                live = live_before(body, &cleanup, &cleanup);
                live.extend(cleanup);
            }
            Instruction::Try(body, failure, catch) => {
                let mut on_failure = live_before(catch, &live, break_exit);
                on_failure.remove(failure);
                live.extend(on_failure);
                live = live_before(body, &live, break_exit);
            }
        }
    }
    live
}

struct ActorLower<'a, 'b, 'p> {
    lower: Lower<'a, 'b>,
    actor: &'p ActorSignature,
    function: &'p Function,
    resumes: ResumeTable,
    initialized: BTreeSet<usize>,
    wait: Variable,
    record_open: Value,
    invocation: Option<Value>,
    break_reads: Vec<BTreeSet<usize>>,
    /// Where the step itself fails. `lower.fail` may be a `finally` of the guest.
    fail: Block,
}
impl<'a, 'b: 'a> Control<'a, 'b> for ActorLower<'a, 'b, '_> {
    fn core(&mut self) -> &mut Lower<'a, 'b> {
        &mut self.lower
    }
    // Only for receives that keep their locals in invocation storage, where
    // nothing has to be saved across a suspension.
    fn run(&mut self, code: &[Instruction]) -> Result<bool, String> {
        let before = self.initialized.clone();
        let ends = self.statements(code, &BTreeSet::new())?;
        self.initialized = before;
        Ok(ends)
    }
    fn value(&mut self, value: &Guest) -> Result<Value, String> {
        self.lower.expression(value)
    }
    fn complete(&mut self, value: Option<Value>) -> Result<(), String> {
        if let Some(value) = value {
            let runtime = self
                .lower
                .imports
                .http
                .as_ref()
                .ok_or("E_HTTP_ACTOR_RUNTIME")?;
            let status = call(self.lower.builder, runtime.unary_return, &[value]);
            self.lower.http_status(status);
        }
        self.cleanup()
    }
}
impl ActorLower<'_, '_, '_> {
    /// Throws the error that a failed client operation left in its future.
    fn client_exception(&mut self, future: Value) -> Result<(), String> {
        if self.lower.exception.is_some() {
            let function = self
                .lower
                .imports
                .http
                .as_ref()
                .and_then(|http| http.client)
                .ok_or("E_HTTP_CLIENT_RUNTIME")?
                .take_error;
            let code = self.lower.cli_stack(1);
            let message = self.lower.cli_stack(1);
            let status = call(self.lower.builder, function, &[future, code, message]);
            let ready = self.lower.builder.ins().icmp_imm_s(IntCC::Equal, status, 1);
            guard(self.lower.builder, ready, self.lower.fail);
            let code = self
                .lower
                .builder
                .ins()
                .load(I64, MemFlagsData::new(), code, 0);
            let message = self
                .lower
                .builder
                .ins()
                .load(I64, MemFlagsData::new(), message, 0);
            let error = self.lower.allocate_record(
                crate::nominal_frontend::ERROR_SCHEMA,
                0,
                &[code, message],
            )?;
            self.lower.throw(error);
        } else {
            let error = constant(self.lower.builder, control::HOST_FAILURE);
            self.lower.throw(error);
        }
        Ok(())
    }
    fn trap_await(&mut self, trap: &Guest, live: &BTreeSet<usize>) -> Result<Value, String> {
        let (schema, awaited, layers) = awaited_trap(trap).ok_or("E_HTTP_ACTOR_TRAP_AWAIT")?;
        if self.invocation.is_none() {
            return Err("E_HTTP_ACTOR_TRAP_REQUIRES_TYPED_INVOCATION".into());
        }
        let Guest::Await(ty, future) = awaited else {
            return Err("E_HTTP_ACTOR_TRAP_AWAIT".into());
        };
        let thrown = self.lower.builder.create_block();
        self.lower.builder.append_block_param(thrown, I64);
        let join = self.lower.builder.create_block();
        self.lower.builder.append_block_param(join, I64);
        let outer = self.lower.exception.replace(thrown);
        let value = self.await_value(*ty, future, live)?;
        self.lower.exception = outer;
        let tag = constant(self.lower.builder, 1);
        let result = self.lower.allocate_record(schema, 0, &[tag, value])?;
        self.lower
            .builder
            .ins()
            .jump(join, &[BlockArg::Value(result)]);
        self.lower.builder.switch_to_block(thrown);
        self.lower.builder.seal_block(thrown);
        self.lower.caught();
        let error = self.lower.builder.block_params(thrown)[0];
        let error = self.lower.caught_error(error)?;
        let tag = constant(self.lower.builder, 0);
        let result = self.lower.allocate_record(schema, 0, &[tag, error])?;
        self.lower
            .builder
            .ins()
            .jump(join, &[BlockArg::Value(result)]);
        self.lower.builder.switch_to_block(join);
        self.lower.builder.seal_block(join);
        let result = self.lower.builder.block_params(join)[0];
        match layers {
            Some(layers) => self.lower.trap_flat(layers, result),
            None => Ok(result),
        }
    }
    fn saved_local(&mut self, index: usize, value: Value) -> Result<(), String> {
        if let Some(storage) = self.invocation {
            self.lower
                .builder
                .ins()
                .store(MemFlagsData::new(), value, storage, (index * 8) as i32);
            return Ok(());
        }
        let runtime = self
            .lower
            .imports
            .http
            .as_ref()
            .ok_or("E_HTTP_ACTOR_RUNTIME")?;
        let index = constant(self.lower.builder, index as i64);
        let status = call(self.lower.builder, runtime.actor_store, &[index, value]);
        self.lower.http_status(status);
        Ok(())
    }
    fn restore_local(&mut self, index: usize) -> Result<Value, String> {
        if let Some(storage) = self.invocation {
            return Ok(self.lower.builder.ins().load(
                I64,
                MemFlagsData::new(),
                storage,
                (index * 8) as i32,
            ));
        }
        let function = self
            .lower
            .imports
            .http
            .as_ref()
            .ok_or("E_HTTP_ACTOR_RUNTIME")?
            .actor_load;
        let index = constant(self.lower.builder, index as i64);
        Ok(self.lower.http_out(function, vec![index]))
    }
    fn resume_safe(&self, index: usize) -> bool {
        if self.invocation.is_some() {
            return !matches!(self.function.local_types[index], Ty::Void | Ty::PipePlan(_));
        }
        matches!(
            self.function.local_types[index],
            Ty::Int
                | Ty::Bool
                | Ty::Double
                | Ty::Text
                | Ty::Enum(_)
                | Ty::Data(_)
                | Ty::Worker(_)
                | Ty::HttpExchange
                | Ty::HttpRequest
                | Ty::ActorMailString
                | Ty::ActorMailHttpRequest
                | Ty::Future(_)
        )
    }
    fn cleanup(&mut self) -> Result<(), String> {
        if self.invocation.is_none() {
            if let (Some(arrays), Some(context)) =
                (&self.lower.imports.arrays, self.lower.array_context)
            {
                close_arrays(self.lower.builder, arrays, context);
            }
            let status = call(self.lower.builder, self.lower.imports.end, &[]);
            let zero = constant(self.lower.builder, 0);
            self.lower
                .builder
                .ins()
                .store(MemFlagsData::new(), zero, self.record_open, 0);
            zero_guard(self.lower.builder, status, self.lower.fail);
        }
        let pop = self
            .lower
            .imports
            .http
            .as_ref()
            .ok_or("E_HTTP_ACTOR_RUNTIME")?
            .frame_pop;
        let status = call(self.lower.builder, pop, &[]);
        // The step is over: it parked or returned. A refusal here must not
        // reach a handler or a `finally` of the guest, which would run the
        // frame again.
        let closed = self.lower.builder.ins().icmp_imm_s(IntCC::Equal, status, 1);
        guard(self.lower.builder, closed, self.fail);
        let done = constant(self.lower.builder, 0);
        self.lower.builder.ins().return_(&[done]);
        Ok(())
    }
    fn await_value(
        &mut self,
        ty: Ty,
        expression: &Guest,
        live_after: &BTreeSet<usize>,
    ) -> Result<Value, String> {
        if let Guest::Http(op @ (HttpOp::Sleep | HttpOp::Cooperate), args) = expression {
            let cooperative = *op == HttpOp::Cooperate;
            if ty != Ty::Void || args.len() != usize::from(!cooperative) {
                return Err("E_HTTP_TIMER_TYPE".into());
            }
            let delay = if cooperative {
                None
            } else {
                Some(self.lower.expression(&args[0])?)
            };
            let mut live = Vec::new();
            for index in live_after {
                if !self.initialized.contains(index) {
                    continue;
                }
                if !self.resume_safe(*index) {
                    return Err(format!("E_HTTP_ACTOR_SUSPENDED_OWNER local {index}"));
                }
                let value = self.lower.load_local(*index)?;
                self.saved_local(*index, value)?;
                live.push(*index);
            }
            let (pc, resume) = self.resumes.add(self.lower.builder)?;
            let pc = constant(self.lower.builder, pc);
            let runtime = self
                .lower
                .imports
                .http
                .as_ref()
                .ok_or("E_HTTP_ACTOR_RUNTIME")?;
            let status = if let Some(delay) = delay {
                call(self.lower.builder, runtime.timer_suspend, &[delay, pc])
            } else {
                call(self.lower.builder, runtime.cooperate_suspend, &[pc])
            };
            self.resumes.requested(resume, status, None);
            self.lower.http_status(status);
            self.cleanup()?;
            self.lower.builder.switch_to_block(resume);
            for index in live {
                let value = self.restore_local(index)?;
                self.lower.store_local(index, value)?;
            }
            return Ok(constant(self.lower.builder, 0));
        }
        let future = self.lower.expression(expression)?;
        self.lower.builder.def_var(self.wait, future);
        let mut live = Vec::new();
        for index in live_after {
            if !self.initialized.contains(index) {
                continue;
            }
            if !self.resume_safe(*index) {
                return Err(format!(
                    "E_HTTP_ACTOR_SUSPENDED_OWNER local {} {:?}",
                    index, self.function.local_types[*index]
                ));
            }
            let value = self.lower.load_local(*index)?;
            self.saved_local(*index, value)?;
            live.push(*index);
        }
        let wait_slot = self.function.locals;
        self.saved_local(wait_slot, future)?;
        let (pc, resume) = self.resumes.add(self.lower.builder)?;
        let pc = constant(self.lower.builder, pc);
        let function = self
            .lower
            .imports
            .http
            .as_ref()
            .ok_or("E_HTTP_ACTOR_RUNTIME")?
            .await_future;
        let status = call(self.lower.builder, function, &[future, pc]);
        self.resumes.requested(resume, status, Some(status));
        let join = self.lower.builder.create_block();
        let not_ready = self.lower.builder.create_block();
        let ready = self
            .lower
            .builder
            .ins()
            .icmp_imm_s(IntCC::Equal, status, AWAIT_READY);
        self.lower
            .builder
            .ins()
            .brif(ready, join, &[], not_ready, &[]);
        self.lower.builder.switch_to_block(not_ready);
        self.lower.builder.seal_block(not_ready);
        let parked = self
            .lower
            .builder
            .ins()
            .icmp_imm_s(IntCC::Equal, status, AWAIT_PARKED);
        let park = self.lower.builder.create_block();
        let rejected = self.lower.builder.create_block();
        self.lower
            .builder
            .ins()
            .brif(parked, park, &[], rejected, &[]);
        self.lower.builder.switch_to_block(park);
        self.lower.builder.seal_block(park);
        self.cleanup()?;
        self.lower.builder.switch_to_block(rejected);
        self.lower.builder.seal_block(rejected);
        self.lower.failure(control::Reason::Other);
        let thrown = self
            .lower
            .builder
            .ins()
            .icmp_imm_s(IntCC::Equal, status, AWAIT_THROW);
        if self.invocation.is_some() {
            let error = self.lower.builder.create_block();
            self.lower
                .builder
                .ins()
                .brif(thrown, error, &[], self.lower.fail, &[]);
            self.lower.builder.switch_to_block(error);
            self.lower.builder.seal_block(error);
            self.client_exception(future)?;
        } else {
            let error = constant(self.lower.builder, control::HOST_FAILURE);
            let (target, args) = self.lower.edge(self.lower.exception, error);
            self.lower
                .builder
                .ins()
                .brif(thrown, target, &args, self.lower.fail, &[]);
        }
        // Only the scheduler-dispatched resume block loads persisted slots.
        // A ready future continues with the original SSA values.
        self.lower.builder.switch_to_block(resume);
        for index in live {
            let value = self.restore_local(index)?;
            self.lower.store_local(index, value)?;
        }
        let future = self.restore_local(wait_slot)?;
        self.lower.builder.def_var(self.wait, future);
        self.lower.builder.ins().jump(join, &[]);
        self.lower.builder.switch_to_block(join);
        self.lower.builder.seal_block(join);
        let future = self.lower.builder.use_var(self.wait);
        if let Some(client) = self
            .lower
            .imports
            .http
            .as_ref()
            .and_then(|http| http.client)
        {
            let status = call(self.lower.builder, client.result_status, &[future]);
            let ready = self
                .lower
                .builder
                .ins()
                .icmp_imm_s(IntCC::Equal, status, AWAIT_READY);
            let success = self.lower.builder.create_block();
            let rejected = self.lower.builder.create_block();
            self.lower
                .builder
                .ins()
                .brif(ready, success, &[], rejected, &[]);
            self.lower.builder.switch_to_block(rejected);
            self.lower.builder.seal_block(rejected);
            let ordinary = self
                .lower
                .builder
                .ins()
                .icmp_imm_s(IntCC::Equal, status, AWAIT_THROW);
            let error = self.lower.builder.create_block();
            self.lower
                .builder
                .ins()
                .brif(ordinary, error, &[], self.lower.fail, &[]);
            self.lower.builder.switch_to_block(error);
            self.lower.builder.seal_block(error);
            self.client_exception(future)?;
            self.lower.builder.switch_to_block(success);
            self.lower.builder.seal_block(success);
        }
        let runtime = self
            .lower
            .imports
            .http
            .as_ref()
            .ok_or("E_HTTP_ACTOR_RUNTIME")?;
        match ty {
            Ty::Void => {
                let status = call(self.lower.builder, runtime.take_void, &[future]);
                self.lower.http_status(status);
                Ok(constant(self.lower.builder, 0))
            }
            Ty::Text => {
                let function = runtime.take_string;
                Ok(self.lower.http_out(function, vec![future]))
            }
            Ty::HttpClientResponse => {
                let function = runtime.client.ok_or("E_HTTP_CLIENT_RUNTIME")?.take_response;
                Ok(self.lower.http_out(function, vec![future]))
            }
            Ty::Array(_) => self.lower.http_take_bytes(future),
            _ => Err(format!("E_HTTP_ACTOR_AWAIT_TYPE {ty:?}")),
        }
    }
    fn print_value(
        &mut self,
        ty: Ty,
        stderr: bool,
        newline: bool,
        value: Value,
        live_after: &BTreeSet<usize>,
    ) -> Result<(), String> {
        if !newline {
            return Err(WHOLE_LINES.into());
        }
        let output = self
            .lower
            .imports
            .stdout
            .as_ref()
            .ok_or("E_HTTP_ACTOR_STDOUT")?;
        let text = match ty {
            Ty::Text => value,
            Ty::Int => call(self.lower.builder, output.from_int, &[value]),
            Ty::Bool => call(self.lower.builder, output.from_bool, &[value]),
            Ty::Double => self.lower.double_text(value)?,
            _ => return Err("E_HTTP_ACTOR_STDOUT_TYPE".into()),
        };
        one_guard(self.lower.builder, text, self.lower.fail);
        let mut live = Vec::new();
        for index in live_after {
            if !self.initialized.contains(index) {
                continue;
            }
            if !self.resume_safe(*index) {
                return Err(format!("E_HTTP_ACTOR_SUSPENDED_OWNER local {index}"));
            }
            let value = self.lower.load_local(*index)?;
            self.saved_local(*index, value)?;
            live.push(*index);
        }
        let (pc, resume) = self.resumes.add(self.lower.builder)?;
        let pc = constant(self.lower.builder, pc);
        let runtime = self
            .lower
            .imports
            .http
            .as_ref()
            .ok_or("E_HTTP_ACTOR_RUNTIME")?;
        let function = if stderr {
            runtime.actor_log
        } else {
            runtime.actor_println
        };
        let status = call(self.lower.builder, function, &[text, pc]);
        self.resumes.requested(resume, status, Some(status));
        let ready = self
            .lower
            .builder
            .ins()
            .icmp_imm_s(IntCC::Equal, status, AWAIT_READY);
        let join = self.lower.builder.create_block();
        let pending = self.lower.builder.create_block();
        self.lower
            .builder
            .ins()
            .brif(ready, join, &[], pending, &[]);
        self.lower.builder.switch_to_block(pending);
        self.lower.builder.seal_block(pending);
        let parked = self
            .lower
            .builder
            .ins()
            .icmp_imm_s(IntCC::Equal, status, AWAIT_PARKED);
        guard(self.lower.builder, parked, self.lower.fail);
        self.cleanup()?;
        self.lower.builder.switch_to_block(resume);
        for index in live {
            let value = self.restore_local(index)?;
            self.lower.store_local(index, value)?;
        }
        self.lower.builder.ins().jump(join, &[]);
        self.lower.builder.switch_to_block(join);
        self.lower.builder.seal_block(join);
        let result = self
            .lower
            .imports
            .http
            .as_ref()
            .ok_or("E_HTTP_ACTOR_RUNTIME")?
            .actor_println_result;
        let status = call(self.lower.builder, result, &[]);
        self.lower.http_status(status);
        Ok(())
    }
    fn inline_actor_member(
        &mut self,
        body: &[Instruction],
        value: &Guest,
        after: &BTreeSet<usize>,
    ) -> Result<Value, String> {
        let mut live = after.clone();
        local_reads(value, &mut live);
        if self.statements(body, &live)? {
            return Err("E_HTTP_ACTOR_INLINE_TERMINATOR".into());
        }
        match value {
            Guest::ActorInline(body, value) => self.inline_actor_member(body, value, after),
            Guest::Await(ty, value) => self.await_value(*ty, value, after),
            _ => self.lower.expression(value),
        }
    }
    fn statements(
        &mut self,
        code: &[Instruction],
        outer_live: &BTreeSet<usize>,
    ) -> Result<bool, String> {
        for (position, statement) in code.iter().enumerate() {
            let mut live = live_before(
                &code[position + 1..],
                outer_live,
                self.break_reads.last().unwrap_or(outer_live),
            );
            match statement {
                Instruction::Let(index, Guest::Await(ty, future))
                | Instruction::Set(index, Guest::Await(ty, future)) => {
                    live.remove(index);
                    let result = self.await_value(*ty, future, &live)?;
                    self.lower.store_local(*index, result)?;
                    self.initialized.insert(*index);
                }
                Instruction::Eval(Guest::Await(ty, future)) => {
                    self.await_value(*ty, future, &live)?;
                }
                Instruction::Let(index, trap) | Instruction::Set(index, trap)
                    if awaited_trap(trap).is_some() =>
                {
                    live.remove(index);
                    let value = self.trap_await(trap, &live)?;
                    self.lower.store_local(*index, value)?;
                    self.initialized.insert(*index);
                }
                Instruction::Eval(trap) if awaited_trap(trap).is_some() => {
                    self.trap_await(trap, &live)?;
                }
                Instruction::Let(index, Guest::ActorInline(body, value))
                | Instruction::Set(index, Guest::ActorInline(body, value)) => {
                    live.remove(index);
                    let result = self.inline_actor_member(body, value, &live)?;
                    self.lower.store_local(*index, result)?;
                    self.initialized.insert(*index);
                }
                Instruction::Eval(Guest::ActorInline(body, value)) => {
                    self.inline_actor_member(body, value, &live)?;
                }
                Instruction::Eval(Guest::Print(ty, stderr, newline, expression)) => {
                    let value = self.lower.expression(expression)?;
                    self.print_value(*ty, *stderr, *newline, value, &live)?;
                }
                Instruction::Eval(Guest::Call(function, args))
                    if self.lower.prepared_outputs[*function].is_some() =>
                {
                    let output = self.lower.prepared_outputs[*function].unwrap();
                    let value = self.lower.call_guest(*function, args)?;
                    self.print_value(output.ty, output.stderr, output.newline, value, &live)?;
                }
                Instruction::Let(index, value) | Instruction::Set(index, value) => {
                    let value = self.lower.expression(value)?;
                    self.lower.store_local(*index, value)?;
                    self.initialized.insert(*index);
                }
                Instruction::Panic(message) => {
                    self.lower.expression(message)?;
                    self.lower.builder.ins().jump(self.lower.fail, &[]);
                    return Ok(true);
                }
                Instruction::Return(value) => {
                    let value = if self.actor.unary {
                        let value = value.as_ref().ok_or("E_HTTP_UNARY_RETURN_MISSING")?;
                        Some(self.lower.expression(value)?)
                    } else if value.is_some() {
                        return Err("E_HTTP_ORDINARY_RETURN".into());
                    } else {
                        None
                    };
                    self.finish_return(value)?;
                    return Ok(true);
                }
                Instruction::Throw(error) => {
                    let error = self.lower.expression(error)?;
                    self.lower.throw(error);
                    return Ok(true);
                }
                Instruction::Raise(error) => {
                    let error = self.lower.expression(error)?;
                    self.lower.raise(error);
                    return Ok(true);
                }
                Instruction::Try(body, failure, catch) if self.invocation.is_some() => {
                    self.initialized.insert(*failure);
                    if self.lower_try(body, *failure, catch)? {
                        return Ok(true);
                    }
                }
                Instruction::Protect(body, kind, value, cleanup, finally)
                    if self.invocation.is_some() =>
                {
                    self.initialized.extend([*kind, *value]);
                    if self.lower_protect(body, *kind, *value, cleanup, *finally)? {
                        return Ok(true);
                    }
                }
                Instruction::If(condition, yes, no) => {
                    let condition = self.lower.expression(condition)?;
                    let yes_block = self.lower.builder.create_block();
                    let no_block = self.lower.builder.create_block();
                    let join = self.lower.builder.create_block();
                    self.lower
                        .builder
                        .ins()
                        .brif(condition, yes_block, &[], no_block, &[]);
                    let before = self.initialized.clone();
                    self.lower.builder.switch_to_block(yes_block);
                    self.lower.builder.seal_block(yes_block);
                    let yes_returns = self.statements(yes, &live)?;
                    let yes_definitions = self.initialized.clone();
                    if !yes_returns {
                        self.lower.builder.ins().jump(join, &[]);
                    }
                    self.initialized = before;
                    self.lower.builder.switch_to_block(no_block);
                    self.lower.builder.seal_block(no_block);
                    let no_returns = self.statements(no, &live)?;
                    if !no_returns {
                        self.lower.builder.ins().jump(join, &[]);
                    }
                    if yes_returns && no_returns {
                        return Ok(true);
                    }
                    if no_returns {
                        self.initialized = yes_definitions;
                    } else if !yes_returns {
                        self.initialized = self
                            .initialized
                            .intersection(&yes_definitions)
                            .copied()
                            .collect();
                    }
                    self.lower.builder.switch_to_block(join);
                    self.lower.builder.seal_block(join);
                }
                Instruction::Loop(body, _) => {
                    let header = self.lower.builder.create_block();
                    let exit = self.lower.builder.create_block();
                    let before = self.initialized.clone();
                    self.lower.builder.ins().jump(header, &[]);
                    self.lower.builder.switch_to_block(header);
                    let header_live = loop_live(body, &live);
                    self.lower.breaks.push(exit);
                    self.lower.continues.push(header);
                    self.break_reads.push(live);
                    let done = self.statements(body, &header_live)?;
                    self.break_reads.pop();
                    self.lower.continues.pop();
                    self.lower.breaks.pop();
                    if !done {
                        self.lower.builder.ins().jump(header, &[]);
                    }
                    self.lower.builder.seal_block(header);
                    self.lower.builder.switch_to_block(exit);
                    self.lower.builder.seal_block(exit);
                    self.initialized = before;
                }
                Instruction::Break => {
                    self.finish_loop_exit(false)?;
                    return Ok(true);
                }
                // The liveness of saved locals does not follow this edge.
                Instruction::Continue if self.invocation.is_some() => {
                    self.finish_loop_exit(true)?;
                    return Ok(true);
                }
                Instruction::Continue => return Err("E_HTTP_ACTOR_CONTINUE".into()),
                Instruction::For(init, condition, step, body, _) => {
                    let header_live = for_live(condition, step, body, &live);
                    if self.statements(init, &header_live)? {
                        return Ok(true);
                    }
                    let before = self.initialized.clone();
                    let header = self.lower.builder.create_block();
                    let iteration = self.lower.builder.create_block();
                    let advance = self.lower.builder.create_block();
                    let exit = self.lower.builder.create_block();
                    self.lower.builder.ins().jump(header, &[]);
                    self.lower.builder.switch_to_block(header);
                    let condition = self.lower.expression(condition)?;
                    self.lower
                        .builder
                        .ins()
                        .brif(condition, iteration, &[], exit, &[]);
                    self.lower.builder.switch_to_block(iteration);
                    self.lower.builder.seal_block(iteration);
                    self.lower.breaks.push(exit);
                    self.lower.continues.push(advance);
                    self.break_reads.push(live.clone());
                    let step_live = live_before(step, &header_live, &live);
                    let terminated = self.statements(body, &step_live)?;
                    self.lower.continues.pop();
                    if !terminated {
                        self.lower.builder.ins().jump(advance, &[]);
                    }
                    self.lower.builder.switch_to_block(advance);
                    self.lower.builder.seal_block(advance);
                    if !terminated || self.invocation.is_some() {
                        if !self.statements(step, &header_live)? {
                            self.lower.builder.ins().jump(header, &[]);
                        }
                    } else {
                        // The block has no predecessors when all iteration
                        // paths terminate or break before reaching the step.
                        self.lower.builder.ins().jump(exit, &[]);
                    }
                    self.break_reads.pop();
                    self.lower.breaks.pop();
                    self.lower.builder.seal_block(header);
                    self.lower.builder.switch_to_block(exit);
                    self.lower.builder.seal_block(exit);
                    self.initialized = before;
                }
                Instruction::ForEach(array_index, counter_index, element_index, array, body)
                    if self.invocation.is_some() =>
                {
                    let before = self.initialized.clone();
                    let array = self.lower.expression(array)?;
                    self.lower.store_local(*array_index, array)?;
                    let zero = constant(self.lower.builder, 0);
                    self.lower.store_local(*counter_index, zero)?;
                    self.initialized.extend([*array_index, *counter_index]);
                    let header = self.lower.builder.create_block();
                    let iteration = self.lower.builder.create_block();
                    let step = self.lower.builder.create_block();
                    let exit = self.lower.builder.create_block();
                    self.lower.builder.ins().jump(header, &[]);
                    self.lower.builder.switch_to_block(header);
                    let token = self.lower.load_local(*array_index)?;
                    let counter = self.lower.load_local(*counter_index)?;
                    let len = self.lower.array_size(token)?;
                    let valid =
                        self.lower
                            .builder
                            .ins()
                            .icmp(IntCC::UnsignedLessThan, counter, len);
                    self.lower
                        .builder
                        .ins()
                        .brif(valid, iteration, &[], exit, &[]);
                    self.lower.builder.switch_to_block(iteration);
                    self.lower.builder.seal_block(iteration);
                    let value = self.lower.array_read(token, counter)?;
                    self.lower.store_local(*element_index, value)?;
                    self.initialized.insert(*element_index);
                    let mut loop_reads = loop_live(body, &live);
                    loop_reads.extend([*array_index, *counter_index]);
                    self.lower.breaks.push(exit);
                    self.lower.continues.push(step);
                    self.break_reads.push(live.clone());
                    let terminated = self.statements(body, &loop_reads)?;
                    self.break_reads.pop();
                    self.lower.continues.pop();
                    self.lower.breaks.pop();
                    if !terminated {
                        self.lower.builder.ins().jump(step, &[]);
                    }
                    self.lower.builder.switch_to_block(step);
                    self.lower.builder.seal_block(step);
                    let counter = self.lower.load_local(*counter_index)?;
                    let next = self.lower.builder.ins().iadd_imm_s(counter, 1);
                    self.lower.store_local(*counter_index, next)?;
                    self.lower.builder.ins().jump(header, &[]);
                    self.lower.builder.seal_block(header);
                    self.lower.builder.switch_to_block(exit);
                    self.lower.builder.seal_block(exit);
                    self.initialized = before;
                }
                Instruction::ForEach(..) | Instruction::Try(..) | Instruction::Protect(..) => {
                    return Err("E_HTTP_ACTOR_CONTINUATION_CONTROL_PROFILE".into());
                }
                _ => {
                    if self.lower.statements(std::slice::from_ref(statement))? {
                        return Err("E_HTTP_ACTOR_UNEXPECTED_TERMINATOR".into());
                    }
                }
            }
        }
        Ok(false)
    }
}

fn actor_symbol(name: &str, index: usize) -> String {
    if name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        format!("oreslang_actor_{name}_")
    } else {
        format!("oreslang_actor_qualified_{index}_")
    }
}
fn emit_http_invocation_retire(
    module: &mut ObjectModule,
    imports: &Imports<FuncId>,
    index: usize,
    array_offset: Option<i32>,
) -> Result<FuncId, String> {
    let id = declare(
        module,
        &format!("atto_http_invocation_retire_{index}"),
        Linkage::Local,
        1,
        &[I32],
    )?;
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
    let storage = b.block_params(entry)[0];
    one_guard(&mut b, storage, fail);
    if let (Some(offset), Some(arrays)) = (array_offset, &refs.arrays) {
        let context = b.ins().iadd_imm_s(storage, i64::from(offset));
        close_arrays(&mut b, arrays, context);
    }
    let ok = b.ins().iconst(I32, 1);
    b.ins().return_(&[ok]);
    b.switch_to_block(fail);
    b.seal_block(fail);
    let denied = b.ins().iconst(I32, 0);
    b.ins().return_(&[denied]);
    b.finalize(module.target_config());
    module
        .define_function(id, &mut ctx)
        .map_err(|e| e.to_string())?;
    Ok(id)
}
fn emit_actor<'a>(
    module: &mut ObjectModule,
    imports: &Imports<FuncId>,
    graph: &FunctionGraph<'_>,
    actor: &'a ActorSignature,
    program: &Program,
    texts: &BTreeMap<String, cranelift_module::DataId>,
) -> Result<crate::http_actor_native::Descriptor<'a>, String> {
    let function = &program.functions[actor.function];
    let init_function = actor.init.map(|index| &program.functions[index]);
    let persistent = imports
        .http
        .as_ref()
        .is_some_and(|http| http.client.is_some());
    if function.parameters != 1 || (!persistent && function.locals >= 32) {
        return Err("E_HTTP_ACTOR_LOCAL_SLOT_LIMIT".into());
    }
    let array_offset = imports
        .arrays
        .as_ref()
        .map(|_| ((function.locals + 1) * 8) as i32);
    let storage_bytes = ((function.locals + 1) * 8) as i64
        + if array_offset.is_some() {
            i64::from(ARRAY_CONTEXT_BYTES)
        } else {
            0
        };
    let retire = if persistent {
        Some(emit_http_invocation_retire(
            module,
            imports,
            actor.function,
            array_offset,
        )?)
    } else {
        None
    };
    let step = declare(
        module,
        &format!("atto_http_actor_step_{}", actor.function),
        Linkage::Local,
        5,
        &[I64],
    )?;
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(step)
        .signature
        .clone();
    let refs = imports.references(module, &mut ctx);
    let retire = retire.map(|id| module.declare_func_in_func(id, &mut ctx.func));
    let failure_arrays = refs.arrays;
    let failure_record_end = refs.end;
    let functions = refs_for_helpers(module, &mut ctx, graph.ids);
    let serve_callbacks = serve_refs(module, &mut ctx, graph);
    let task_callbacks = task_refs(module, &mut ctx, graph);
    let (task_v2_prepare, value_layouts, array_access) = v2_refs(module, &mut ctx, graph);
    let counters = graph.counters(module, &mut ctx);
    let actor_text_refs = refs_for_text(module, &mut ctx, texts);
    let mut fbctx = FunctionBuilderContext::new();
    let mut builder = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = builder.create_block();
    let dispatch = builder.create_block();
    let start = builder.create_block();
    let fail = builder.create_block();
    builder.append_block_params_for_function_params(entry);
    builder.switch_to_block(entry);
    builder.seal_block(entry);
    let heap = builder.block_params(entry)[0];
    let domain = builder.block_params(entry)[1];
    let epoch = builder.block_params(entry)[2];
    let mail = builder.block_params(entry)[3];
    let pc = builder.block_params(entry)[4];
    let locals = (0..function.locals)
        .map(|_| builder.declare_var(I64))
        .collect::<Vec<_>>();
    let wait = builder.declare_var(I64);
    let mut unset = Vec::new();
    if !persistent {
        // The frontend would turn a variable that was not restored into a
        // silent zero. A stand-in lets the check find every use of one.
        for (index, local) in locals.iter().chain([&wait]).enumerate() {
            let value = constant(&mut builder, UNSET_LOCAL + index as i64);
            builder.def_var(*local, value);
            unset.push(value);
        }
    }
    let mut array_context = None;
    if refs.arrays.is_some() && !persistent {
        let slot = builder.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            ARRAY_CONTEXT_BYTES as u32,
            3,
        ));
        let context = builder.ins().stack_addr(I64, slot, 0);
        init_array_context(&mut builder, context);
        array_context = Some(context);
    }
    let flag_slot =
        builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 3));
    let record_open = builder.ins().stack_addr(I64, flag_slot, 0);
    let zero = constant(&mut builder, 0);
    builder
        .ins()
        .store(MemFlagsData::new(), zero, record_open, 0);
    if !persistent {
        let status = call(&mut builder, refs.begin, &[]);
        zero_guard(&mut builder, status, fail);
        let one = constant(&mut builder, 1);
        builder
            .ins()
            .store(MemFlagsData::new(), one, record_open, 0);
    }
    let runtime = refs.http.as_ref().ok_or("E_HTTP_ACTOR_RUNTIME")?;
    let status = call(&mut builder, runtime.frame_push, &[]);
    one_guard(&mut builder, status, fail);
    let invocation = if let Some(retire) = retire {
        let size = constant(&mut builder, storage_bytes);
        let alignment = constant(&mut builder, 8);
        let callback = builder.ins().func_addr(I64, retire);
        let slot =
            builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 3));
        let out = builder.ins().stack_addr(I64, slot, 0);
        let status = call(
            &mut builder,
            runtime
                .client
                .ok_or("E_HTTP_CLIENT_RUNTIME")?
                .invocation_storage,
            &[size, alignment, callback, out],
        );
        let admitted = builder.ins().icmp_imm_s(IntCC::Equal, status, 1);
        guard(&mut builder, admitted, fail);
        let storage = builder.ins().load(I64, MemFlagsData::new(), out, 0);
        one_guard(&mut builder, storage, fail);
        array_context =
            array_offset.map(|offset| builder.ins().iadd_imm_s(storage, i64::from(offset)));
        Some(storage)
    } else {
        None
    };
    let slot_calls = (!persistent).then_some((runtime.actor_store, runtime.actor_load));
    let depth = control::entry_depth(&mut builder, &refs, control::IN_ACTOR);
    builder.ins().jump(dispatch, &[]);
    builder.switch_to_block(start);
    if invocation.is_some()
        && let Some(context) = array_context
    {
        init_array_context(&mut builder, context);
    }
    let lower = Lower {
        builder: &mut builder,
        imports: refs,
        functions,
        prepared_outputs: graph.prepared.to_vec(),
        serve_callbacks,
        task_callbacks,
        task_v2_prepare,
        value_layouts,
        array_access,
        texts: actor_text_refs,
        locals: if let Some(storage) = invocation {
            LocalStorage::Root(storage, 0)
        } else {
            LocalStorage::Ssa(locals)
        },
        array_context,
        array_frame: None,
        actor_heap: Some([heap, domain, epoch]),
        counters,
        row: None,
        entered: None,
        statement: Default::default(),
        depth,
        breaks: Vec::new(),
        continues: Vec::new(),
        fail,
        exception: None,
        raised: None,
        protects: Vec::new(),
    };
    let mut emitter = ActorLower {
        lower,
        actor,
        function,
        resumes: ResumeTable::new(),
        initialized: BTreeSet::from([0]),
        wait,
        record_open,
        invocation,
        break_reads: Vec::new(),
        fail,
    };
    // The native actor ingress authenticates the exact mailbox String through
    // its invocation-owned logical frame. Unary receive also consumes that
    // hidden transport envelope before constructing its typed request.
    let frame_store = emitter
        .lower
        .imports
        .http
        .as_ref()
        .ok_or("E_HTTP_ACTOR_RUNTIME")?
        .frame_store_string;
    let frame_load = emitter
        .lower
        .imports
        .http
        .as_ref()
        .ok_or("E_HTTP_ACTOR_RUNTIME")?
        .frame_load_string;
    let status = call(emitter.lower.builder, frame_store, &[mail]);
    emitter.lower.http_status(status);
    let loaded_mail = emitter.lower.http_out(frame_load, Vec::new());
    let incoming = if actor.unary {
        let function = emitter
            .lower
            .imports
            .http
            .as_ref()
            .ok_or("E_HTTP_ACTOR_RUNTIME")?
            .actor_request;
        emitter.lower.http_out(function, Vec::new())
    } else {
        loaded_mail
    };
    emitter.lower.store_local(0, incoming)?;
    if !emitter
        .statements(&function.body, &BTreeSet::new())
        .map_err(|error| format!("{error} in actor {}", actor.name))?
    {
        return Err("E_HTTP_ACTOR_MISSING_TERMINATOR".into());
    }
    let resumes = emitter.resumes;
    let mut machine = resumes.dispatch(&mut builder, dispatch, start, pc, None, fail)?;
    machine.storage = invocation;
    machine.unset = unset;
    machine.slot_calls = slot_calls;
    builder.switch_to_block(fail);
    builder.seal_block(fail);
    // The same segment's compiler-owned arrays and record region retire on
    // failure. The runtime sees the incomplete authenticated actor frame.
    if !persistent && let (Some(arrays), Some(context)) = (&failure_arrays, array_context) {
        close_arrays(&mut builder, arrays, context);
    }
    let open = builder.ins().load(I64, MemFlagsData::new(), record_open, 0);
    let retire = builder.create_block();
    let done = builder.create_block();
    builder.ins().brif(open, retire, &[], done, &[]);
    builder.switch_to_block(retire);
    builder.seal_block(retire);
    call(&mut builder, failure_record_end, &[]);
    builder.ins().jump(done, &[]);
    builder.switch_to_block(done);
    builder.seal_block(done);
    let failed = constant(&mut builder, 0);
    builder.ins().return_(&[failed]);
    builder.finalize(module.target_config());
    resume_check::check(module.declarations(), step, &ctx.func, &machine)?;
    module
        .define_function(step, &mut ctx)
        .map_err(|e| e.to_string())?;
    let prefix = actor_symbol(&actor.name, actor.function);
    let init_step = if actor.fields.is_empty() && init_function.is_none() {
        None
    } else {
        let id = declare(
            module,
            &format!("atto_http_actor_init_{}", actor.function),
            Linkage::Local,
            3,
            &[I64, I32],
        )?;
        let mut ctx = module.make_context();
        ctx.func.signature = module
            .declarations()
            .get_function_decl(id)
            .signature
            .clone();
        let refs = imports.references(module, &mut ctx);
        let functions = refs_for_helpers(module, &mut ctx, graph.ids);
        let serve_callbacks = serve_refs(module, &mut ctx, graph);
        let task_callbacks = task_refs(module, &mut ctx, graph);
        let (task_v2_prepare, value_layouts, array_access) = v2_refs(module, &mut ctx, graph);
        let counters = graph.counters(module, &mut ctx);
        let text = refs_for_text(module, &mut ctx, texts);
        let mut fbctx = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
        let entry = builder.create_block();
        let fail = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        builder.switch_to_block(entry);
        builder.seal_block(entry);
        let heap = [
            builder.block_params(entry)[0],
            builder.block_params(entry)[1],
            builder.block_params(entry)[2],
        ];
        let locals = (0..init_function.map_or(0, |function| function.locals))
            .map(|_| builder.declare_var(I64))
            .collect();
        let depth = control::entry_depth(&mut builder, &refs, control::IN_ACTOR);
        let mut lower = Lower {
            builder: &mut builder,
            imports: refs,
            functions,
            prepared_outputs: graph.prepared.to_vec(),
            serve_callbacks,
            task_callbacks,
            task_v2_prepare,
            value_layouts,
            array_access,
            texts: text,
            locals: LocalStorage::Ssa(locals),
            array_context: None,
            array_frame: None,
            actor_heap: Some(heap),
            counters,
            row: None,
            entered: None,
            statement: Default::default(),
            depth,
            breaks: Vec::new(),
            continues: Vec::new(),
            fail,
            exception: None,
            raised: None,
            protects: Vec::new(),
        };
        for (index, field) in actor.fields.iter().enumerate() {
            let value = lower.expression(&field.initial)?;
            let http = lower.imports.http.as_ref().ok_or("E_HTTP_ACTOR_RUNTIME")?;
            let initialize = if field.ty == Ty::Text {
                http.state_init_text
            } else {
                http.state_init_scalar
            };
            let index = constant(lower.builder, index as i64);
            let writable = lower.builder.ins().iconst(I32, i64::from(field.mutable));
            let status = call(
                lower.builder,
                initialize,
                &[heap[0], heap[1], heap[2], index, value, writable],
            );
            lower.http_status(status);
        }
        if let Some(function) = init_function {
            if !lower.statements(&function.body)? {
                return Err("E_HTTP_ACTOR_INIT_TERMINATOR".into());
            }
        } else {
            let zero = constant(lower.builder, 0);
            let status = lower.builder.ins().iconst(I32, 0);
            lower.builder.ins().return_(&[zero, status]);
        }
        builder.switch_to_block(fail);
        builder.seal_block(fail);
        let zero = constant(&mut builder, 0);
        let status = builder.ins().iconst(I32, 1);
        builder.ins().return_(&[zero, status]);
        builder.finalize(module.target_config());
        module
            .define_function(id, &mut ctx)
            .map_err(|e| e.to_string())?;
        Some(id)
    };
    let init = declare(module, &format!("{prefix}init"), Linkage::Export, 3, &[])?;
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(init)
        .signature
        .clone();
    let step_ref = init_step.map(|id| module.declare_func_in_func(id, &mut ctx.func));
    let failure_string = if init_step.is_some() {
        Some(
            module.declare_func_in_func(
                imports
                    .text
                    .as_ref()
                    .ok_or("E_HTTP_ACTOR_INIT_STRING_REGION")?
                    .literal,
                &mut ctx.func,
            ),
        )
    } else {
        None
    };
    let mut fbctx = FunctionBuilderContext::new();
    let mut builder = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let start = builder.create_block();
    builder.append_block_params_for_function_params(start);
    builder.switch_to_block(start);
    builder.seal_block(start);
    if let (Some(step), Some(failure_string)) = (step_ref, failure_string) {
        let args = builder.block_params(start).to_vec();
        let invocation = builder.ins().call(step, &args);
        let status = builder.inst_results(invocation)[1];
        let fail = builder.create_block();
        let done = builder.create_block();
        let ok = builder.ins().icmp_imm_s(IntCC::Equal, status, 0);
        builder.ins().brif(ok, done, &[], fail, &[]);
        builder.switch_to_block(fail);
        builder.seal_block(fail);
        // Actor initialization has a void ABI; mark the authenticated
        // no-output region failed so the supervisor cannot publish it.
        let null = constant(&mut builder, 0);
        let one = constant(&mut builder, 1);
        call(&mut builder, failure_string, &[null, one]);
        builder.ins().jump(done, &[]);
        builder.switch_to_block(done);
        builder.seal_block(done);
    }
    builder.ins().return_(&[]);
    builder.finalize(module.target_config());
    module
        .define_function(init, &mut ctx)
        .map_err(|e| e.to_string())?;
    let mut callbacks = Vec::new();
    for (suffix, resume) in [("receive_string", false), ("http_resume_string", true)] {
        let id = declare(
            module,
            &format!("{prefix}{suffix}"),
            Linkage::Export,
            4,
            &[I64],
        )?;
        let mut ctx = module.make_context();
        ctx.func.signature = module
            .declarations()
            .get_function_decl(id)
            .signature
            .clone();
        let step = module.declare_func_in_func(step, &mut ctx.func);
        let mut fbctx = FunctionBuilderContext::new();
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        b.seal_block(entry);
        let incoming = b.block_params(entry)[3];
        let zero = constant(&mut b, 0);
        let heap = b.block_params(entry)[0];
        let domain = b.block_params(entry)[1];
        let epoch = b.block_params(entry)[2];
        let args = if resume {
            [heap, domain, epoch, zero, incoming]
        } else {
            [heap, domain, epoch, incoming, zero]
        };
        let result = call(&mut b, step, &args);
        b.ins().return_(&[result]);
        b.finalize(module.target_config());
        module
            .define_function(id, &mut ctx)
            .map_err(|e| e.to_string())?;
        callbacks.push(id);
    }
    Ok(crate::http_actor_native::Descriptor {
        name: &actor.name,
        heap_slots: actor.fields.len() as u64,
        state: actor
            .fields
            .iter()
            .map(|field| {
                let ty = match field.ty {
                    Ty::Int => "int",
                    Ty::Double => "double",
                    Ty::Bool => "bool",
                    Ty::Text => "String",
                    _ => "?",
                };
                format!("{}:{ty};", field.name)
            })
            .collect(),
        isolated: actor.isolated,
        unary: actor.unary,
        serial: actor.serial,
        terminal: false,
        init,
        receive: callbacks[0],
        resume: Some(callbacks[1]),
    })
}

fn http_expression_ops(value: &Guest, ops: &mut BTreeSet<HttpOp>) {
    match value {
        Guest::HttpServe(_, server, receiver, lanes) => {
            for value in [server, receiver, lanes] {
                http_expression_ops(value, ops);
            }
        }
        Guest::StateGuard(body, value)
        | Guest::ActorInline(body, value)
        | Guest::Block(body, value) => {
            http_statement_ops(body, ops);
            http_expression_ops(value, ops);
        }
        Guest::Http(op, args) => {
            ops.insert(*op);
            for arg in args {
                http_expression_ops(arg, ops);
            }
        }
        Guest::Unary(_, value)
        | Guest::Field(_, _, value)
        | Guest::TextField(_, _, value)
        | Guest::ArraySize(value)
        | Guest::ArrayView(value)
        | Guest::TextLength(value)
        | Guest::TextCodepoints(value)
        | Guest::TextFromCodepoints(_, value)
        | Guest::SumTest(_, _, value)
        | Guest::SumUnwrap(_, _, value)
        | Guest::Print(_, _, _, value)
        | Guest::ToText(_, value)
        | Guest::InterfaceCast(value)
        | Guest::Await(_, value)
        | Guest::ArrayPop(_, value) => http_expression_ops(value, ops),
        Guest::Binary(_, a, b)
        | Guest::Row(a, b)
        | Guest::ArrayGet(a, b)
        | Guest::ArrayGetCopy(_, a, b)
        | Guest::ProductIndex(_, _, a, b)
        | Guest::ArrayAdd(a, b, _)
        | Guest::FlatArrayAdd(_, a, b)
        | Guest::StartsWith(a, b)
        | Guest::TextContains(a, b)
        | Guest::TextSplit(a, b) => {
            http_expression_ops(a, ops);
            http_expression_ops(b, ops);
        }
        Guest::Choose(a, b, c)
        | Guest::Replace(a, b, c)
        | Guest::ArraySet(a, b, c, _)
        | Guest::FlatArraySet(_, a, b, c) => {
            http_expression_ops(a, ops);
            http_expression_ops(b, ops);
            http_expression_ops(c, ops);
        }
        Guest::InterfaceCall(_, receiver, args) => {
            http_expression_ops(receiver, ops);
            for arg in args {
                http_expression_ops(arg, ops);
            }
        }
        Guest::PipeOpen(source, actors, _, _) => {
            http_expression_ops(source, ops);
            for actor in actors {
                http_expression_ops(actor, ops);
            }
        }
        Guest::StreamSink(source, stages, _, _, _, _, _) => {
            http_expression_ops(source, ops);
            for stage in stages {
                http_expression_ops(&stage.expression, ops);
            }
        }
        Guest::CliStaticSelect(_, _, streams, arms) => {
            for stream in streams {
                http_expression_ops(stream, ops);
            }
            for (_, arm) in arms {
                http_expression_ops(arm, ops);
            }
        }
        Guest::ChannelNew(_, value)
        | Guest::TrapCall(_, _, value)
        | Guest::TrapFlat(_, value)
        | Guest::TrapAwait(_, value) => http_expression_ops(value, ops),
        Guest::HeldAwait(future, _, _) => http_expression_ops(future, ops),
        Guest::CliMixedSelect(streams, arms, _, _) => {
            for (_, stream) in streams {
                http_expression_ops(stream, ops);
            }
            for (_, arm) in arms {
                http_expression_ops(arm, ops);
            }
        }
        Guest::SuspCall(_, args)
        | Guest::TaskSpawnV3(_, _, _, _, _, _, args)
        | Guest::TaskSpawnV2(_, _, _, _, _, args)
        | Guest::TaskSpawn(_, _, _, _, args)
        | Guest::Cli(_, args)
        | Guest::Call(_, args)
        | Guest::CallOrdered(_, args, _)
        | Guest::New(_, _, args)
        | Guest::ArrayNew(args)
        | Guest::Product(_, args) => {
            for arg in args {
                http_expression_ops(arg, ops);
            }
        }
        Guest::Sum(_, _, payload) => {
            if let Some(value) = payload {
                http_expression_ops(value, ops);
            }
        }
        Guest::Int(_) | Guest::Text(_) | Guest::Local(_) | Guest::Viewed(_) | Guest::Process(_) => {
        }
    }
}
fn http_statement_ops(code: &[Instruction], ops: &mut BTreeSet<HttpOp>) {
    for instruction in code {
        match instruction {
            Instruction::Let(_, value)
            | Instruction::Set(_, value)
            | Instruction::Eval(value)
            | Instruction::DropArray(value)
            | Instruction::Return(Some(value))
            | Instruction::Panic(value)
            | Instruction::Raise(value)
            | Instruction::Throw(value) => http_expression_ops(value, ops),
            Instruction::SetField(_, _, _, receiver, value, _) => {
                http_expression_ops(receiver, ops);
                http_expression_ops(value, ops);
            }
            Instruction::If(condition, yes, no) => {
                http_expression_ops(condition, ops);
                http_statement_ops(yes, ops);
                http_statement_ops(no, ops);
            }
            Instruction::For(init, condition, step, body, _) => {
                http_statement_ops(init, ops);
                http_expression_ops(condition, ops);
                http_statement_ops(step, ops);
                http_statement_ops(body, ops);
            }
            Instruction::ForEach(_, _, _, array, body) => {
                http_expression_ops(array, ops);
                http_statement_ops(body, ops);
            }
            Instruction::Loop(body, _) => http_statement_ops(body, ops),
            Instruction::Protect(body, _, _, cleanup, _) => {
                http_statement_ops(body, ops);
                http_statement_ops(cleanup, ops);
            }
            Instruction::Try(body, _, catch) => {
                http_statement_ops(body, ops);
                http_statement_ops(catch, ops);
            }
            Instruction::Return(None)
            | Instruction::Break
            | Instruction::Continue
            | Instruction::Cover(_) => {}
        }
    }
}
/// A `trap!` over an await: its schema, the await and the layers to join.
fn awaited_trap(guest: &Guest) -> Option<(i64, &Guest, Option<TrapLayers>)> {
    match guest {
        Guest::TrapAwait(schema, awaited) => Some((*schema, awaited, None)),
        Guest::TrapFlat(layers, value) => match value.as_ref() {
            Guest::TrapAwait(schema, awaited) => Some((*schema, awaited, Some(*layers))),
            _ => None,
        },
        _ => None,
    }
}
/// Whether an HTTP actor catches failures or has cleanup. Its receive then
/// keeps every local in invocation storage, so a handler or a cleanup finds
/// them wherever the receive was suspended.
pub(super) fn handles_failures(program: &Program) -> bool {
    fn value(guest: &Guest) -> bool {
        match guest {
            Guest::ActorInline(body, result) => code(body) || value(result),
            _ => awaited_trap(guest).is_some(),
        }
    }
    fn code(body: &[Instruction]) -> bool {
        body.iter().any(|statement| match statement {
            Instruction::Try(..) | Instruction::Protect(..) => true,
            Instruction::Let(_, guest) | Instruction::Set(_, guest) | Instruction::Eval(guest) => {
                value(guest)
            }
            Instruction::If(_, yes, no) => code(yes) || code(no),
            Instruction::Loop(body, _) | Instruction::ForEach(_, _, _, _, body) => code(body),
            Instruction::For(init, _, step, body, _) => code(init) || code(step) || code(body),
            _ => false,
        })
    }
    !program.uses_cli
        && program
            .actors
            .iter()
            .any(|actor| code(&program.functions[actor.function].body))
}
pub(super) fn operations(program: &Program, reachable: &[bool]) -> BTreeSet<HttpOp> {
    let mut ops = BTreeSet::new();
    for (index, function) in program.functions.iter().enumerate() {
        if reachable[index] {
            http_statement_ops(&function.body, &mut ops);
        }
    }
    ops
}
fn emit_task(
    module: &mut ObjectModule,
    imports: &Imports<FuncId>,
    graph: &FunctionGraph<'_>,
    program: &Program,
    index: usize,
    texts: &BTreeMap<String, cranelift_module::DataId>,
) -> Result<(), String> {
    let task = &program.tasks[index];
    let function = &task.function;
    let (init, resume, retire) = *graph.tasks.get(&index).ok_or("E_TASK_CALLBACK")?;
    let (mut layout, inline_offsets, rounds) =
        RootLayout::for_function(function, imports.arrays.is_some(), program, graph)?;
    // The tables are most of a frame, and the runtime clears it for every message.
    let mut array_limit = ROOT_ARRAY_LIMIT;
    if layout.array_offset.is_some()
        && mail::state_arrays(program, index) == 0
        && !array_lifetime::can_hold_arrays(program, &graph.reached(function), function)
    {
        array_limit = 0;
        layout.bytes -= i64::from(ARRAY_CONTEXT_BYTES - ARRAY_HEADER_BYTES);
    }
    if let Some((prepare, _)) = graph.task_v2_prepare.get(&index).copied() {
        let mut ctx = module.make_context();
        ctx.func.signature = module
            .declarations()
            .get_function_decl(prepare)
            .signature
            .clone();
        let runtime = imports.references(module, &mut ctx);
        let access = graph
            .array_access
            .ok_or("E_TASK_V2_ARRAY_ACCESS")?
            .references(module, &mut ctx);
        let mut fbctx = FunctionBuilderContext::new();
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
        let entry = b.create_block();
        let fail = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        b.seal_block(entry);
        let args = b.block_params(entry).to_vec();
        one_guard(&mut b, args[1], fail);
        let storage = root_storage(
            &mut b,
            runtime.task.as_ref().ok_or("E_TASK_RUNTIME")?.storage,
            args[0],
            layout,
            fail,
        );
        let offset = layout.array_offset.ok_or("E_TASK_V2_ARRAY_OWNER")?;
        let array = b.ins().iadd_imm_s(storage, i64::from(offset));
        init_array_context_for(&mut b, array, array_limit);
        let arrays = mail::state_arrays(program, index);
        if arrays != 0 {
            mail::attach_state_arrays(&mut b, &runtime, array, arrays, fail)?;
        }
        access.store(&mut b, array, args[1]);
        let success = b.ins().iconst(I32, 1);
        b.ins().return_(&[success]);
        b.switch_to_block(fail);
        b.seal_block(fail);
        let denied = b.ins().iconst(I32, 0);
        b.ins().return_(&[denied]);
        b.finalize(module.target_config());
        module
            .define_function(prepare, &mut ctx)
            .map_err(|e| e.to_string())?;
    }
    let step = declare(
        module,
        &format!("atto_task_step_{index}"),
        Linkage::Local,
        3,
        &[I64],
    )?;
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(step)
        .signature
        .clone();
    let refs = imports.references(module, &mut ctx);
    let functions = refs_for_helpers(module, &mut ctx, graph.ids);
    let serve_callbacks = serve_refs(module, &mut ctx, graph);
    let task_callbacks = task_refs(module, &mut ctx, graph);
    let (task_v2_prepare, value_layouts, array_access) = v2_refs(module, &mut ctx, graph);
    let counters = graph.counters(module, &mut ctx);
    let texts = refs_for_text(module, &mut ctx, texts);
    let mut fbctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = b.create_block();
    let dispatch = b.create_block();
    let start = b.create_block();
    let fail = b.create_block();
    let thrown = b.create_block();
    let raised = b.create_block();
    b.append_block_param(thrown, I64);
    b.append_block_param(raised, I64);
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    b.seal_block(entry);
    let params = b.block_params(entry).to_vec();
    let context = params[0];
    let pc = params[1];
    let out = params[2];
    one_guard(&mut b, out, fail);
    let storage = root_storage(
        &mut b,
        refs.task.as_ref().ok_or("E_TASK_RUNTIME")?.storage,
        context,
        layout,
        fail,
    );
    let array_context = layout
        .array_offset
        .map(|offset| b.ins().iadd_imm_s(storage, i64::from(offset)));
    let (in_actor, cancelled) = cleanup_state(&mut b, &refs, program, context);
    keep_cancelled(&mut b, layout, storage, cancelled);
    let depth = control::entry_depth(&mut b, &refs, 0);
    let depth = b.ins().bor(depth, in_actor);
    b.ins().jump(dispatch, &[]);
    b.switch_to_block(start);
    let initialized = b
        .ins()
        .load(I64, MemFlagsData::new(), storage, layout.initialized);
    zero_guard(&mut b, initialized, fail);
    let one = constant(&mut b, 1);
    b.ins()
        .store(MemFlagsData::new(), one, storage, layout.initialized);
    if let Some(arrays) = array_context
        && task.layout.is_none()
    {
        init_array_context_for(&mut b, arrays, array_limit);
    }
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
        locals: LocalStorage::Root(storage, 0),
        array_context,
        array_frame: None,
        actor_heap: None,
        counters,
        row: None,
        entered: None,
        statement: Default::default(),
        depth,
        breaks: Vec::new(),
        continues: Vec::new(),
        fail,
        exception: Some(thrown),
        raised: Some(raised),
        protects: Vec::new(),
    };
    let capture = lower.imports.task.as_ref().ok_or("E_TASK_RUNTIME")?.capture;
    for (ordinal, (local, _)) in task.captures.iter().enumerate() {
        let ordinal = constant(lower.builder, ordinal as i64);
        let value = lower.http_out(capture, vec![context, ordinal]);
        lower.store_local(*local, value)?;
    }
    let mut root = RootLower {
        lower,
        context,
        storage,
        layout,
        resumes: ResumeTable::new(),
        program,
        inline_offsets,
        rounds,
        inline_active: Vec::new(),
        recursive: graph.recursive.clone(),
        lane_callback: false,
        pipe_stage: false,
        task_result: Some(out),
        inline_returns: vec![],
        scratch_loop_depth: 0,
        channel_scratch_depth: 0,
        inline_scratch_bases: vec![],
    };
    let counted = root.enter_frame(&function.body);
    if !root.statements(&function.body)? {
        return Err("E_TASK_MISSING_TERMINATOR".into());
    }
    root.leave_frame(counted);
    for (block, status) in [(thrown, ROOT_THROWN), (raised, ROOT_RAISED)] {
        let lower = &mut root.lower;
        lower.builder.switch_to_block(block);
        lower.builder.seal_block(block);
        let error = lower.builder.block_params(block)[0];
        let error = lower.caught_error(error)?;
        lower
            .builder
            .ins()
            .store(MemFlagsData::new(), error, out, 0);
        root.return_status(status);
    }
    let machine = root
        .resumes
        .dispatch(&mut b, dispatch, start, pc, cancelled, fail)?;
    let machine = layout.checked(machine, storage, task.layout.is_some());
    b.switch_to_block(fail);
    b.seal_block(fail);
    let failed = constant(&mut b, ROOT_FAILED);
    b.ins().return_(&[failed]);
    b.finalize(module.target_config());
    resume_check::check(module.declarations(), step, &ctx.func, &machine)?;
    module
        .define_function(step, &mut ctx)
        .map_err(|e| e.to_string())?;
    for (id, is_init) in [(init, true), (resume, false)] {
        let mut ctx = module.make_context();
        ctx.func.signature = module
            .declarations()
            .get_function_decl(id)
            .signature
            .clone();
        let step = module.declare_func_in_func(step, &mut ctx.func);
        let mut fbctx = FunctionBuilderContext::new();
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
        let entry = b.create_block();
        let fail = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        b.seal_block(entry);
        let args = b.block_params(entry).to_vec();
        let (pc, out) = if is_init {
            (constant(&mut b, 0), args[1])
        } else {
            let valid = b.ins().icmp_imm_s(IntCC::SignedGreaterThan, args[1], 0);
            guard(&mut b, valid, fail);
            (args[1], args[2])
        };
        let result = call(&mut b, step, &[args[0], pc, out]);
        b.ins().return_(&[result]);
        b.switch_to_block(fail);
        b.seal_block(fail);
        let failed = constant(&mut b, ROOT_FAILED);
        b.ins().return_(&[failed]);
        b.finalize(module.target_config());
        module
            .define_function(id, &mut ctx)
            .map_err(|e| e.to_string())?;
    }
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(retire)
        .signature
        .clone();
    let refs = imports.references(module, &mut ctx);
    let mut fbctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = b.create_block();
    let done = b.create_block();
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    b.seal_block(entry);
    let context = b.block_params(entry)[0];
    let storage = root_storage(
        &mut b,
        refs.task.as_ref().ok_or("E_TASK_RUNTIME")?.storage,
        context,
        layout,
        done,
    );
    if let (Some(offset), Some(arrays)) = (layout.array_offset, &refs.arrays) {
        let context = b.ins().iadd_imm_s(storage, i64::from(offset));
        // The actor's own arrays outlive the hook.
        let (array_mark, region_mark) = mail::array_marks(program, index);
        let array_mark = constant(&mut b, array_mark);
        let region_mark = constant(&mut b, region_mark);
        retire_arrays_to(&mut b, arrays, context, array_mark, region_mark);
    }
    b.ins().jump(done, &[]);
    b.switch_to_block(done);
    b.seal_block(done);
    b.ins().return_(&[]);
    b.finalize(module.target_config());
    module
        .define_function(retire, &mut ctx)
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) fn emit_entries(
    module: &mut ObjectModule,
    imports: &Imports<FuncId>,
    graph: &FunctionGraph<'_>,
    program: &Program,
    texts: &BTreeMap<String, cranelift_module::DataId>,
) -> Result<(), String> {
    emit_root(module, imports, graph, program, texts)?;
    if program.uses_cli {
        if program.actors.iter().any(|a| a.generic.is_some()) {
            if program
                .actors
                .iter()
                .any(|actor| actor.generic.as_ref().is_some_and(|g| g.v2))
            {
                actor_v2::emit_descriptors(module, imports, graph, program, texts)?;
            } else {
                generic_actor::emit_descriptors(module, imports, graph, program)?;
            }
        }
        if program.actors.iter().any(|a| a.pipe.is_some()) {
            actor_v2::emit_pipe_descriptors(module, imports, graph, program, texts)?;
        }
        for index in 0..program.tasks.len() {
            emit_task(module, imports, graph, program, index, texts)?;
        }
        return Ok(());
    }
    let mut descriptors = Vec::new();
    for actor in &program.actors {
        descriptors.push(emit_actor(module, imports, graph, actor, program, texts)?);
    }
    crate::http_actor_native::emit_descriptor_table(module, &descriptors)
}

/// One persistent stage allocation holds the same typed continuation layout as
/// a root, plus independent state slots; each receive has its own scratch turn.
pub(super) fn pipe_storage_layout(
    program: &Program,
    graph: &FunctionGraph<'_>,
    index: usize,
) -> Result<(i64, i64, i64), String> {
    let actor = &program.actors[index];
    let (layout, ..) =
        RootLayout::for_function(&program.functions[actor.function], true, program, graph)?;
    let offset = i64::from(layout.array_offset.ok_or("E_PIPE_ARRAY_CONTEXT")?);
    Ok((
        layout.bytes + (actor.fields.len() * 16) as i64,
        offset,
        layout.bytes,
    ))
}
pub(super) fn emit_pipe_receive(
    module: &mut ObjectModule,
    imports: &Imports<FuncId>,
    graph: &FunctionGraph<'_>,
    program: &Program,
    index: usize,
    texts: &BTreeMap<String, cranelift_module::DataId>,
) -> Result<(FuncId, FuncId, FuncId), String> {
    let actor = &program.actors[index];
    let function = &program.functions[actor.function];
    let (mut layout, inline_offsets, rounds) =
        RootLayout::for_function(function, true, program, graph)?;
    layout.bytes += (actor.fields.len() * 16) as i64;
    let step = declare(
        module,
        &format!("atto_pipe_step_{index}"),
        Linkage::Local,
        4,
        &[I64],
    )?;
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(step)
        .signature
        .clone();
    let refs = imports.references(module, &mut ctx);
    let functions = refs_for_helpers(module, &mut ctx, graph.ids);
    let serve_callbacks = serve_refs(module, &mut ctx, graph);
    let task_callbacks = task_refs(module, &mut ctx, graph);
    let (task_v2_prepare, value_layouts, array_access) = v2_refs(module, &mut ctx, graph);
    let counters = graph.counters(module, &mut ctx);
    let texts = refs_for_text(module, &mut ctx, texts);
    let mut fbctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = b.create_block();
    let dispatch = b.create_block();
    let start = b.create_block();
    let fail = b.create_block();
    let exception = b.create_block();
    b.append_block_param(exception, I64);
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    b.seal_block(entry);
    let params = b.block_params(entry).to_vec();
    let context = params[0];
    let mail = params[1];
    let payload = params[2];
    let pc = params[3];
    one_guard(&mut b, mail, fail);
    let storage = root_storage(
        &mut b,
        refs.v2.as_ref().ok_or("E_PIPE_RUNTIME")?.actor_storage,
        context,
        layout,
        fail,
    );
    let arrays = b.ins().iadd_imm_s(
        storage,
        i64::from(layout.array_offset.ok_or("E_PIPE_ARRAY_CONTEXT")?),
    );
    let depth = control::entry_depth(&mut b, &refs, control::IN_ACTOR);
    b.ins().jump(dispatch, &[]);
    b.switch_to_block(start);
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
        locals: LocalStorage::Root(storage, 0),
        array_context: Some(arrays),
        array_frame: None,
        actor_heap: None,
        counters,
        row: None,
        entered: None,
        statement: Default::default(),
        depth,
        breaks: vec![],
        continues: vec![],
        fail,
        exception: Some(exception),
        raised: None,
        protects: Vec::new(),
    };
    let zero = constant(lower.builder, 0);
    let record = lower.allocate_record(
        crate::nominal_frontend::MAIL_SCHEMA,
        0,
        &[mail, payload, zero],
    )?;
    lower.store_local(0, record)?;
    let mut root = RootLower {
        lower,
        context,
        storage,
        layout,
        resumes: ResumeTable::new(),
        program,
        inline_offsets,
        rounds,
        inline_active: vec![],
        recursive: graph.recursive.clone(),
        lane_callback: false,
        pipe_stage: true,
        task_result: None,
        inline_returns: vec![],
        scratch_loop_depth: 0,
        channel_scratch_depth: 0,
        inline_scratch_bases: vec![],
    };
    let counted = root.enter_frame(&function.body);
    if !root.statements(&function.body)? {
        return Err("E_PIPE_RECEIVE_MISSING_RETURN".into());
    }
    root.leave_frame(counted);
    let machine = root
        .resumes
        .dispatch(&mut b, dispatch, start, pc, None, fail)?;
    let machine = layout.checked(machine, storage, true);
    b.switch_to_block(fail);
    b.seal_block(fail);
    let failed = constant(&mut b, ROOT_FAILED);
    b.ins().return_(&[failed]);
    // A normal source exception from a stage is handled by its graph.
    // A panic or invariant failure reaches the distinct fail block.
    b.switch_to_block(exception);
    b.seal_block(exception);
    let thrown = constant(&mut b, ROOT_THROWN);
    b.ins().return_(&[thrown]);
    b.finalize(module.target_config());
    resume_check::check(module.declarations(), step, &ctx.func, &machine)?;
    module
        .define_function(step, &mut ctx)
        .map_err(|e| e.to_string())?;
    let receive = declare(
        module,
        &format!("atto_pipe_receive_{index}"),
        Linkage::Local,
        3,
        &[I64],
    )?;
    let resume = declare(
        module,
        &format!("atto_pipe_resume_{index}"),
        Linkage::Local,
        3,
        &[I64],
    )?;
    for (id, is_receive) in [(receive, true), (resume, false)] {
        let mut ctx = module.make_context();
        ctx.func.signature = module
            .declarations()
            .get_function_decl(id)
            .signature
            .clone();
        let step = module.declare_func_in_func(step, &mut ctx.func);
        let mut fbctx = FunctionBuilderContext::new();
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
        let entry = b.create_block();
        let fail = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        b.seal_block(entry);
        let args = b.block_params(entry).to_vec();
        let zero = constant(&mut b, 0);
        let (payload, pc) = if is_receive {
            (args[2], zero)
        } else {
            let valid = b.ins().icmp_imm_s(IntCC::SignedGreaterThan, args[2], 0);
            guard(&mut b, valid, fail);
            (zero, args[2])
        };
        let result = call(&mut b, step, &[args[0], args[1], payload, pc]);
        b.ins().return_(&[result]);
        b.switch_to_block(fail);
        b.seal_block(fail);
        let denied = constant(&mut b, ROOT_FAILED);
        b.ins().return_(&[denied]);
        b.finalize(module.target_config());
        module
            .define_function(id, &mut ctx)
            .map_err(|e| e.to_string())?;
    }
    // No source defer is admitted in this profile. The scheduler cancels
    // retained service/emit rights and invokes scratch_end once after retirement.
    let cancel = declare(
        module,
        &format!("atto_pipe_cancel_{index}"),
        Linkage::Local,
        2,
        &[],
    )?;
    let mut ctx = module.make_context();
    ctx.func.signature = module
        .declarations()
        .get_function_decl(cancel)
        .signature
        .clone();
    let mut fbctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut fbctx);
    let entry = b.create_block();
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    b.seal_block(entry);
    b.ins().return_(&[]);
    b.finalize(module.target_config());
    module
        .define_function(cancel, &mut ctx)
        .map_err(|e| e.to_string())?;
    Ok((receive, resume, cancel))
}
#[cfg(test)]
mod tests {
    use crate::nominal_frontend;

    #[test]
    fn client_capabilities_and_array_owners_survive_native_actor_continuations() {
        use crate::functional_pipelines::{LinkedImportKind, LinkedUnit};
        let imported = LinkedUnit {
            kind: LinkedImportKind::Module,
            exported_name: "http".into(),
            local_name: "client".into(),
            expected_namespace: None,
            compiler_owned: true,
            source: "define pub module http as end".into(),
            imports: vec![],
            source_identity: None,
            scope: None,
            importer_scope: None,
            package: None,
            importer_package: None,
        };
        let source = r#"
            define actor Proxy as
              susp receive(ActorMail<String> mail):void {
                val request=http.claim(mail.value);
                val buffered=new Array<int>();
                buffered.add(65);
                val opened=trap! await client.request("GET","http://127.0.0.1:18081/",Array.of(Tuple.of("Accept","text/plain")));
                if opened.is_err() do await request.respond(502,"text/plain","unavailable"); return; fi
                val response=(take! opened).unwrap();
                val extracted=trap! response.take_body();
                if extracted.is_err() do await response.close(); request.abort(); return; fi
                val body=(take! extracted).unwrap();
                val chunk=await body.read_chunk(8192);
                for (const byte of chunk){buffered.add(byte);}
                await body.close(); await response.close();
                await request.respond_bytes(200,"application/octet-stream",borrow! buffered);
              }
            end
            pub susp fnc main():void { return; }
        "#;
        assert!(nominal_frontend::parse(source, &[]).is_err());
        let imports = [imported];
        let empty_headers = source.replace(
            "Array.of(Tuple.of(\"Accept\",\"text/plain\"))",
            "new Array<(String,String)>()",
        );
        for candidate in [source, empty_headers.as_str()] {
            let program =
                nominal_frontend::parse(candidate, &imports).expect("checked client profile");
            assert!(
                super::super::emit(&program)
                    .expect("native continuation lowering")
                    .len()
                    > 1000
            );
        }
    }

    #[test]
    fn proxy_data_path_operations_lower_and_keep_their_ownership_rules() {
        use crate::functional_pipelines::{LinkedImportKind, LinkedUnit};
        let imports = [LinkedUnit {
            kind: LinkedImportKind::Module,
            exported_name: "http".into(),
            local_name: "client".into(),
            expected_namespace: None,
            compiler_owned: true,
            source: "define pub module http as end".into(),
            imports: vec![],
            source_identity: None,
            scope: None,
            importer_scope: None,
            package: None,
            importer_package: None,
        }];
        let source = r#"
            define actor Proxy as
              susp receive(ActorMail<String> mail):void {
                val request=http.claim(mail.value);
                if request.method eq "CONNECT" do await request.tunnel(request.target,1000); return; fi
                val opened=trap! await client.forward(borrow! request,request.method,"http://127.0.0.1:18081/",Array.of(Tuple.of("Via","1.1 atto")),65536);
                if opened.is_err() do await request.respond(502,"text/plain","unavailable"); return; fi
                val response=(take! opened).unwrap();
                if request.target eq "/body" do
                  val body=response.take_body();
                  await request.relay(200,"text/plain",take! body,65536);
                  await response.close();
                  return;
                fi
                await request.relay_response(take! response,65536);
              }
            end
            pub susp fnc main():void {
              val server=http.listen_proxy("127.0.0.1",18080,16,65536,1000);
              return;
            }
        "#;
        let program = nominal_frontend::parse(source, &imports).expect("checked data path");
        let object = super::super::emit(&program).expect("native data path");
        for symbol in [
            "ores_source_http_listen_proxy",
            "ores_source_http_client_forward",
            "ores_source_http_exchange_relay",
            "ores_source_http_exchange_relay_response",
            "ores_source_http_exchange_tunnel",
        ] {
            assert!(
                object
                    .windows(symbol.len())
                    .any(|at| at == symbol.as_bytes()),
                "{symbol}"
            );
        }
        for (from, to) in [
            // The runtime consumes the body and the response.
            ("take! body,", "body,"),
            ("take! response,", "response,"),
            ("take! response,", "borrow! response,"),
            (
                "take! response,65536);",
                "take! response,65536); await response.close();",
            ),
            // The exchange is lent, so the guest can still respond.
            ("borrow! request,", "take! request,"),
            ("borrow! request,", "request,"),
            ("request.method,\"http", "1,\"http"),
            ("request.target,1000", "request.target"),
            ("http.listen_proxy(\"127.0.0.1\",", "http.listen_proxy("),
        ] {
            let wrong = source.replace(from, to);
            assert_ne!(wrong, source, "{from}");
            assert!(nominal_frontend::parse(&wrong, &imports).is_err(), "{to}");
        }
        // Only an actor that owns the exchange may hand its socket over.
        let root = source.replace(
            "return;\n            }\n        ",
            "val request=await server.accept(); await request.tunnel(\"127.0.0.1:1\",1); return;\n            }\n        ",
        );
        assert_ne!(root, source);
        assert!(nominal_frontend::parse(&root, &imports).is_err());
    }

    fn actor_source(effects: &str, state: &str, receive: &str) -> String {
        format!(
            "define actor Probe as
             state {{ {state} }}
             susp receive(ActorMail<String> mail): void {effects} {{
               {receive}
             }}
             end
             pub susp fnc main(): void {{ return; }}"
        )
    }

    #[test]
    fn checked_state_loan_and_timer_emit_real_native_object() {
        let source = actor_source(
            "using state.read, state.write",
            "let int count = 0; let String identity = \"worker\";",
            "val request = http.claim(mail.value);
             val count = self.handle_state(critical-write |s| -> {
                 set s.count <- s.count + 1; return s.count;
             });
             val name = self.handle_state(critical-read |s| -> copy!! s.identity);
             await sleep(1ms);
             request.set_header(\"X-Worker\", name);
             await request.respond(200, \"text/plain\", to_string(count));
             return;",
        );
        let program = nominal_frontend::parse(&source, &[]).expect("typed actor source");
        let object = super::super::emit(&program).expect("native actor object");
        assert!(object.len() > 1000);

        // A bare handle_state is the same intrinsic, also when the file has a
        // function of that name; it never reaches that function or an import.
        let bare = source.replace("self.handle_state(", "handle_state(");
        assert_ne!(bare, source);
        let outside = "fnc handle_state(int x): int { return x; }\n";
        for text in [bare.clone(), format!("{outside}{bare}")] {
            let program = nominal_frontend::parse(&text, &[]).expect("bare handle_state");
            let bare_object = super::super::emit(&program).expect("native actor object");
            assert!(bare_object.len() > 1000);
        }
        for wrong in [
            "handle_state(1)",
            "imports::handle_state(critical-read |s| -> s.count)",
        ] {
            let text = format!(
                "{outside}{}",
                bare.replace("await sleep(1ms);", &format!("val z = {wrong};"))
            );
            assert!(nominal_frontend::parse(&text, &[]).is_err(), "{wrong}");
        }
    }

    #[test]
    fn critical_loan_rejects_undeclared_mutation_suspension_and_uncopied_string() {
        for (effects, fields, body) in [
            (
                "using state.read",
                "let int count = 0;",
                "self.handle_state(critical-write |s| -> { set s.count <- 1; });",
            ),
            (
                "using state.read",
                "let int count = 0;",
                "val x = self.handle_state(critical-read |s| -> { set s.count <- 1; return s.count; });",
            ),
            (
                "using state.write",
                "val int count = 0;",
                "self.handle_state(critical-write |s| -> { set s.count <- 1; });",
            ),
            (
                "using state.write",
                "let int count = 0;",
                "self.handle_state(critical-write |s| -> { await sleep(1ms); });",
            ),
        ] {
            let source = actor_source(effects, fields, body);
            assert!(nominal_frontend::parse(&source, &[]).is_err(), "{source}");
        }
        // Without HTTP use this is a general actor, whose reads copy. An HTTP
        // actor must still spell the copy out.
        for (read, accepted) in [("copy!! s.identity", true), ("s.identity", false)] {
            let source = actor_source(
                "using state.read",
                "let String identity = \"worker\";",
                &format!(
                    "val request = http.claim(mail.value);
                     val x = self.handle_state(critical-read |s| -> {read});
                     await request.respond(200, \"text/plain\", x);"
                ),
            );
            let outcome = nominal_frontend::parse(&source, &[]);
            assert_eq!(outcome.is_ok(), accepted, "{source}: {:?}", outcome.err());
        }
    }
    #[test]
    fn suspension_capable_actor_member_uses_current_receive_continuation() {
        let valid = r#"
            define actor Probe as
              suspends checkpoint(int value): int {
                rt cooperate;
                return value + 1;
              }
              suspends receive(ActorMail<String> mail): void {
                val request = http.claim(mail.value);
                val result = self.checkpoint(41);
                await request.respond(200, "text/plain", to_string(result));
                return;
              }
            end
            pub susp fnc main(): void { return; }"#;
        let program = nominal_frontend::parse(valid, &[]).expect("suspends actor member");
        assert!(
            super::super::emit(&program)
                .expect("compiled member continuation")
                .len()
                > 1000
        );
        let invalid = valid.replace("suspends checkpoint", "checkpoint");
        assert!(nominal_frontend::parse(&invalid, &[]).is_err());
    }
    #[test]
    fn serve_callback_descriptor_keeps_read_receiver_and_owned_request() {
        let valid = r#"
            define actor Worker as
              receive(ActorMail<String> mail): void {
                val request = http.claim(mail.value);
                request.abort();
                return;
              }
            end
            define class Dispatcher as
              val HttpServer server;
              pub constructor(rebind HttpServer server) { self.server = take! server; }
              pub susp dispatch(self, rebind mut HttpExchange request): void {
                await request.respond(200, "text/plain", "ok");
                return;
              }
              pub serve(int lanes): Future<void> { return self.server.serve(self, "dispatch", lanes); }
            end
            pub susp fnc main(): void {
              val server = http.listen("127.0.0.1", 0, 8, 1024, 1000);
              val dispatcher = new Dispatcher(take! server);
              await dispatcher.serve(2);
              return;
            }"#;
        let program = nominal_frontend::parse(valid, &[]).expect("typed serve callback");
        assert_eq!(program.serve_callbacks.len(), 1);
        assert!(
            super::super::emit(&program)
                .expect("native serve callback")
                .len()
                > 1000
        );
        let invalid = valid.replace("dispatch(self,", "dispatch(mut self,");
        assert!(nominal_frontend::parse(&invalid, &[]).is_err());
    }
}
