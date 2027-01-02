//! `throw!`, `raise!`, `panic!` and the cleanup regions they cross.
//!
//! Every edge is an ordinary jump inside one function, or a status next to
//! the return value between functions. Nothing unwinds a native stack, so a
//! suspended frame and a running one follow the same edges.

use super::*;
use crate::nominal_frontend::{CliOp, ERROR_HAS_FIELDS, TrapLayers};
use cranelift_codegen::ir::{Inst, InstructionData, Opcode};

/// Set in the call depth of code that runs for an actor. A panic there skips
/// cleanup, because the actor's whole heap is reclaimed with it.
///
/// Every guest function takes its call depth as one word: the number of calls
/// below this bit, and the lowest stack address that guest code may reach above
/// it. An address of zero means that the runtime does not know the stack.
pub(super) const IN_ACTOR: i64 = 1 << (STACK_LIMIT_SHIFT - 1);
const DEPTH_MASK: i64 = IN_ACTOR - 1;
/// User addresses have at most 48 bits.
const STACK_LIMIT_SHIFT: i64 = 16;
const _: () = assert!(MAX_NATIVE_CALL_DEPTH < DEPTH_MASK);

/// The call depth of code that native code calls. `marker` is zero or `IN_ACTOR`.
pub(super) fn entry_depth(
    b: &mut FunctionBuilder<'_>,
    refs: &Imports<FuncRef>,
    marker: i64,
) -> Value {
    let limit = call(b, refs.stack_limit, &[]);
    let limit = b.ins().ishl_imm_s(limit, STACK_LIMIT_SHIFT);
    b.ins().bor_imm_s(limit, marker)
}

/// The reserve under the stack limit holds a frame of this size and what the
/// runtime needs. A function that may need more checks its own frame.
const LARGE_FRAME: i64 = 16 * 1024;

/// The check of a function's own frame. Its size is only known when the whole
/// function has been built, so the check is completed or removed then.
pub(super) struct FrameCheck {
    room: Inst,
    fits: Inst,
}
impl FrameCheck {
    /// `brief` is the number of values of a debugger's checks. Each is gone before the
    /// next check, so they do not add up. The reserve has room for those of one.
    pub(super) fn complete(self, function: &mut cranelift_codegen::ir::Function, brief: usize) {
        // At most one 8-byte spill slot for every value, and as much again for
        // what the code generator adds.
        let slots: i64 = function
            .sized_stack_slots
            .values()
            .map(|slot| i64::from(slot.size))
            .sum();
        let values = match brief {
            0 => function.dfg.num_values(),
            // The checks split the code, for which the builder makes many values that it
            // then finds to be the same as others.
            _ => {
                let dfg = &function.dfg;
                let lasting = dfg.values().filter(|value| dfg.value_is_attached(*value));
                lasting.count().saturating_sub(brief)
            }
        };
        let room = values as i64 * 16 + slots;
        let (inst, value) = if room > LARGE_FRAME {
            (self.room, room)
        } else {
            (self.fits, 1)
        };
        function.dfg.insts[inst] = InstructionData::UnaryImm {
            opcode: Opcode::Iconst,
            imm: value.into(),
        };
    }
}

/// Function statuses. The value slot carries the error of the last two.
pub(super) const CALL_THROWN: i64 = 2;
pub(super) const CALL_RAISED: i64 = 3;

/// An error value that is not a record yet. Zero means a host operation
/// failed. The record is only built where something catches it.
pub(super) const HOST_FAILURE: i64 = 0;
pub(super) const OVERFLOW: i64 = -1;
pub(super) const ZERO_DIVISOR: i64 = -2;
pub(super) const SHIFT_COUNT: i64 = -3;
const OPTION_UNWRAP: i64 = -4;
const RESULT_UNWRAP: i64 = -5;
const HOST_MESSAGE: &str = "source callable failed";
const FAULTS: [(i64, &str); 5] = [
    (OVERFLOW, "integer overflow"),
    (ZERO_DIVISOR, "division by zero"),
    (SHIFT_COUNT, "shift count out of range"),
    (OPTION_UNWRAP, "called Option::unwrap() on a None value"),
    (RESULT_UNWRAP, "called Result::unwrap() on an Err value"),
];

