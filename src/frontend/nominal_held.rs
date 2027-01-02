//! Where each `Future` in the checked program comes from.
//!
//! A task belongs to a scope, and its `await` is not that of a server's
//! response. Both have the type `Future<T>`, so this pass follows the values and
//! chooses the operation. It also gives a call of a `susp fnc` value its target.
use super::*;

/// The code inside `value`, which runs first, and its direct operands.
pub(super) fn parts(value: &mut Value) -> (Option<&mut Vec<Instruction>>, Vec<&mut Value>) {
    let operands: Vec<&mut Value> = match value {
        Value::Int(_) | Value::Text(_) | Value::Local(_) | Value::Viewed(_) | Value::Process(_) => {
            vec![]
        }
        Value::Block(code, a) | Value::StateGuard(code, a) | Value::ActorInline(code, a) => {
            return (Some(code), vec![&mut **a]);
        }
        Value::Unary(_, a)
        | Value::Field(_, _, a)
        | Value::TextField(_, _, a)
        | Value::TextLength(a)
        | Value::TextCodepoints(a)
        | Value::TextFromCodepoints(_, a)
        | Value::ArraySize(a)
        | Value::ArrayView(a)
        | Value::ArrayPop(_, a)
        | Value::SumTest(_, _, a)
        | Value::SumUnwrap(_, _, a)
        | Value::InterfaceCast(a)
        | Value::Print(_, _, _, a)
        | Value::ToText(_, a)
        | Value::ChannelNew(_, a)
        | Value::Await(_, a)
        | Value::TrapAwait(_, a)
        | Value::TrapCall(_, _, a)
        | Value::TrapFlat(_, a) => vec![&mut **a],
        Value::Binary(_, a, b)
        | Value::StartsWith(a, b)
        | Value::TextContains(a, b)
        | Value::TextSplit(a, b)
        | Value::ProductIndex(_, _, a, b)
        | Value::ArrayGet(a, b)
        | Value::ArrayGetCopy(_, a, b)
        | Value::ArrayAdd(a, b, _)
        | Value::FlatArrayAdd(_, a, b)
        | Value::Row(a, b) => vec![&mut **a, &mut **b],
        Value::Choose(a, b, c)
        | Value::Replace(a, b, c)
        | Value::ArraySet(a, b, c, _)
        | Value::FlatArraySet(_, a, b, c)
        | Value::HttpServe(_, a, b, c) => vec![&mut **a, &mut **b, &mut **c],
        Value::New(_, _, all)
        | Value::ArrayNew(all)
        | Value::Product(_, all)
        | Value::Http(_, all)
        | Value::Cli(_, all)
        | Value::SuspCall(_, all)
        | Value::Call(_, all)
        | Value::CallOrdered(_, all, _)
        | Value::TaskSpawn(_, _, _, _, all)
        | Value::TaskSpawnV2(_, _, _, _, _, all)
        | Value::TaskSpawnV3(_, _, _, _, _, _, all) => all.iter_mut().collect(),
        Value::InterfaceCall(_, receiver, all) => {
            std::iter::once(&mut **receiver).chain(all).collect()
        }
        Value::HeldAwait(from, _, calls) => std::iter::once(&mut **from)
            .chain(calls.iter_mut().flat_map(|(_, _, all)| all))
            .collect(),
        Value::Sum(_, _, payload) => payload.iter_mut().map(|a| &mut **a).collect(),
        Value::CliStaticSelect(_, _, all, arms) => all
            .iter_mut()
            .chain(arms.iter_mut().map(|(_, arm)| arm))
            .collect(),
        Value::CliMixedSelect(all, arms, _, _) => all
            .iter_mut()
            .map(|(_, endpoint)| endpoint)
            .chain(arms.iter_mut().map(|(_, arm)| arm))
            .collect(),
        Value::StreamSink(source, stages, _, _, _, _, _) => std::iter::once(&mut **source)
            .chain(stages.iter_mut().map(|stage| &mut stage.expression))
            .collect(),
        Value::PipeOpen(source, actors, _, _) => {
            std::iter::once(&mut **source).chain(actors).collect()
        }
    };
    (None, operands)
}
#[derive(Clone, Copy)]
pub(super) enum Place {
    Local(usize),
    /// The elements of the value go to the local, one after another.
    Elements(usize),
    Result,
    /// A field of a record that exists already.
    Field,
    Elsewhere,
}
pub(super) type Visit<'a> = dyn FnMut(Place, &mut Value) -> Result<(), String> + 'a;
/// Visits every value after its operands, with the place it goes to.
pub(super) fn walk(code: &mut [Instruction], visit: &mut Visit) -> Result<(), String> {
    for instruction in code {
        match instruction {
            Instruction::Let(local, value) | Instruction::Set(local, value) => {
                walk_value(Place::Local(*local), value, visit)?;
            }
            Instruction::Eval(value)
            | Instruction::DropArray(value)
            | Instruction::Panic(value)
            | Instruction::Throw(value)
            | Instruction::Raise(value) => walk_value(Place::Elsewhere, value, visit)?,
            Instruction::Return(Some(value)) => walk_value(Place::Result, value, visit)?,
            Instruction::SetField(_, _, _, receiver, value, _) => {
                walk_value(Place::Elsewhere, receiver, visit)?;
                walk_value(Place::Field, value, visit)?;
            }
            Instruction::For(init, condition, step, body, _) => {
                walk(init, visit)?;
                walk_value(Place::Elsewhere, condition, visit)?;
                walk(step, visit)?;
                walk(body, visit)?;
            }
            Instruction::ForEach(_, _, element, array, body) => {
                walk_value(Place::Elements(*element), array, visit)?;
                walk(body, visit)?;
            }
            Instruction::Loop(body, _) => walk(body, visit)?,
            Instruction::Try(body, _, catch) => {
                walk(body, visit)?;
                walk(catch, visit)?;
            }
            Instruction::Protect(body, _, _, cleanup, _) => {
                walk(body, visit)?;
                walk(cleanup, visit)?;
            }
            Instruction::If(condition, yes, no) => {
                walk_value(Place::Elsewhere, condition, visit)?;
                walk(yes, visit)?;
                walk(no, visit)?;
            }
            Instruction::Break
            | Instruction::Continue
            | Instruction::Cover(_)
            | Instruction::Return(None) => {}
        }
    }
    Ok(())
}
fn walk_value(place: Place, value: &mut Value, visit: &mut Visit) -> Result<(), String> {
    let (code, operands) = parts(value);
    if let Some(code) = code {
        walk(code, visit)?;
    }
    for operand in operands {
        walk_value(Place::Elsewhere, operand, visit)?;
    }
    visit(place, value)
}

