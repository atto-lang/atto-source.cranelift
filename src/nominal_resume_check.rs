//! Checks the emitted state machine of every suspendable function.
//!
//! An `await` compiles to a resume point: the step function returns, and a
//! later call enters it again with the number of that point. Registers and the
//! native stack are gone by then; only the frame storage is left. The lowering
//! must therefore never use a value that did not survive.
//!
//! This check does not trust the lowering. It reads the finished CLIF function
//! and the list of suspension sites, and refuses the program unless:
//!
//! 1. each resume number enters its own block, and an unknown number fails;
//! 2. no register and no stack slot is used after a resume unless this entry
//!    defined it (dominance, and definite stores for stack slots);
//! 3. every frame slot read was written on every path that leads to the read,
//!    also through a suspension. A way that a test of a frame word rules out,
//!    because the word was last set to another number, does not count;
//! 4. no variable is used that this entry neither assigned nor restored;
//! 5. after the runtime accepted a suspension the step returns without
//!    touching the frame, which another thread may already run;
//! 6. only an accepted suspension reports one, and it always does;
//! 7. a cancelled entry goes to the cancel edge of its own resume point;
//! 8. an answer that is ready at once and a resume meet in one block, with the
//!    same registers: each is the restored copy of what was saved for it right
//!    before this request. No stack slot is read there from before, unless both
//!    ways left the same number in it.
//!
//! docs/RESUME_CHECK_V1.md says why these rules imply that a suspended
//! function continues as if it had never stopped, and what they do not cover.
use cranelift_codegen::dominator_tree::DominatorTree;
use cranelift_codegen::flowgraph::ControlFlowGraph;
use cranelift_codegen::ir::{
    Block, Function, Inst, InstructionData, Opcode, StackSlot, Value, ValueDef, condcodes::IntCC,
};
use cranelift_module::{FuncId, ModuleDeclarations};
use std::collections::{BTreeMap, BTreeSet};
#[cfg(test)]
#[path = "nominal_resume_check_test.rs"]
mod test;

/// The runtime answers a suspension request with one of these.
const PARKED: i64 = 2;
const READY: i64 = 1;

/// One call that may suspend.
#[derive(Clone, Copy, Debug)]
pub(super) struct Site {
    pub(super) pc: i64,
    pub(super) resume: Block,
    /// What the runtime answered to the request.
    pub(super) answer: Value,
    /// What the emitted code compares with `PARKED`: the answer, or what the
    /// runtime made of it when it ended the step of a receive.
    pub(super) tested: Option<Value>,
}

/// What the lowering claims about a step function. Only the shape is taken
/// from here; every property is read from the code.
#[derive(Clone)]
pub(super) struct Machine {
    pub(super) pc: Value,
    pub(super) dispatch: Block,
    pub(super) start: Block,
    pub(super) fail: Block,
    pub(super) cancelled: Option<Value>,
    pub(super) cancels: Vec<(Block, Block)>,
    pub(super) sites: Vec<Site>,
    /// The frame storage, and its bytes that have a value before the first
    /// entry: zero from the runtime, or stored by a callback that ran first.
    pub(super) storage: Option<Value>,
    pub(super) given: Vec<std::ops::Range<i64>>,
    /// Stand-ins for variables that have no value yet.
    pub(super) unset: Vec<Value>,
    /// The status that reports a suspension, if the step has one of its own.
    pub(super) suspended: Option<i64>,
    /// Calls that save and restore one numbered slot in the runtime's frame.
    pub(super) slot_calls: Option<(
        cranelift_codegen::ir::FuncRef,
        cranelift_codegen::ir::FuncRef,
    )>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Place {
    Stack(StackSlot, i64),
    Frame(i64),
    /// A slot of the runtime's own frame, by number.
    Saved(i64),
}

struct Reader<'f> {
    func: &'f Function,
    machine: &'f Machine,
    /// The blocks that end in `value == number`.
    tests: BTreeMap<(Value, i64), Vec<Block>>,
    /// The blocks that go to a block, each once.
    before: BTreeMap<Block, BTreeSet<Block>>,
}