/// Why a statement fails, for atto_source_mail_fault_v1 in an object for
/// debugging. Code that catches the failure says so with `caught`.
#[derive(Clone, Copy)]
pub(super) enum Reason {
    Throw = 1,
    Raise,
    Panic,
    Overflow,
    ZeroDivisor,
    ShiftCount,
    OutOfBounds,
    Other,
}
/// The statement that is being lowered, in an object for debugging.
#[derive(Clone, Copy, Default)]
pub(super) struct Statement {
    pub(super) row: Option<u32>,
    /// Where a failure goes that leaves these statements.
    outside: Option<Block>,
    /// A `fail` of this statement alone, which names it first.
    named: Option<Block>,
}

/// What `end_statements` goes back to.
pub(super) type Enclosing = (Statement, Block, super::probes::Mark);

/// The texts that building a caught error may need.
pub(super) fn error_texts(texts: &mut BTreeMap<String, ()>) {
    texts.insert(HOST_MESSAGE.into(), ());
    for (_, message) in FAULTS {
        texts.insert(message.into(), ());
    }
}

/// The upper half of an error's code word names its nominal type. Zero is
/// plain Error.
const IDENTITY_SHIFT: i64 = 32;
/// The error `trap!` makes of a None. It has a type of its own, no number
/// that a program could mistake for a registered code.
const ABSENT: i64 = 1 << 30;
const ABSENT_MESSAGE: &str = "value is None";
pub(super) fn absence_text(texts: &mut BTreeMap<String, ()>) {
    texts.insert(ABSENT_MESSAGE.into(), ());
}

// How control left the protected statements.
const FELL_THROUGH: i64 = 0;
const RETURNED: i64 = 1;
const BROKE: i64 = 2;
const CONTINUED: i64 = 3;
const THREW: i64 = 4;
const RAISED: i64 = 5;
const PANICKED: i64 = 6;

/// A cleanup whose protected statements are being lowered. There is one copy
/// of the cleanup; `kind` and `value` remember where to go afterwards, in
/// frame slots, so the cleanup may suspend.
pub(super) struct Protected {
    kind: usize,
    value: usize,
    cleanup: Block,
    loops: usize,
    /// Whether a `return` left through here, and whether it had a value.
    returned: Option<bool>,
    broke: bool,
    continued: bool,
}

/// Protected statements that are lowered, and the edges outside them.
pub(super) struct Region {
    exits: Protected,
    ends: bool,
    exception: Option<Block>,
    raised: Option<Block>,
    fail: Block,
}