/// Reads what a function value keeps in `field` of its record.
pub(super) fn record_field(record: usize, field: usize, ty: Ty) -> Value {
    let receiver = Box::new(Value::Local(RECEIVER));
    match ty {
        Ty::Text => Value::TextField(record, field, receiver),
        _ => Value::Field(record, field, receiver),
    }
}
/// The values that are directly in `instruction`, and the code inside it.
pub(super) fn contents(
    instruction: &mut Instruction,
) -> (Vec<&mut Value>, Vec<&mut Vec<Instruction>>) {
    match instruction {
        Instruction::Let(_, value)
        | Instruction::Set(_, value)
        | Instruction::Eval(value)
        | Instruction::DropArray(value)
        | Instruction::Panic(value)
        | Instruction::Throw(value)
        | Instruction::Raise(value)
        | Instruction::Return(Some(value)) => (vec![value], vec![]),
        Instruction::SetField(_, _, _, receiver, value, _) => (vec![receiver, value], vec![]),
        Instruction::For(init, condition, step, body, _) => {
            (vec![condition], vec![init, step, body])
        }
        Instruction::ForEach(_, _, _, array, body) => (vec![array], vec![body]),
        Instruction::Loop(body, _) => (vec![], vec![body]),
        Instruction::Try(body, _, other) | Instruction::Protect(body, _, _, other, _) => {
            (vec![], vec![body, other])
        }
        Instruction::If(condition, yes, no) => (vec![condition], vec![yes, no]),
        Instruction::Break
        | Instruction::Continue
        | Instruction::Cover(_)
        | Instruction::Return(None) => (vec![], vec![]),
    }
}
/// Makes `code`, the body of a function value, read and set some of its locals in
/// the record instead: those for which `place` gives the record, field and type.
/// Each use goes there, so a call that starts during another one sees its changes.
pub(super) fn keep_in_record(
    code: &mut [Instruction],
    place: &dyn Fn(usize) -> Option<(usize, usize, Ty)>,
) {
    for instruction in code {
        let (values, blocks) = contents(instruction);
        for value in values {
            keep_value_in_record(value, place);
        }
        for block in blocks {
            keep_in_record(block, place);
        }
        if let Instruction::Set(local, value) = instruction
            && let Some((record, field, ty)) = place(*local)
        {
            let value = std::mem::replace(value, Value::Int(0));
            let receiver = Value::Local(RECEIVER);
            *instruction = Instruction::SetField(record, field, ty, receiver, value, false);
        }
    }
}
fn keep_value_in_record(value: &mut Value, place: &dyn Fn(usize) -> Option<(usize, usize, Ty)>) {
    if let Value::Local(local) = value
        && let Some((record, field, ty)) = place(*local)
    {
        *value = record_field(record, field, ty);
        return;
    }
    let (code, operands) = parts(value);
    if let Some(code) = code {
        keep_in_record(code, place);
    }
    for operand in operands {
        keep_value_in_record(operand, place);
    }
}