impl<'f> Reader<'f> {
    fn new(func: &'f Function, machine: &'f Machine) -> Result<Self, String> {
        let mut reader = Reader {
            func,
            machine,
            tests: BTreeMap::new(),
            before: BTreeMap::new(),
        };
        for block in func.layout.blocks() {
            let last = reader.last(block)?;
            let test = (func.dfg.insts[last].opcode() == Opcode::Brif)
                .then(|| reader.equality(func.dfg.inst_args(last)[0]));
            if let Some(Some(test)) = test {
                reader.tests.entry(test).or_default().push(block);
            }
            for target in reader.targets(block)? {
                reader.before.entry(target).or_default().insert(block);
            }
        }
        Ok(reader)
    }
    fn real(&self, value: Value) -> Value {
        self.func.dfg.resolve_aliases(value)
    }
    fn producer(&self, value: Value) -> Option<Inst> {
        match self.func.dfg.value_def(self.real(value)) {
            ValueDef::Result(inst, 0) => Some(inst),
            _ => None,
        }
    }
    fn number(&self, value: Value) -> Option<i64> {
        match self.func.dfg.insts[self.producer(value)?] {
            InstructionData::UnaryImm {
                opcode: Opcode::Iconst,
                imm,
            } => Some(imm.bits()),
            _ => None,
        }
    }
    /// The place an address names, if it is a known object and offset.
    fn address(&self, value: Value) -> Option<Place> {
        let value = self.real(value);
        if self.machine.storage.map(|base| self.real(base)) == Some(value) {
            return Some(Place::Frame(0));
        }
        let inst = self.producer(value)?;
        match self.func.dfg.insts[inst] {
            InstructionData::StackAddr {
                stack_slot, offset, ..
            } => Some(Place::Stack(stack_slot, i64::from(offset))),
            InstructionData::Binary {
                opcode: Opcode::Iadd,
                args: [left, right],
            } => match (self.number(left), self.number(right)) {
                (_, Some(more)) => Some(shifted(self.address(left)?, more)),
                (Some(more), _) => Some(shifted(self.address(right)?, more)),
                _ => None,
            },
            _ => None,
        }
    }
    /// `value == number`, as the lowering writes it.
    fn equality(&self, condition: Value) -> Option<(Value, i64)> {
        match self.func.dfg.insts[self.producer(condition)?] {
            InstructionData::IntCompare {
                opcode: Opcode::Icmp,
                cond: IntCC::Equal,
                args: [left, right],
            } => Some((self.real(left), self.number(right)?)),
            _ => None,
        }
    }
    fn last(&self, block: Block) -> Result<Inst, String> {
        self.func
            .layout
            .last_inst(block)
            .ok_or_else(|| format!("{block} is empty"))
    }
    fn targets(&self, block: Block) -> Result<Vec<Block>, String> {
        let dfg = &self.func.dfg;
        let last = self.last(block)?;
        Ok(dfg.insts[last]
            .branch_destination(&dfg.jump_tables, &dfg.exception_tables)
            .iter()
            .map(|target| target.block(&dfg.value_lists))
            .collect())
    }
    /// One way out of a block, and the registers it passes.
    fn edge(&self, block: Block, which: usize) -> Result<(Block, Vec<Value>), String> {
        let dfg = &self.func.dfg;
        let last = self.last(block)?;
        let call = dfg.insts[last]
            .branch_destination(&dfg.jump_tables, &dfg.exception_tables)
            .get(which)
            .ok_or_else(|| format!("{block} has no way out"))?;
        let args = call
            .args(&dfg.value_lists)
            .filter_map(|arg| arg.as_value().map(|value| self.real(value)))
            .collect();
        Ok((call.block(&dfg.value_lists), args))
    }
    fn reachable(
        &self,
        from: impl IntoIterator<Item = Block>,
        stop: &BTreeSet<Block>,
    ) -> Result<BTreeSet<Block>, String> {
        let mut seen = BTreeSet::new();
        let mut next: Vec<_> = from.into_iter().collect();
        while let Some(block) = next.pop() {
            if !stop.contains(&block) && seen.insert(block) {
                next.extend(self.targets(block)?);
            }
        }
        Ok(seen)
    }
}
fn shifted(place: Place, more: i64) -> Place {
    match place {
        Place::Stack(slot, at) => Place::Stack(slot, at + more),
        Place::Frame(at) => Place::Frame(at + more),
        saved => saved,
    }
}
fn same_object(left: Place, right: Place) -> bool {
    match (left, right) {
        (Place::Stack(a, _), Place::Stack(b, _)) => a == b,
        (Place::Frame(_), Place::Frame(_)) => true,
        _ => false,
    }
}

/// What one instruction does to the places this check follows.
enum Step {
    Reads(Place, i64),
    /// The place, its bytes and the value.
    Writes(Place, i64, Option<Value>),
    /// A call that got an address may write everything behind it.
    Lends(Place),
}