impl<'b> Lower<'_, 'b> {
    pub(super) fn error_block(&mut self) -> Block {
        let block = self.builder.create_block();
        self.builder.append_block_param(block, I64);
        block
    }
    /// Continues at `edge` with the error, or fails where nothing handles it.
    pub(super) fn edge(&self, edge: Option<Block>, error: Value) -> (Block, Vec<BlockArg>) {
        match edge {
            Some(block) => (block, vec![BlockArg::Value(error)]),
            None => (self.fail, vec![]),
        }
    }
    /// Enters a list of statements. `end_statements` takes the result.
    pub(super) fn begin_statements(&mut self) -> Enclosing {
        let enclosing = self.statement;
        self.statement.outside = Some(self.fail);
        self.statement.named = None;
        (enclosing, self.fail, self.frames.begin())
    }
    pub(super) fn end_statements(&mut self, enclosing: Enclosing) {
        self.seal_statement();
        let frames;
        (self.statement, self.fail, frames) = enclosing;
        self.frames.end(frames);
    }
    fn seal_statement(&mut self) {
        if let Some(block) = self.statement.named.take() {
            self.builder.seal_block(block);
        }
    }
    /// The failures that follow belong to this statement. Everything that jumps
    /// to `fail` names it on the way.
    pub(super) fn begin_statement(&mut self, row: u32) -> Result<(), String> {
        self.seal_statement();
        let outside = self.statement.outside.ok_or("E_DEBUG_STATEMENT")?;
        self.statement.row = Some(row);
        let named = self.builder.create_block();
        let code = self.builder.create_block();
        self.builder.ins().jump(code, &[]);
        self.builder.switch_to_block(named);
        self.failure(Reason::Other);
        self.builder.ins().jump(outside, &[]);
        self.builder.switch_to_block(code);
        self.builder.seal_block(code);
        self.statement.named = Some(named);
        self.fail = named;
        Ok(())
    }
    /// As `guard(valid, fail)`, for a failure with a reason of its own.
    pub(super) fn check(&mut self, valid: Value, reason: Reason) {
        let target = self.fail;
        self.check_or(valid, reason, target, &[]);
    }
    fn check_or(&mut self, valid: Value, reason: Reason, target: Block, args: &[BlockArg]) {
        let normal = self.builder.create_block();
        if self.statement.row.is_some() {
            let failed = self.builder.create_block();
            self.builder.ins().brif(valid, normal, &[], failed, &[]);
            self.builder.switch_to_block(failed);
            self.builder.seal_block(failed);
            self.failure(reason);
            self.builder.ins().jump(target, args);
        } else {
            self.builder.ins().brif(valid, normal, &[], target, args);
        }
        self.builder.switch_to_block(normal);
        self.builder.seal_block(normal);
    }
    /// `panic! error;`. Whoever waits for the end of an actor may ask why.
    pub(super) fn panic_with(&mut self, source: &Guest, error: Value) {
        // A panic that the compiler writes itself has no Error.
        let compiled = matches!(source, Guest::Int(_) | Guest::Text(_));
        if let (false, Some(cli)) = (compiled, &self.imports.cli) {
            call(self.builder, cli.panicked, &[error]);
        }
        self.panic();
    }
    pub(super) fn panic(&mut self) {
        self.failure(Reason::Panic);
        self.builder.ins().jump(self.fail, &[]);
    }
    pub(super) fn throw(&mut self, error: Value) {
        self.failure(Reason::Throw);
        let (target, args) = self.edge(self.exception, error);
        self.builder.ins().jump(target, &args);
    }
    pub(super) fn raise(&mut self, error: Value) {
        self.failure(Reason::Raise);
        let (target, args) = self.edge(self.raised, error);
        self.builder.ins().jump(target, &args);
    }
    /// Throws one of the arithmetic faults unless `valid` holds.
    pub(super) fn fault_unless(&mut self, valid: Value, fault: i64) {
        let reason = match fault {
            OVERFLOW => Reason::Overflow,
            ZERO_DIVISOR => Reason::ZeroDivisor,
            SHIFT_COUNT => Reason::ShiftCount,
            _ => Reason::Throw,
        };
        let fault = constant(self.builder, fault);
        let (target, args) = self.edge(self.exception, fault);
        self.check_or(valid, reason, target, &args);
    }
    /// A failed `unwrap()` is an ordinary throw.
    pub(super) fn unwrap_or_throw(&mut self, valid: Value, schema: i64) {
        let option = schema < crate::nominal_frontend::RESULT_SCHEMAS;
        let fault = if option { OPTION_UNWRAP } else { RESULT_UNWRAP };
        self.fault_unless(valid, fault);
    }
    pub(super) fn fault_if(&mut self, invalid: Value, fault: i64) {
        let valid = self.builder.ins().icmp_imm_s(IntCC::Equal, invalid, 0);
        self.fault_unless(valid, fault);
    }
    /// Checks the number of calls, and the stack if this function may need much.
    pub(super) fn bounded_depth(
        builder: &mut FunctionBuilder<'b>,
        depth: Value,
    ) -> (Value, FrameCheck) {
        let calls = builder.ins().band_imm_s(depth, DEPTH_MASK);
        let counted =
            builder
                .ins()
                .icmp_imm_s(IntCC::UnsignedLessThanOrEqual, calls, MAX_NATIVE_CALL_DEPTH);
        let room = constant(builder, 0);
        let fits = Self::stack_fits(builder, depth, Some(room));
        let inst = |value| builder.func.dfg.value_def(value).unwrap_inst();
        let frame = FrameCheck {
            room: inst(room),
            fits: inst(fits),
        };
        (builder.ins().band(counted, fits), frame)
    }
    fn stack_fits(builder: &mut FunctionBuilder<'b>, depth: Value, room: Option<Value>) -> Value {
        let mut stack = builder.ins().get_stack_pointer(I64);
        if let Some(room) = room {
            stack = builder.ins().isub(stack, room);
        }
        // The limit is above the other parts of the depth, which are less than
        // one byte of stack here.
        let stack = builder.ins().ishl_imm_s(stack, STACK_LIMIT_SHIFT);
        builder
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, stack, depth)
    }
    /// Fails when too little stack is left for a call. The caller checks, so that
    /// a function that calls nothing needs no frame for it.
    pub(super) fn check_stack(&mut self) {
        let fits = Self::stack_fits(self.builder, self.depth, None);
        guard(self.builder, fits, self.fail);
    }
    pub(super) fn checked_call_status(&mut self, value: Value, status: Value) {
        let normal = self.builder.create_block();
        let failed = self.builder.create_block();
        self.builder.ins().brif(status, failed, &[], normal, &[]);
        self.builder.switch_to_block(failed);
        self.builder.seal_block(failed);
        // Counts only if the callee did not say it: an operation of the host.
        self.failure(Reason::Other);
        let next = self.builder.create_block();
        let thrown = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::Equal, status, CALL_THROWN);
        let (target, args) = self.edge(self.exception, value);
        self.builder.ins().brif(thrown, target, &args, next, &[]);
        self.builder.switch_to_block(next);
        self.builder.seal_block(next);
        let raised = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::Equal, status, CALL_RAISED);
        let (target, args) = self.edge(self.raised, value);
        self.builder
            .ins()
            .brif(raised, target, &args, self.fail, &[]);
        self.builder.switch_to_block(normal);
        self.builder.seal_block(normal);
    }
    /// The Error record for a caught error value.
    pub(super) fn caught_error(&mut self, error: Value) -> Result<Value, String> {
        let join = self.error_block();
        let build = self.builder.create_block();
        let given = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::SignedGreaterThan, error, HOST_FAILURE);
        self.builder
            .ins()
            .brif(given, join, &[BlockArg::Value(error)], build, &[]);
        self.builder.switch_to_block(build);
        self.builder.seal_block(build);
        for (fault, message) in FAULTS {
            let yes = self.builder.create_block();
            let no = self.builder.create_block();
            let this = self.builder.ins().icmp_imm_s(IntCC::Equal, error, fault);
            self.builder.ins().brif(this, yes, &[], no, &[]);
            self.builder.switch_to_block(yes);
            self.builder.seal_block(yes);
            let record = self.error_record(1, message)?;
            self.builder.ins().jump(join, &[BlockArg::Value(record)]);
            self.builder.switch_to_block(no);
            self.builder.seal_block(no);
        }
        let record = if self.imports.cli.is_some() {
            self.cli_trapped_error()?
        } else {
            self.error_record(1, HOST_MESSAGE)?
        };
        self.builder.ins().jump(join, &[BlockArg::Value(record)]);
        self.builder.switch_to_block(join);
        self.builder.seal_block(join);
        Ok(self.builder.block_params(join)[0])
    }
    /// Joins the layers of a trapped Option or Result.
    pub(super) fn trap_flat(&mut self, layers: TrapLayers, value: Value) -> Result<Value, String> {
        let join = self.error_block();
        let failed = self.error_block();
        let trapped = self.sum_tag(layers.wrapped, value);
        let inner = self.sum_payload(layers.wrapped, value);
        let given = self.builder.create_block();
        self.builder
            .ins()
            .brif(trapped, given, &[], failed, &[BlockArg::Value(inner)]);
        self.builder.switch_to_block(given);
        self.builder.seal_block(given);
        if !layers.option && layers.inner == layers.target {
            self.builder.ins().jump(join, &[BlockArg::Value(inner)]);
        } else {
            let tag = self.sum_tag(layers.inner, inner);
            let payload = self.sum_payload(layers.inner, inner);
            let present = self.builder.create_block();
            let absent = self.builder.create_block();
            self.builder.ins().brif(tag, present, &[], absent, &[]);
            self.builder.switch_to_block(present);
            self.builder.seal_block(present);
            let ok = constant(self.builder, 1);
            let result = self.allocate_record(layers.target, 0, &[ok, payload])?;
            self.builder.ins().jump(join, &[BlockArg::Value(result)]);
            self.builder.switch_to_block(absent);
            self.builder.seal_block(absent);
            let error = if layers.option {
                self.error_record(ABSENT << IDENTITY_SHIFT, ABSENT_MESSAGE)?
            } else {
                payload
            };
            self.builder.ins().jump(failed, &[BlockArg::Value(error)]);
        }
        self.builder.switch_to_block(failed);
        self.builder.seal_block(failed);
        let error = self.builder.block_params(failed)[0];
        let err = constant(self.builder, 0);
        let result = self.allocate_record(layers.target, 0, &[err, error])?;
        self.builder.ins().jump(join, &[BlockArg::Value(result)]);
        self.builder.switch_to_block(join);
        self.builder.seal_block(join);
        Ok(self.builder.block_params(join)[0])
    }
    fn sum_payload(&mut self, schema: i64, sum: Value) -> Value {
        let schema = constant(self.builder, schema);
        let field = constant(self.builder, 1);
        call(self.builder, self.imports.get, &[sum, schema, field])
    }
    /// The class name of an uncaught error, or zero for plain Error.
    pub(super) fn error_name(
        &mut self,
        classes: &[(i64, String)],
        error: Value,
    ) -> Result<Value, String> {
        let join = self.error_block();
        if !classes.is_empty() {
            let schema = constant(self.builder, crate::nominal_frontend::ERROR_SCHEMA);
            let field = constant(self.builder, 0);
            let code = call(self.builder, self.imports.get, &[error, schema, field]);
            for (identity, name) in classes {
                let yes = self.builder.create_block();
                let no = self.builder.create_block();
                let this = self.builder.ins().icmp_imm_s(IntCC::Equal, code, *identity);
                self.builder.ins().brif(this, yes, &[], no, &[]);
                self.builder.switch_to_block(yes);
                self.builder.seal_block(yes);
                let name = self.expression(&Guest::Text(name.clone()))?;
                self.builder.ins().jump(join, &[BlockArg::Value(name)]);
                self.builder.switch_to_block(no);
                self.builder.seal_block(no);
            }
        }
        let none = constant(self.builder, 0);
        self.builder.ins().jump(join, &[BlockArg::Value(none)]);
        self.builder.switch_to_block(join);
        self.builder.seal_block(join);
        Ok(self.builder.block_params(join)[0])
    }
    /// An Error the runtime published as a code word and a message. For a
    /// class with fields the second word is the whole record.
    pub(super) fn published_error(&mut self, code: Value, message: Value) -> Result<Value, String> {
        let join = self.error_block();
        let build = self.builder.create_block();
        let whole = self.builder.ins().band_imm_s(code, ERROR_HAS_FIELDS);
        self.builder
            .ins()
            .brif(whole, join, &[BlockArg::Value(message)], build, &[]);
        self.builder.switch_to_block(build);
        self.builder.seal_block(build);
        let record =
            self.allocate_record(crate::nominal_frontend::ERROR_SCHEMA, 0, &[code, message])?;
        self.builder.ins().jump(join, &[BlockArg::Value(record)]);
        self.builder.switch_to_block(join);
        self.builder.seal_block(join);
        Ok(self.builder.block_params(join)[0])
    }
    fn error_record(&mut self, code: i64, message: &str) -> Result<Value, String> {
        let code = constant(self.builder, code);
        let message = self.expression(&Guest::Text(message.into()))?;
        self.allocate_record(crate::nominal_frontend::ERROR_SCHEMA, 0, &[code, message])
    }
}