/// Where a `Future` can come from.
#[derive(Clone, Default, PartialEq)]
struct Origin {
    /// A task that the program started, or an operation on a channel. Both belong
    /// to a scope, and a function that returns one hands it to its caller.
    task: bool,
    /// An operation that `nb` started. Nothing can cancel it.
    channel: bool,
    /// A response or another operation of the runtime.
    runtime: bool,
    /// Read from a place this pass does not follow, such as a field.
    unknown: bool,
}
impl Origin {
    fn add(&mut self, other: &Origin) -> bool {
        let before = self.clone();
        self.task |= other.task;
        self.channel |= other.channel;
        self.runtime |= other.runtime;
        self.unknown |= other.unknown;
        *self != before
    }
}
/// Origins by body and local, and by function for its result. Bodies are the
/// functions followed by the tasks.
struct Origins {
    locals: Vec<Vec<Origin>>,
    results: Vec<Origin>,
    /// What the program stores in fields, lists and other values.
    stored: Origin,
}
impl Origins {
    fn of(&self, body: usize, value: &Value) -> Origin {
        let unknown = Origin {
            unknown: true,
            ..Origin::default()
        };
        match value {
            Value::Local(local) => self.locals[body].get(*local).cloned().unwrap_or(unknown),
            Value::Call(function, _) | Value::CallOrdered(function, _, _) => {
                self.results[*function].clone()
            }
            Value::Await(_, call) => match &**call {
                Value::SuspCall(function, _) => self.results[*function].clone(),
                Value::HeldAwait(_, _, calls) => {
                    self.results_of(calls.iter().map(|(_, function, _)| *function))
                }
                _ => unknown,
            },
            Value::InterfaceCall(targets, _, _) => {
                self.results_of(targets.list().into_iter().map(|(_, function)| function))
            }
            Value::Choose(_, yes, no) => {
                let mut both = self.of(body, yes);
                both.add(&self.of(body, no));
                both
            }
            Value::Block(_, value) | Value::StateGuard(_, value) | Value::ActorInline(_, value) => {
                self.of(body, value)
            }
            value if started::starts(value) => Origin {
                task: true,
                channel: true,
                ..Origin::default()
            },
            Value::Cli(CliOp::TaskKeep, task) => self.of(body, &task[0]),
            Value::Http(..) | Value::Cli(..) => Origin {
                runtime: true,
                ..Origin::default()
            },
            Value::TaskSpawn(..) | Value::TaskSpawnV2(..) | Value::TaskSpawnV3(..) => Origin {
                task: true,
                ..Origin::default()
            },
            _ => unknown,
        }
    }
    fn results_of(&self, functions: impl Iterator<Item = usize>) -> Origin {
        let mut all = Origin::default();
        for function in functions {
            all.add(&self.results[function]);
        }
        all
    }
    fn pass(&mut self, from: usize, to: usize, arguments: &[(usize, &Value)]) -> bool {
        let mut changed = false;
        for (slot, argument) in arguments {
            let origin = self.of(from, argument);
            if let Some(parameter) = self.locals[to].get_mut(*slot) {
                changed |= parameter.add(&origin);
            }
        }
        changed
    }
    /// The same for a use of `value`, which may come from any place that stores one.
    fn used(&self, body: usize, value: &Value) -> Origin {
        let mut origin = self.of(body, value);
        if origin.unknown {
            origin.task |= self.stored.task;
            origin.channel |= self.stored.channel;
            origin.runtime |= self.stored.runtime;
        }
        origin
    }
    /// One step: what `value`, which goes to `place` in `body`, adds.
    fn flow(&mut self, body: usize, place: Place, value: &Value) -> bool {
        let mut changed = false;
        if let Place::Elements(local) = place {
            let element = &mut self.locals[body][local];
            changed |= !std::mem::replace(&mut element.unknown, true);
        }
        let origin = self.of(body, value);
        let goes_to = match place {
            Place::Local(local) => self.locals[body].get_mut(local),
            Place::Result => self.results.get_mut(body),
            Place::Field => Some(&mut self.stored),
            Place::Elements(_) | Place::Elsewhere => None,
        };
        if let Some(known) = goes_to {
            changed |= known.add(&origin);
        }
        for part in stores(value) {
            let origin = self.of(body, part);
            changed |= self.stored.add(&origin);
        }
        match value {
            Value::Call(function, all) | Value::SuspCall(function, all) => {
                let all = all.iter().enumerate().collect::<Vec<_>>();
                changed |= self.pass(body, *function, &all);
            }
            Value::CallOrdered(function, all, slots) => {
                let all = slots.iter().copied().zip(all).collect::<Vec<_>>();
                changed |= self.pass(body, *function, &all);
            }
            Value::HeldAwait(_, _, calls) => {
                for (_, function, all) in calls {
                    let all = all.iter().enumerate().collect::<Vec<_>>();
                    changed |= self.pass(body, *function, &all);
                }
            }
            Value::InterfaceCall(targets, receiver, all) => {
                let all = std::iter::once(&**receiver)
                    .chain(all)
                    .enumerate()
                    .collect::<Vec<_>>();
                for (_, function) in targets.list() {
                    changed |= self.pass(body, function, &all);
                }
            }
            _ => {}
        }
        changed
    }
}
/// Completes the layouts that hold functions, once every function value is known.
pub(super) fn settle_layouts(
    declarations: &Declarations,
    functions: &mut [Function],
    tasks: &mut [TaskSignature],
) -> Result<(), String> {
    if !declarations.has_workers() && declarations.errors.is_empty() {
        return Ok(());
    }
    for task in tasks.iter_mut() {
        if let Some(layout) = &mut task.layout {
            declarations.settle_functions(layout)?;
        }
    }
    let bodies = functions
        .iter_mut()
        .chain(tasks.iter_mut().map(|task| &mut task.function));
    for body in bodies {
        walk(&mut body.body, &mut |_, value| match value {
            Value::ChannelNew(layout, _)
            | Value::TaskSpawnV2(_, layout, _, _, _, _)
            | Value::TaskSpawnV3(_, layout, _, _, _, _, _) => declarations.settle_functions(layout),
            _ => Ok(()),
        })?;
    }
    Ok(())
}
/// What the program has to support because of the Futures it uses.
#[derive(Default)]
pub(super) struct Needs {
    /// A future of the runtime is awaited.
    pub(super) awaits_runtime: bool,
    /// A task is awaited through a `Future`.
    pub(super) awaits_task: bool,
    /// A task becomes a part of another value.
    pub(super) keeps_task: bool,
    /// A task that a call returned is not used.
    pub(super) discards_task: bool,
    pub(super) discards_response: bool,
}
pub(super) fn resolve(
    functions: &mut [Function],
    tasks: &mut [TaskSignature],
) -> Result<Needs, String> {
    for body in functions
        .iter_mut()
        .chain(tasks.iter_mut().map(|task| &mut task.function))
    {
        walk(&mut body.body, &mut |_, value| {
            call_suspending(value);
            Ok(())
        })?;
    }
    let declared = functions.len();
    let mut bodies = functions
        .iter_mut()
        .chain(tasks.iter_mut().map(|task| &mut task.function))
        .collect::<Vec<_>>();
    let mut runtime = false;
    let mut responses = false;
    let mut spawns = false;
    let mut cancels = false;
    let mut needs = Needs::default();
    for function in &mut bodies {
        walk(&mut function.body, &mut |_, value| {
            runtime |= matches!(value, Value::Http(..));
            let discards = matches!(value, Value::Http(HttpOp::FutureDiscard, _));
            needs.discards_response |= discards;
            responses |= matches!(value, Value::Http(..)) && !discards;
            spawns |= started::starts(value)
                || matches!(
                    value,
                    Value::TaskSpawn(..) | Value::TaskSpawnV2(..) | Value::TaskSpawnV3(..)
                );
            cancels |= matches!(value, Value::Cli(CliOp::TaskCancel(_), _));
            Ok(())
        })?;
    }
    if !spawns && !cancels {
        needs.awaits_runtime = true;
        return Ok(needs);
    }
    needs.discards_response = false;
    let mut origins = Origins {
        locals: bodies
            .iter()
            .enumerate()
            .map(|(index, function)| {
                let mut locals = vec![Origin::default(); function.local_types.len()];
                // A task is started with values the runtime copied.
                if index >= declared {
                    for capture in &mut locals[..function.parameters] {
                        capture.runtime = true;
                    }
                }
                locals
            })
            .collect(),
        results: vec![Origin::default(); declared],
        stored: Origin::default(),
    };
    let mut changed = true;
    while changed {
        changed = false;
        for (index, function) in bodies.iter_mut().enumerate() {
            walk(&mut function.body, &mut |place, value| {
                changed |= origins.flow(index, place, value);
                Ok(())
            })?;
        }
    }
    for (index, function) in bodies.iter_mut().enumerate().take(declared) {
        let origin = &origins.results[index];
        function.gives_task = origin.task;
    }
    for (index, function) in bodies.iter_mut().enumerate() {
        walk(&mut function.body, &mut |place, value| {
            let from = |value: &Value| origins.used(index, value);
            for part in stores_mut(value) {
                if origins.of(index, part).task {
                    keep(part);
                    needs.keeps_task = true;
                }
            }
            if matches!(place, Place::Field) && origins.of(index, value).task {
                keep(value);
                needs.keeps_task = true;
                return Ok(());
            }
            match value {
                Value::Http(HttpOp::FutureDiscard, all) => {
                    let origin = from(&all[0]);
                    if origin.task && !origin.runtime || spawns && !responses {
                        needs.discards_task = true;
                        *value = Value::Cli(CliOp::TaskDiscard, std::mem::take(all));
                    } else {
                        needs.discards_response = true;
                    }
                }
                Value::Cli(CliOp::TaskCancel(known), all) => {
                    let origin = from(&all[0]);
                    let other = origin.channel || origin.runtime || origin.unknown && !origin.task;
                    if other && !*known || !spawns {
                        return Err(error(
                            "E_TASK_CANCEL_TARGET: only a Future that is known to come from a \
                             task can be cancelled",
                        ));
                    }
                }
                Value::Await(_, awaited) => {
                    let direct = !matches!(**awaited, Value::Cli(..));
                    let future = match &mut **awaited {
                        Value::SuspCall(..) | Value::HeldAwait(..) | Value::StreamSink(..) => {
                            return Ok(());
                        }
                        Value::Http(..) => {
                            needs.awaits_runtime = true;
                            return Ok(());
                        }
                        Value::Cli(CliOp::TaskAwait, all) => &mut all[0],
                        Value::Cli(..) => return Ok(()),
                        other => other,
                    };
                    let mut origin = from(future);
                    if origin.unknown {
                        origin.runtime |= runtime;
                    }
                    if origin.task && origin.runtime && responses {
                        return Err(error(
                            "E_TASK_AWAIT: this await may get either a task or a response; \
                             await each of them on its own",
                        ));
                    }
                    if !direct {
                        return Ok(());
                    }
                    // Without a response in the program only a task is left.
                    if origin.task || spawns && !responses {
                        needs.awaits_task = true;
                        let task = std::mem::replace(future, Value::Int(0));
                        **awaited = Value::Cli(CliOp::TaskAwait, vec![task]);
                    } else {
                        needs.awaits_runtime = true;
                    }
                }
                _ => {}
            }
            Ok(())
        })?;
    }
    Ok(needs)
}
/// The parts of a new or changed value that come from elsewhere.
fn stores(value: &Value) -> &[Value] {
    match value {
        Value::New(_, _, all) | Value::ArrayNew(all) | Value::Product(_, all) => all,
        Value::ArrayAdd(_, element, _)
        | Value::FlatArrayAdd(_, _, element)
        | Value::ArraySet(_, _, element, _)
        | Value::FlatArraySet(_, _, _, element)
        | Value::Sum(_, _, Some(element)) => std::slice::from_ref(&**element),
        _ => &[],
    }
}
fn stores_mut(value: &mut Value) -> &mut [Value] {
    match value {
        Value::New(_, _, all) | Value::ArrayNew(all) | Value::Product(_, all) => all,
        Value::ArrayAdd(_, element, _)
        | Value::FlatArrayAdd(_, _, element)
        | Value::ArraySet(_, _, element, _)
        | Value::FlatArraySet(_, _, _, element)
        | Value::Sum(_, _, Some(element)) => std::slice::from_mut(&mut **element),
        _ => &mut [],
    }
}
/// A stored task no longer ends with the function that stored it.
fn keep(task: &mut Value) {
    let value = std::mem::replace(task, Value::Int(0));
    *task = Value::Cli(CliOp::TaskKeep, vec![value]);
}
/// A call of a `susp fnc` value becomes a call of the function behind its type.
fn call_suspending(value: &mut Value) {
    if let Value::InterfaceCall(targets, receiver, all) = value
        && let Some(function) = targets.suspending()
    {
        let receiver = std::mem::replace(&mut **receiver, Value::Int(0));
        let all = std::iter::once(receiver).chain(all.drain(..)).collect();
        *value = Value::SuspCall(function, all);
    }
}