impl Reader<'_> {
    fn steps(&self, inst: Inst) -> Vec<Step> {
        let dfg = &self.func.dfg;
        match dfg.insts[inst] {
            InstructionData::Load { arg, offset, .. } => self
                .address(arg)
                .map(|place| {
                    let bytes = i64::from(dfg.value_type(dfg.inst_results(inst)[0]).bytes());
                    Step::Reads(shifted(place, i64::from(offset)), bytes)
                })
                .into_iter()
                .collect(),
            InstructionData::Store { args, offset, .. } => self
                .address(args[1])
                .map(|place| {
                    let bytes = i64::from(dfg.value_type(args[0]).bytes());
                    Step::Writes(shifted(place, i64::from(offset)), bytes, Some(args[0]))
                })
                .into_iter()
                .collect(),
            InstructionData::Call { func_ref, .. } => {
                let args = dfg.inst_args(inst);
                let mut steps = Vec::new();
                let index = args.first().and_then(|index| self.number(*index));
                if let (Some((save, restore)), Some(index)) = (self.machine.slot_calls, index) {
                    if func_ref == save {
                        steps.push(Step::Writes(Place::Saved(index), 8, args.get(1).copied()));
                    } else if func_ref == restore {
                        steps.push(Step::Reads(Place::Saved(index), 8));
                    }
                }
                steps.extend(
                    args.iter()
                        .filter_map(|arg| self.address(*arg))
                        .map(Step::Lends),
                );
                steps
            }
            _ => dfg
                .inst_args(inst)
                .iter()
                .filter(|_| dfg.insts[inst].opcode().is_call())
                .filter_map(|arg| self.address(*arg))
                .map(Step::Lends)
                .collect(),
        }
    }
}

/// Refuses a step function whose suspensions are not safe.
pub(super) fn check(
    declarations: &ModuleDeclarations,
    step: FuncId,
    func: &Function,
    machine: &Machine,
) -> Result<(), String> {
    #[cfg(test)]
    test::emitted(declarations, func, machine);
    inspect(func, machine).map_err(|reason| {
        let name = declarations.get_function_decl(step).linkage_name(step);
        format!("E_RESUME_CHECK: {name}: {reason}")
    })
}

fn inspect(func: &Function, machine: &Machine) -> Result<(), String> {
    let reader = Reader::new(func, machine)?;
    registers(func)?;
    let parks = suspensions(&reader)?;
    let chain = dispatcher(&reader)?;
    returns_after_parking(&reader, &parks)?;
    unset_variables(&reader)?;
    let meets = same_continuation(&reader)?;
    definite_places(&reader, &parks, &chain, &meets)
}