/// Lowering shared by ordinary functions and by suspendable frames. They only
/// differ in where locals live and in what a return does.
pub(super) trait Control<'a, 'b: 'a> {
    fn core(&mut self) -> &mut Lower<'a, 'b>;
    fn run(&mut self, code: &[Instruction]) -> Result<bool, String>;
    fn value(&mut self, value: &Guest) -> Result<Value, String>;
    /// A return with no cleanup left to run.
    fn complete(&mut self, value: Option<Value>) -> Result<(), String>;

    /// Whether a panic here skips cleanup, because it ends a whole actor. A
    /// frame that is cancelled, or stopped by a failed task, does clean up.
    fn panics_skip_cleanup(&mut self) -> Value {
        let core = self.core();
        core.builder.ins().band_imm_s(core.depth, IN_ACTOR)
    }
    /// Tells the runtime that a cleanup begins or is over. Neither a cancellation
    /// nor a failed task of a scope stops the body in the middle of one.
    fn cleanup_running(&mut self, _begins: bool) {}
    /// Waits for the tasks of a scope whose body is over, and fails as they did.
    fn close_task_scope(&mut self, _scope: &Guest, _cancel: Value) -> Result<(), String> {
        Err("E_TASK_SCOPE_PROFILE".into())
    }

    fn leave(&mut self, kind: i64, value: Option<Value>) -> Result<(), String> {
        let core = self.core();
        let scope = core.protects.last().ok_or("E_CLEANUP_SCOPE")?;
        let (kind_slot, value_slot, cleanup) = (scope.kind, scope.value, scope.cleanup);
        let kind = constant(core.builder, kind);
        core.store_local(kind_slot, kind)?;
        // Always written, so a suspended frame never holds a stale value.
        let value = value.unwrap_or_else(|| constant(core.builder, 0));
        core.store_local(value_slot, value)?;
        core.builder.ins().jump(cleanup, &[]);
        Ok(())
    }
    fn finish_return(&mut self, value: Option<Value>) -> Result<(), String> {
        if let Some(scope) = self.core().protects.last_mut() {
            scope.returned = Some(value.is_some());
            return self.leave(RETURNED, value);
        }
        self.complete(value)
    }
    fn finish_loop_exit(&mut self, continues: bool) -> Result<(), String> {
        let core = self.core();
        let loops = core.breaks.len();
        if let Some(scope) = core
            .protects
            .last_mut()
            .filter(|scope| scope.loops == loops)
        {
            let kind = if continues {
                scope.continued = true;
                CONTINUED
            } else {
                scope.broke = true;
                BROKE
            };
            return self.leave(kind, None);
        }
        let target = if continues {
            *core.continues.last().ok_or("E_NOMINAL_CONTINUE_TARGET")?
        } else {
            *core.breaks.last().ok_or("E_NOMINAL_BREAK_TARGET")?
        };
        core.builder.ins().jump(target, &[]);
        Ok(())
    }
    /// `trap!`: a thrown error becomes Err, everything else passes.
    fn trap(&mut self, schema: i64, is_result: bool, operand: &Guest) -> Result<Value, String> {
        let core = self.core();
        let thrown = core.error_block();
        let join = core.error_block();
        let outer = core.exception.replace(thrown);
        let value = self.value(operand)?;
        let core = self.core();
        core.exception = outer;
        let result = if is_result {
            value
        } else {
            let ok = constant(core.builder, 1);
            core.allocate_record(schema, 0, &[ok, value])?
        };
        core.builder.ins().jump(join, &[BlockArg::Value(result)]);
        core.builder.switch_to_block(thrown);
        core.builder.seal_block(thrown);
        core.caught();
        let error = core.builder.block_params(thrown)[0];
        let error = core.caught_error(error)?;
        let err = constant(core.builder, 0);
        let result = core.allocate_record(schema, 0, &[err, error])?;
        core.builder.ins().jump(join, &[BlockArg::Value(result)]);
        core.builder.switch_to_block(join);
        core.builder.seal_block(join);
        Ok(core.builder.block_params(join)[0])
    }
    fn lower_try(
        &mut self,
        body: &[Instruction],
        slot: usize,
        catch: &[Instruction],
    ) -> Result<bool, String> {
        let core = self.core();
        let handler = core.error_block();
        let join = core.builder.create_block();
        let outer = core.exception.replace(handler);
        let body_returns = self.run(body)?;
        let core = self.core();
        core.exception = outer;
        if !body_returns {
            core.builder.ins().jump(join, &[]);
        }
        core.builder.switch_to_block(handler);
        core.builder.seal_block(handler);
        let error = core.builder.block_params(handler)[0];
        let error = core.caught_error(error)?;
        core.store_local(slot, error)?;
        let catch_returns = self.run(catch)?;
        let core = self.core();
        if !catch_returns {
            core.builder.ins().jump(join, &[]);
        }
        if body_returns && catch_returns {
            return Ok(true);
        }
        core.builder.switch_to_block(join);
        core.builder.seal_block(join);
        Ok(false)
    }
    fn lower_protect(
        &mut self,
        body: &[Instruction],
        kind: usize,
        value: usize,
        cleanup: &[Instruction],
        finally: bool,
    ) -> Result<bool, String> {
        let region = self.protected_body(body, kind, value)?;
        if let [Instruction::Eval(Guest::Cli(CliOp::TaskScopeClose, operands))] = cleanup {
            // The failure of a task is thrown behind the scope, not a panic.
            let core = self.core();
            let ended = core.load_local(kind)?;
            let failed =
                core.builder
                    .ins()
                    .icmp_imm_s(IntCC::SignedGreaterThanOrEqual, ended, THREW);
            let cancel = core.builder.ins().uextend(I64, failed);
            self.close_task_scope(&operands[0], cancel)?;
            return self.resume_exit(&region, kind, value, false);
        }
        // An error that escapes a `defer` is a panic, one of a `finally` is not
        // always: see `second_error`.
        let core = self.core();
        let escaped = core.error_block();
        let broken = core.builder.create_block();
        let [thrown, raised] = [(); 2].map(|()| if finally { core.error_block() } else { escaped });
        core.exception = Some(thrown);
        core.raised = Some(raised);
        core.fail = broken;
        self.cleanup_running(true);
        let cleanup_ends = self.run(cleanup)?;
        if !cleanup_ends {
            self.cleanup_running(false);
        }
        let core = self.core();
        core.exception = region.exception;
        core.raised = region.raised;
        core.fail = region.fail;
        // Where the cleanup went on, if it did.
        let after = (!cleanup_ends).then(|| {
            let after = core.builder.create_block();
            core.builder.ins().jump(after, &[]);
            after
        });
        core.builder.switch_to_block(broken);
        core.builder.seal_block(broken);
        let error = constant(core.builder, HOST_FAILURE);
        core.builder.ins().jump(escaped, &[BlockArg::Value(error)]);
        if finally {
            self.second_error(thrown, THREW, (kind, value), escaped)?;
            self.second_error(raised, RAISED, (kind, value), escaped)?;
        }
        let core = self.core();
        core.builder.switch_to_block(escaped);
        core.builder.seal_block(escaped);
        self.cleanup_running(false);
        let core = self.core();
        // The runtime keeps it when a stronger outcome, a cancellation, hides it.
        if let Some(cli) = &core.imports.cli {
            let report = cli.cleanup_failed;
            let error = core.builder.block_params(escaped)[0];
            call(core.builder, report, &[error]);
        }
        core.builder.ins().jump(region.fail, &[]);
        let Some(after) = after else {
            return Ok(true);
        };
        core.builder.switch_to_block(after);
        core.builder.seal_block(after);
        self.resume_exit(&region, kind, value, cleanup_ends)
    }
    /// An error left a `finally` through `block`. It goes on in place of how the
    /// statements had ended, but a panic or a cancellation stays the outcome.
    /// When another error was on its way, the new one is a panic inside an
    /// actor. Outside, it replaces the first, unless that was raised and this
    /// one is only thrown.
    fn second_error(
        &mut self,
        block: Block,
        exit: i64,
        (kind, value): (usize, usize),
        escaped: Block,
    ) -> Result<(), String> {
        let core = self.core();
        core.builder.switch_to_block(block);
        core.builder.seal_block(block);
        let error = core.builder.block_params(block)[0];
        let pending = core.load_local(kind)?;
        let in_actor = self.panics_skip_cleanup();
        let core = self.core();
        let in_actor = core.builder.ins().icmp_imm_s(IntCC::NotEqual, in_actor, 0);
        let second = core
            .builder
            .ins()
            .icmp_imm_s(IntCC::SignedGreaterThanOrEqual, pending, THREW);
        let second = core.builder.ins().band(in_actor, second);
        let stopped =
            core.builder
                .ins()
                .icmp_imm_s(IntCC::SignedGreaterThanOrEqual, pending, PANICKED);
        let panics = core.builder.ins().bor(second, stopped);
        let goes_on = core.builder.create_block();
        core.builder
            .ins()
            .brif(panics, escaped, &[BlockArg::Value(error)], goes_on, &[]);
        core.builder.switch_to_block(goes_on);
        core.builder.seal_block(goes_on);
        self.cleanup_running(false);
        let core = self.core();
        if exit == RAISED {
            core.raise(error);
            return Ok(());
        }
        let keeps = core.builder.create_block();
        let replaces = core.builder.create_block();
        let was_raised = core.builder.ins().icmp_imm_s(IntCC::Equal, pending, RAISED);
        core.builder
            .ins()
            .brif(was_raised, keeps, &[], replaces, &[]);
        core.builder.switch_to_block(keeps);
        core.builder.seal_block(keeps);
        let first = core.load_local(value)?;
        core.raise(first);
        core.builder.switch_to_block(replaces);
        core.builder.seal_block(replaces);
        core.throw(error);
        Ok(())
    }
    /// Lowers statements whose every exit arrives at one cleanup, and goes on
    /// where that cleanup begins.
    fn protected_body(
        &mut self,
        body: &[Instruction],
        kind: usize,
        value: usize,
    ) -> Result<Region, String> {
        let core = self.core();
        let entry = core.builder.create_block();
        let thrown = core.error_block();
        let raised = core.error_block();
        let panicked = core.builder.create_block();
        core.protects.push(Protected {
            kind,
            value,
            cleanup: entry,
            loops: core.breaks.len(),
            returned: None,
            broke: false,
            continued: false,
        });
        let outer_exception = core.exception.replace(thrown);
        let outer_raised = core.raised.replace(raised);
        let outer_fail = std::mem::replace(&mut core.fail, panicked);
        let ends = self.run(body)?;
        if !ends {
            self.leave(FELL_THROUGH, None)?;
        }
        for (block, exit) in [(thrown, THREW), (raised, RAISED)] {
            let core = self.core();
            core.builder.switch_to_block(block);
            core.builder.seal_block(block);
            let error = core.builder.block_params(block)[0];
            self.leave(exit, Some(error))?;
        }
        let core = self.core();
        core.builder.switch_to_block(panicked);
        core.builder.seal_block(panicked);
        let skips = self.panics_skip_cleanup();
        let core = self.core();
        let clean = core.builder.create_block();
        core.builder.ins().brif(skips, outer_fail, &[], clean, &[]);
        core.builder.switch_to_block(clean);
        core.builder.seal_block(clean);
        self.leave(PANICKED, None)?;
        let core = self.core();
        let exits = core.protects.pop().ok_or("E_CLEANUP_SCOPE")?;
        core.exception = outer_exception;
        core.raised = outer_raised;
        core.fail = outer_fail;
        core.builder.switch_to_block(entry);
        core.builder.seal_block(entry);
        Ok(Region {
            exits,
            ends,
            exception: outer_exception,
            raised: outer_raised,
            fail: outer_fail,
        })
    }
    /// Continues behind the cleanup in the way the statements had ended.
    fn resume_exit(
        &mut self,
        region: &Region,
        kind: usize,
        value: usize,
        cleanup_ends: bool,
    ) -> Result<bool, String> {
        if cleanup_ends {
            return Ok(true);
        }
        let exits = &region.exits;
        let pending = self.core().load_local(kind)?;
        for exit in [RETURNED, BROKE, CONTINUED, THREW, RAISED] {
            let used = match exit {
                RETURNED => exits.returned.is_some(),
                BROKE => exits.broke,
                CONTINUED => exits.continued,
                _ => true,
            };
            if !used {
                continue;
            }
            let core = self.core();
            let yes = core.builder.create_block();
            let no = core.builder.create_block();
            let this = core.builder.ins().icmp_imm_s(IntCC::Equal, pending, exit);
            core.builder.ins().brif(this, yes, &[], no, &[]);
            core.builder.switch_to_block(yes);
            core.builder.seal_block(yes);
            let result = core.load_local(value)?;
            match exit {
                RETURNED => {
                    self.finish_return(exits.returned.unwrap_or(false).then_some(result))?
                }
                BROKE => self.finish_loop_exit(false)?,
                CONTINUED => self.finish_loop_exit(true)?,
                THREW => core.throw(result),
                _ => core.raise(result),
            }
            let core = self.core();
            core.builder.switch_to_block(no);
            core.builder.seal_block(no);
        }
        let core = self.core();
        if region.ends {
            core.builder.ins().jump(region.fail, &[]);
            return Ok(true);
        }
        let done = core.builder.create_block();
        let pending = core.load_local(kind)?;
        let normal = core
            .builder
            .ins()
            .icmp_imm_s(IntCC::Equal, pending, FELL_THROUGH);
        core.builder.ins().brif(normal, done, &[], region.fail, &[]);
        core.builder.switch_to_block(done);
        core.builder.seal_block(done);
        Ok(false)
    }
}

impl<'a, 'b: 'a> Control<'a, 'b> for Lower<'a, 'b> {
    fn core(&mut self) -> &mut Lower<'a, 'b> {
        self
    }
    fn run(&mut self, code: &[Instruction]) -> Result<bool, String> {
        self.statements(code)
    }
    fn value(&mut self, value: &Guest) -> Result<Value, String> {
        self.expression(value)
    }
    fn complete(&mut self, value: Option<Value>) -> Result<(), String> {
        let value = value.unwrap_or_else(|| constant(self.builder, 0));
        self.counters
            .call(self.builder, self.row, CallEvent::Normal);
        if let Some(exit) = self.array_frame.and_then(|frame| frame.exit) {
            self.builder.ins().jump(exit, &[BlockArg::Value(value)]);
            return Ok(());
        }
        let success = self.builder.ins().iconst(I32, 0);
        self.builder.ins().return_(&[value, success]);
        Ok(())
    }
}