/// Rule 2 for registers: whatever uses one runs behind its definition in the
/// same entry, by every way through the dispatcher.
fn registers(func: &Function) -> Result<(), String> {
    let flow = ControlFlowGraph::with_function(func);
    let tree = DominatorTree::with_function(func, &flow);
    for block in func.layout.blocks().filter(|at| tree.is_reachable(*at)) {
        for inst in func.layout.block_insts(block) {
            for value in func.dfg.inst_values(inst) {
                let defined = match func.dfg.value_def(func.dfg.resolve_aliases(value)) {
                    ValueDef::Result(from, _) => {
                        from != inst && tree.dominates(from, inst, &func.layout)
                    }
                    ValueDef::Param(from, _) => tree.block_dominates(from, block),
                    ValueDef::Union(..) => false,
                };
                if !defined {
                    return Err(format!(
                        "{inst} in {block} uses {value} of an earlier entry"
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Finds the block each site enters once the runtime accepted it.
fn suspensions(reader: &Reader<'_>) -> Result<BTreeMap<i64, Block>, String> {
    let dfg = &reader.func.dfg;
    let mut pcs = BTreeSet::new();
    let mut parks = BTreeMap::new();
    for site in &reader.machine.sites {
        let Site { pc, answer, .. } = *site;
        if pc <= 0 || !pcs.insert(pc) {
            return Err(format!("resume number {pc} is not unique"));
        }
        // Widening the answer, or ending the step with it, is allowed between.
        let request = reader
            .producer(answer)
            .filter(|inst| dfg.insts[*inst].opcode().is_call())
            .ok_or_else(|| format!("resume {pc} has no request"))?;
        // Another argument may be the same number by chance.
        let last = dfg.inst_args(request).last();
        if last.and_then(|last| reader.number(*last)) != Some(pc) {
            return Err(format!("the request of resume {pc} names another number"));
        }
        let Some(tested) = site.tested else {
            // A timer of a receive always suspends: there is no answer to
            // test but success, and the code after it only runs on resume.
            parks.insert(pc, accepted(reader, answer)?);
            continue;
        };
        let tested = reader.real(tested);
        if !derived(reader, tested, answer) {
            return Err(format!("resume {pc} tests an unrelated status"));
        }
        let tests = tested_for(reader, pc, tested, PARKED)?;
        parks.insert(pc, reader.targets(tests)?[0]);
    }
    Ok(parks)
}
/// The one block that compares the answer with `status`.
fn tested_for(reader: &Reader<'_>, pc: i64, tested: Value, status: i64) -> Result<Block, String> {
    match reader.tests.get(&(tested, status)).map(Vec::as_slice) {
        Some([block]) => Ok(*block),
        None => Err(format!("resume {pc} never tests for {status}")),
        Some(_) => Err(format!("resume {pc} tests for {status} twice")),
    }
}
fn derived(reader: &Reader<'_>, value: Value, answer: Value) -> bool {
    let answer = reader.real(answer);
    let mut value = reader.real(value);
    for _ in 0..3 {
        if value == answer {
            return true;
        }
        let Some(inst) = reader.producer(value) else {
            return false;
        };
        let Some(first) = reader.func.dfg.inst_args(inst).first() else {
            return false;
        };
        value = reader.real(*first);
    }
    value == answer
}
/// The block behind the check that an unconditional request succeeded.
fn accepted(reader: &Reader<'_>, answer: Value) -> Result<Block, String> {
    let dfg = &reader.func.dfg;
    let request = reader.producer(answer).ok_or("no request")?;
    let block = reader.func.layout.inst_block(request).ok_or("no request")?;
    let last = reader.last(block)?;
    if dfg.insts[last].opcode() == Opcode::Brif
        && reader.equality(dfg.inst_args(last)[0]) == Some((reader.real(answer), 1))
    {
        return Ok(reader.targets(block)?[0]);
    }
    Err("a suspension request is not checked".into())
}

/// Rules 1 and 7. Returns the blocks that only select where to continue.
fn dispatcher(reader: &Reader<'_>) -> Result<BTreeSet<Block>, String> {
    let machine = reader.machine;
    let mut chain = BTreeSet::new();
    let ways = select(reader, false, &mut chain)?;
    let sites = machine.sites.iter().map(|site| (site.pc, site.resume));
    let mut expected: BTreeMap<i64, Block> = sites.collect();
    expected.insert(0, machine.start);
    agree(&ways, &expected)?;
    if machine.cancelled.is_some() {
        let cancels: BTreeMap<Block, Block> = machine.cancels.iter().copied().collect();
        let mut expected = BTreeMap::new();
        for site in &machine.sites {
            let target = cancels.get(&site.resume);
            let target = target.ok_or_else(|| format!("resume {} has no cancel edge", site.pc))?;
            expected.insert(site.pc, *target);
        }
        agree(&select(reader, true, &mut chain)?, &expected)?;
    }
    for block in &chain {
        for inst in reader.func.layout.block_insts(*block) {
            let opcode = reader.func.dfg.insts[inst].opcode();
            if opcode.can_store() || opcode.can_load() || opcode.is_call() {
                return Err(format!("the dispatcher does more than select in {block}"));
            }
        }
    }
    Ok(chain)
}
fn agree(ways: &BTreeMap<i64, Block>, expected: &BTreeMap<i64, Block>) -> Result<(), String> {
    for pc in ways.keys().chain(expected.keys()) {
        let (found, wanted) = (ways.get(pc), expected.get(pc));
        if found != wanted {
            return Err(format!("number {pc} enters {found:?}, not {wanted:?}"));
        }
    }
    Ok(())
}
/// Reads which block each number enters. Every other number must fail.
fn select(
    reader: &Reader<'_>,
    cancelled: bool,
    chain: &mut BTreeSet<Block>,
) -> Result<BTreeMap<i64, Block>, String> {
    let machine = reader.machine;
    let dfg = &reader.func.dfg;
    let decides = machine.cancelled.map(|value| reader.real(value));
    let mut ways = BTreeMap::new();
    let mut block = machine.dispatch;
    for _ in 0..=dfg.num_blocks() {
        if block == machine.fail {
            return Ok(ways);
        }
        chain.insert(block);
        let last = reader.last(block)?;
        let targets = reader.targets(block)?;
        block = match dfg.insts[last].opcode() {
            Opcode::Jump => targets[0],
            Opcode::Brif => {
                let condition = reader.real(dfg.inst_args(last)[0]);
                if decides == Some(condition) {
                    targets[usize::from(!cancelled)]
                } else {
                    match reader.equality(condition) {
                        Some((value, number)) if value == reader.real(machine.pc) => {
                            ways.entry(number).or_insert(targets[0]);
                            targets[1]
                        }
                        _ => return Err(format!("the dispatcher tests something else in {block}")),
                    }
                }
            }
            _ => return Err(format!("the dispatcher ends in {block}")),
        };
    }
    Err("the dispatcher loops".into())
}

/// Rules 5 and 6.
fn returns_after_parking(reader: &Reader<'_>, parks: &BTreeMap<i64, Block>) -> Result<(), String> {
    let dfg = &reader.func.dfg;
    // Whoever fails after parking gives the frame up; nobody resumes it.
    let failed = BTreeSet::from([reader.machine.fail]);
    let returned = |block| -> Result<Option<Option<i64>>, String> {
        let last = reader.last(block)?;
        Ok((dfg.insts[last].opcode() == Opcode::Return)
            .then(|| dfg.inst_args(last).first().and_then(|v| reader.number(*v))))
    };
    for (pc, park) in parks {
        for block in reader.reachable([*park], &failed)? {
            for inst in reader.func.layout.block_insts(block) {
                let address = match dfg.insts[inst] {
                    InstructionData::Load { arg, .. } => Some(arg),
                    InstructionData::Store { args, .. } => Some(args[1]),
                    _ => None,
                };
                if address.is_some_and(|address| reader.address(address).is_none()) {
                    return Err(format!(
                        "suspension {pc} uses unknown memory after it parked"
                    ));
                }
                for step in reader.steps(inst) {
                    let (Step::Reads(place, _) | Step::Writes(place, ..) | Step::Lends(place)) =
                        step;
                    if !matches!(place, Place::Stack(..)) {
                        return Err(format!("suspension {pc} touches the frame after it parked"));
                    }
                }
            }
            let suspended = reader.machine.suspended;
            let other = returned(block)?
                .filter(|status| suspended.is_some_and(|number| *status != Some(number)));
            if let Some(status) = other {
                return Err(format!("suspension {pc} reports {status:?}"));
            }
        }
    }
    if let Some(suspended) = reader.machine.suspended {
        let entry = reader.func.layout.entry_block().ok_or("no entry block")?;
        let stop = parks.values().copied().collect();
        for block in reader.reachable([entry], &stop)? {
            if returned(block)? == Some(Some(suspended)) {
                return Err(format!("{block} reports a suspension that nobody accepted"));
            }
        }
    }
    Ok(())
}

/// Rule 4: a stand-in may flow through joins, but nothing may compute with it.
fn unset_variables(reader: &Reader<'_>) -> Result<(), String> {
    let dfg = &reader.func.dfg;
    let mut tainted: BTreeSet<Value> = reader
        .machine
        .unset
        .iter()
        .map(|value| reader.real(*value))
        .collect();
    if tainted.is_empty() {
        return Ok(());
    }
    let mut flows: BTreeMap<Value, Vec<Value>> = BTreeMap::new();
    for block in reader.func.layout.blocks() {
        let last = reader.last(block)?;
        for call in dfg.insts[last].branch_destination(&dfg.jump_tables, &dfg.exception_tables) {
            let params = dfg.block_params(call.block(&dfg.value_lists));
            for (param, arg) in params.iter().zip(call.args(&dfg.value_lists)) {
                if let Some(arg) = arg.as_value() {
                    flows.entry(reader.real(arg)).or_default().push(*param);
                }
            }
        }
    }
    let mut next: Vec<Value> = tainted.iter().copied().collect();
    while let Some(from) = next.pop() {
        for to in flows.get(&from).into_iter().flatten() {
            if tainted.insert(*to) {
                next.push(*to);
            }
        }
    }
    for block in reader.func.layout.blocks() {
        for inst in reader.func.layout.block_insts(block) {
            if let Some(value) = dfg
                .inst_args(inst)
                .iter()
                .find(|value| tainted.contains(&reader.real(**value)))
            {
                return Err(format!(
                    "{inst} in {block} uses {value}, which was not saved or never set"
                ));
            }
        }
    }
    Ok(())
}

/// Rule 8. Returns the blocks where both ways to continue meet.
fn same_continuation(reader: &Reader<'_>) -> Result<BTreeSet<Block>, String> {
    let dfg = &reader.func.dfg;
    let mut meets = BTreeSet::new();
    let answers: BTreeSet<Value> = (reader.machine.sites.iter())
        .map(|site| reader.real(site.answer))
        .collect();
    for site in &reader.machine.sites {
        let Site { pc, resume, .. } = *site;
        let saved = saved_before(reader, *site, &answers)?;
        let Some(tested) = site.tested else {
            // There is no other way to continue, but what comes back must
            // still be what was saved for this request.
            restored(reader, pc, resume, None, &saved)?;
            meets.insert(resume);
            continue;
        };
        let at = tested_for(reader, pc, reader.real(tested), READY)?;
        let (meet, ready) = reader.edge(at, 0)?;
        meets.insert(meet);
        let resumed = restored(reader, pc, resume, Some(meet), &saved)?;
        if ready.len() != resumed.len() {
            return Err(format!("resume {pc} passes other registers to {meet}"));
        }
        for (ready, resumed) in ready.iter().zip(&resumed) {
            let same = match resumed {
                Restored::From(place) => saved.get(place) == Some(ready),
                Restored::Value(value) => {
                    value == ready
                        || dfg.value_type(*value) == dfg.value_type(*ready)
                            && reader.number(*value).is_some()
                            && reader.number(*value) == reader.number(*ready)
                }
            };
            if !same {
                return Err(format!(
                    "resume {pc} continues with {resumed:?} where a ready answer has {ready}"
                ));
            }
        }
    }
    Ok(meets)
}
/// What the frame holds when the request is made: the stores in the code that
/// always runs directly before it.
fn saved_before(
    reader: &Reader<'_>,
    site: Site,
    answers: &BTreeSet<Value>,
) -> Result<BTreeMap<Place, Value>, String> {
    let dfg = &reader.func.dfg;
    let mut saved = BTreeMap::new();
    let request = reader.producer(site.answer).ok_or("no request")?;
    let mut block = reader.func.layout.inst_block(request).ok_or("no request")?;
    let mut end = reader.func.layout.prev_inst(request);
    loop {
        while let Some(inst) = end {
            if dfg.inst_results(inst).iter().any(|v| answers.contains(v)) {
                return Ok(saved);
            }
            for step in reader.steps(inst) {
                match step {
                    Step::Writes(place @ (Place::Frame(_) | Place::Saved(_)), 8, Some(value)) => {
                        saved.entry(place).or_insert(reader.real(value));
                    }
                    Step::Writes(Place::Frame(_), ..) | Step::Lends(Place::Frame(_)) => {
                        return Ok(saved);
                    }
                    _ => {}
                }
            }
            end = reader.func.layout.prev_inst(inst);
        }
        let Some(from) = reader.before.get(&block).filter(|from| from.len() == 1) else {
            return Ok(saved);
        };
        block = *from.first().ok_or("no block")?;
        end = reader.func.layout.last_inst(block);
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Restored {
    From(Place),
    Value(Value),
}
/// Follows the code of a resume point, which may only restore, to the block
/// where a ready answer continues. Returns the registers it passes there.
fn restored(
    reader: &Reader<'_>,
    pc: i64,
    resume: Block,
    meet: Option<Block>,
    saved: &BTreeMap<Place, Value>,
) -> Result<Vec<Restored>, String> {
    let dfg = &reader.func.dfg;
    // Where a stack slot and a register got their content from.
    let mut slots: BTreeMap<Place, Place> = BTreeMap::new();
    let mut values: BTreeMap<Value, Place> = BTreeMap::new();
    let mut succeeded = None;
    let mut block = resume;
    let mut passed = Vec::new();
    for _ in 0..=dfg.num_blocks() {
        if Some(block) == meet {
            return Ok(passed
                .iter()
                .map(|value| match values.get(value) {
                    Some(place) => Restored::From(*place),
                    None => Restored::Value(*value),
                })
                .collect());
        }
        for inst in reader.func.layout.block_insts(block) {
            if let InstructionData::Call { func_ref, .. } = dfg.insts[inst] {
                let args = dfg.inst_args(inst);
                if (reader.machine.slot_calls).is_none_or(|(_, restore)| func_ref != restore) {
                    // Behind a timer there is only one way: its code is free.
                    return if meet.is_none() {
                        Ok(Vec::new())
                    } else {
                        Err(format!("resume {pc} does more than restore in {block}"))
                    };
                }
                let slot = Place::Saved(reader.number(args[0]).ok_or("a restore of no slot")?);
                if !saved.contains_key(&slot) {
                    return Err(format!("resume {pc} restores {slot:?}, not saved for it"));
                }
                let place = reader.address(args[1]).ok_or("a restore to no place")?;
                slots.insert(place, slot);
                succeeded = dfg.inst_results(inst).first().copied();
                continue;
            }
            for step in reader.steps(inst) {
                match step {
                    Step::Reads(place, 8) => {
                        let from = match place {
                            Place::Stack(..) => slots.get(&place).copied(),
                            frame => Some(frame),
                        };
                        if let Some(from) = from {
                            values.insert(dfg.inst_results(inst)[0], from);
                        }
                    }
                    Step::Writes(place, _, value) if meet.is_some() => {
                        // A variable in the frame is restored onto itself.
                        let same = value.and_then(|value| values.get(&reader.real(value)));
                        if same != Some(&place) {
                            return Err(format!("resume {pc} changes {place:?} in {block}"));
                        }
                    }
                    _ => {}
                }
            }
        }
        let last = reader.last(block)?;
        match dfg.insts[last].opcode() {
            Opcode::Jump => {}
            // The only question here is whether the last restore worked.
            Opcode::Brif
                if succeeded.is_some_and(|status| {
                    reader.equality(dfg.inst_args(last)[0]) == Some((status, 1))
                }) => {}
            _ if meet.is_none() => break,
            _ => return Err(format!("resume {pc} decides something in {block}")),
        }
        (block, passed) = reader.edge(block, 0)?;
    }
    if meet.is_none() {
        return Ok(Vec::new());
    }
    Err(format!(
        "resume {pc} never arrives where a ready answer continues"
    ))
}

/// Rules 2 and 3: looks back from every read for a way from the entry of the
/// step that never wrote the place. `registers` is the other half of rule 2.
fn definite_places(
    reader: &Reader<'_>,
    parks: &BTreeMap<i64, Block>,
    chain: &BTreeSet<Block>,
    meets: &BTreeSet<Block>,
) -> Result<(), String> {
    let machine = reader.machine;
    let mut history = History {
        reader,
        chain,
        meets,
        parked: BTreeMap::new(),
        writes: BTreeMap::new(),
        unclear: BTreeMap::new(),
        entry: reader.func.layout.entry_block().ok_or("no entry block")?,
    };
    for site in &machine.sites {
        history.parked.insert(site.resume, parks[&site.pc]);
    }
    for (resume, cancel) in &machine.cancels {
        if let Some(park) = history.parked.get(resume).copied() {
            history.parked.insert(*cancel, park);
        }
    }
    // The reads that a block does not answer by itself.
    let mut open: BTreeMap<Place, Vec<(Block, Inst)>> = BTreeMap::new();
    for block in reader.func.layout.blocks() {
        let mut writes: Vec<Written> = Vec::new();
        for inst in reader.func.layout.block_insts(block) {
            if matches!(reader.func.dfg.insts[inst], InstructionData::Store { args, .. }
                if reader.address(args[1]).is_none())
            {
                history.unclear.insert(block, i64::MIN);
            }
            for step in reader.steps(inst) {
                match step {
                    Step::Reads(place, bytes) => {
                        for word in words(place, bytes) {
                            if !writes.iter().any(|written| written.covers(word)) {
                                open.entry(word).or_default().push((block, inst));
                            }
                        }
                    }
                    Step::Writes(place, bytes, value) => {
                        let number = value.and_then(|value| reader.number(value));
                        // Each word holds its own half of the number.
                        writes.extend(words(place, bytes).enumerate().map(|(half, word)| {
                            let number = number.map(|all| all >> (32 * half) << 32);
                            Written::Word(word, number)
                        }));
                    }
                    // A call fills the stack slot it gets. What it does to the
                    // frame is its own business, so that proves nothing.
                    Step::Lends(place @ Place::Stack(..)) => writes.push(Written::Object(place)),
                    // It may change what it got, and what is behind that.
                    Step::Lends(Place::Frame(at)) => {
                        let from = history.unclear.entry(block).or_insert(at);
                        *from = at.min(*from);
                    }
                    Step::Lends(_) => {}
                }
            }
        }
        if !writes.is_empty() {
            history.writes.insert(block, writes);
        }
    }
    let mut needed = None;
    for (place, reads) in open {
        let mut written = BTreeSet::new();
        for (block, inst) in reads {
            if history.always_written(place, block, &mut written)? {
                continue;
            }
            let needed = needed.get_or_insert_with(|| used(reader));
            if needed.contains(&reader.func.dfg.inst_results(inst)[0]) {
                return Err(format!(
                    "{inst} in {block} reads {place:?}, which may be unwritten"
                ));
            }
        }
    }
    Ok(())
}
/// Registers that something computes with. Recursion copies whole frames, with
/// slots that have no value yet; to store or to ignore such a word is not a use.
fn used(reader: &Reader<'_>) -> BTreeSet<Value> {
    let func = reader.func;
    let mut used = BTreeSet::new();
    for block in func.layout.blocks() {
        for inst in func.layout.block_insts(block) {
            let store = matches!(func.dfg.insts[inst], InstructionData::Store { .. });
            let values = func.dfg.inst_values(inst).skip(usize::from(store));
            used.extend(values.map(|value| reader.real(value)));
        }
    }
    used
}
enum Written {
    /// A word, and its part of the number it got if that is known.
    Word(Place, Option<i64>),
    /// Everything behind an address that a call got.
    Object(Place),
}
impl Written {
    fn covers(&self, place: Place) -> bool {
        match self {
            Written::Word(word, _) => *word == place,
            Written::Object(object) => same_object(*object, place),
        }
    }
}
/// A frame word that holds this number, in the form of [`Written::Word`].
type Holds = (Place, i64);
fn low_half(number: i64) -> i64 {
    number << 32
}
struct History<'r, 'f> {
    reader: &'r Reader<'f>,
    chain: &'r BTreeSet<Block>,
    meets: &'r BTreeSet<Block>,
    /// Where the frame comes from when the dispatcher enters a block.
    parked: BTreeMap<Block, Block>,
    writes: BTreeMap<Block, Vec<Written>>,
    /// Blocks that may change any frame word from this offset on, unseen.
    unclear: BTreeMap<Block, i64>,
    entry: Block,
}
impl History<'_, '_> {
    fn leaves(&self, place: Place, block: Block) -> bool {
        matches!(place, Place::Frame(at)
            if self.unclear.get(&block).is_none_or(|from| at < *from))
    }
    /// What the way from `from` to `to` says about a frame word: the word was
    /// loaded in `from`, which does not change it, and compared.
    fn tested(&self, from: Block, to: Block) -> Option<Holds> {
        let reader = self.reader;
        let dfg = &reader.func.dfg;
        let last = reader.last(from).ok()?;
        if dfg.insts[last].opcode() != Opcode::Brif {
            return None;
        }
        let targets = reader.targets(from).ok()?;
        if targets[0] != to || targets[1] == to {
            return None;
        }
        let (value, number) = reader.equality(dfg.inst_args(last)[0])?;
        let load = reader.producer(value)?;
        if reader.func.layout.inst_block(load) != Some(from) || dfg.value_type(value).bytes() < 4 {
            return None;
        }
        let Some(Step::Reads(place @ Place::Frame(_), _)) = reader.steps(load).pop() else {
            return None;
        };
        (self.leaves(place, from) && self.last_write(place, from).is_none())
            .then_some((place, low_half(number)))
    }
    /// Goes back from `to` through `from`, where a word holds a number behind
    /// it. `Err` if `from` left another number there: nothing takes this way.
    fn back(&self, from: Block, to: Block, holds: Option<Holds>) -> Result<Option<Holds>, ()> {
        let Some((place, number)) = holds else {
            return Ok(self.tested(from, to));
        };
        if !self.leaves(place, from) {
            return Ok(None);
        }
        match self.last_write(place, from) {
            Some(Written::Word(_, Some(other))) if *other != number => Err(()),
            Some(_) => Ok(None),
            None => Ok(holds),
        }
    }
    fn last_write(&self, place: Place, block: Block) -> Option<&Written> {
        let writes = self.writes.get(&block)?;
        writes.iter().rev().find(|written| written.covers(place))
    }
    /// The blocks that run directly before `block`, for one place. The frame
    /// reaches a resume point from where it parked, not from the dispatcher.
    /// None: it also arrives here from outside the step, without a value.
    fn before(&self, place: Place, block: Block) -> Option<Vec<Block>> {
        let frame = !matches!(place, Place::Stack(..));
        let given = matches!(place, Place::Frame(at)
            if self.reader.machine.given.iter().any(|range| range.contains(&at)));
        if block == self.entry {
            return given.then(Vec::new);
        }
        let mut before = Vec::new();
        for from in self.reader.before.get(&block).into_iter().flatten() {
            let entered = self.chain.contains(from) && !self.chain.contains(&block);
            if !(frame && entered) {
                before.push(*from);
            } else if let Some(park) = self.parked.get(&block) {
                before.push(*park);
            } else if !given {
                return None;
            }
        }
        Some(before)
    }
    /// Whether every way to the start of `block` wrote the place. `written`
    /// collects the blocks for which that is known.
    fn always_written(
        &self,
        place: Place,
        block: Block,
        written: &mut BTreeSet<Block>,
    ) -> Result<bool, String> {
        let mut seen = BTreeSet::new();
        let mut next = vec![(block, None)];
        while let Some((block, holds)) = next.pop() {
            if written.contains(&block)
                || seen.contains(&(block, None))
                || !seen.insert((block, holds))
            {
                continue;
            }
            let Some(before) = self.before(place, block) else {
                return Ok(false);
            };
            // Where the two ways of a site meet, a stack slot counts only if
            // both left the same number in it.
            if self.meets.contains(&block) && matches!(place, Place::Stack(..)) {
                let Some(same) = self.same_number(place, &before) else {
                    return Ok(false);
                };
                // Whatever is behind it has the same number everywhere.
                seen.extend(same.into_iter().map(|block| (block, None)));
                continue;
            }
            // A park block writes nothing itself: what counts is before it.
            for from in before {
                if self.last_write(place, from).is_some() {
                    continue;
                }
                if let Ok(holds) = self.back(from, block, holds) {
                    next.push((from, holds));
                }
            }
        }
        // What was found out behind a test holds only there.
        let always = seen.into_iter().filter(|(_, holds)| holds.is_none());
        written.extend(always.map(|(block, _)| block));
        Ok(true)
    }
    /// The blocks that pass the one number on, if there is only one.
    fn same_number(&self, place: Place, from: &[Block]) -> Option<BTreeSet<Block>> {
        let mut seen = BTreeSet::new();
        let mut next = from.to_vec();
        let mut known = None;
        while let Some(block) = next.pop() {
            if seen.contains(&block) {
                continue;
            }
            match self.last_write(place, block) {
                Some(Written::Word(_, Some(number))) => {
                    if known.replace(*number).is_some_and(|other| other != *number) {
                        return None;
                    }
                }
                Some(_) => return None,
                None => {
                    next.extend(self.before(place, block)?);
                    seen.insert(block);
                }
            }
        }
        Some(seen)
    }
}
/// Places are followed in units of four bytes, the smallest slot in use.
fn words(place: Place, bytes: i64) -> impl Iterator<Item = Place> {
    let units = if matches!(place, Place::Saved(_)) {
        1
    } else {
        (bytes + 3) / 4
    };
    (0..units).map(move |unit| shifted(place, unit * 4))
}
