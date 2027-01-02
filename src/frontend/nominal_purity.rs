//! Chapter 27 purity proof over the resolved source graph. Check the entire
//! value conditional before emission, including dead arms and resolved calls.
use super::*;
use std::collections::BTreeSet;

#[derive(Default)]
struct Effects<'a> {
    effect: Option<&'static str>,
    /// First operation that reaches outside a general actor, other than a send or
    /// output. Every effect counts unless it is known to stay inside.
    outside: Option<&'static str>,
    /// First operation that only the program root or its tasks may run.
    rooted: Option<&'static str>,
    /// First operation that needs the scheduler, which a native thread has not.
    scheduled: Option<&'static str>,
    calls: BTreeSet<usize>,
    /// The calls made while critical code holds the state of an actor.
    guarded_calls: BTreeSet<usize>,
    dispatched: BTreeSet<usize>,
    conditionals: Vec<&'a Value>,
    /// The counter in front of the current instruction.
    site: Option<u32>,
    /// Every counter in the code.
    covers: Vec<u32>,
    /// The same, with what a debugger can read there.
    readable: Vec<(u32, Vec<&'a Readable>)>,
    /// The locals that have a value by now, if somebody wants to know.
    given: Option<BTreeSet<usize>>,
    /// The tasks it starts, as indexes of the task list.
    tasks: BTreeSet<usize>,
    /// Every call in the code, with its site and what it can reach.
    placed: Vec<(Option<u32>, Reach)>,
    /// Every spawn and send, with its site and the one the checker gave it.
    mail: Vec<(Option<u32>, Option<u32>)>,
    /// What it does with general actors.
    mailed: Mailed,
}
/// What one body calls and starts, and what it does with general actors, as
/// indexes of the lists in `Program`.
#[derive(Default)]
pub(super) struct Mailed {
    pub(super) calls: BTreeSet<usize>,
    pub(super) tasks: BTreeSet<usize>,
    /// The actor, and the position of the message in its mail type.
    pub(super) sends: BTreeSet<(usize, usize)>,
    pub(super) starts: BTreeSet<usize>,
    pub(super) broadcasts: bool,
    /// The first operation that a hidden copy of the actor must not run.
    pub(super) outside: Option<&'static str>,
}
pub(super) fn mailed(body: &[Instruction]) -> Mailed {
    let mut effects = Effects::default();
    effects.statements(body);
    Mailed {
        calls: effects.calls,
        tasks: effects.tasks,
        outside: effects.outside,
        ..effects.mailed
    }
}
pub(super) enum Reach {
    /// The function, or each implementation of an interface method.
    Functions(Vec<usize>),
    /// A suspending function: the result comes with the `await` of the call.
    Suspending(usize),
    /// An actor member, which has no function of its own: its entry site.
    Member(u32),
    /// A general actor, as an index of `Program::mail_actors`.
    Spawn(usize),
    Send(usize),
}
fn cover(instruction: &Instruction) -> Option<u32> {
    match instruction {
        Instruction::Cover(site, _) => Some(*site),
        _ => None,
    }
}
/// The sites with a counter in one checked body.
pub(super) fn covers(body: &[Instruction]) -> Vec<u32> {
    let mut effects = Effects::default();
    effects.statements(body);
    effects.covers
}
/// The sites of one checked body, with what a debugger can read there. The body begins
/// with a value in the locals `given`. What is in scope and has none, such as a variable
/// that a task did not take along, is left out.
pub(super) fn readable(body: &[Instruction], given: BTreeSet<usize>) -> Vec<(u32, Vec<&Readable>)> {
    let mut effects = Effects {
        given: Some(given),
        ..Effects::default()
    };
    effects.statements(body);
    effects.readable
}
/// The calls of one checked body, each with the coverage site it is under.
pub(super) fn calls(body: &[Instruction]) -> Vec<(Option<u32>, Reach)> {
    let mut effects = Effects::default();
    effects.statements(body);
    effects.placed
}
/// The spawns and sends of one checked body: the coverage site each one is
/// under, and the statement that the checker gave it.
pub(super) fn mail(body: &[Instruction]) -> Vec<(Option<u32>, Option<u32>)> {
    let mut effects = Effects::default();
    effects.statements(body);
    effects.mail
}
impl<'a> Effects<'a> {
    fn mark(&mut self, operation: &'static str) {
        self.effect.get_or_insert(operation);
        self.outside.get_or_insert(operation);
    }
    /// An effect on the values and the state of the running actor alone, or
    /// output, which a hidden copy of the actor drops.
    fn mark_inside(&mut self, operation: &'static str) {
        self.effect.get_or_insert(operation);
    }
    fn root_only(&mut self, operation: &'static str) {
        self.rooted.get_or_insert(operation);
        self.scheduled.get_or_insert(operation);
        self.mark(operation);
    }
    fn values(&mut self, values: &'a [Value]) {
        for value in values {
            self.value(value);
        }
    }
    fn statements(&mut self, code: &'a [Instruction]) {
        let enclosing = self.site;
        for statement in code {
            match statement {
                Instruction::Cover(site, readable) => {
                    self.site = Some(*site);
                    self.covers.push(*site);
                    if let Some(given) = &self.given {
                        let readable = readable.iter();
                        let readable = readable.filter(|one| given.contains(&one.local));
                        self.readable.push((*site, readable.collect()));
                    }
                }
                Instruction::Let(local, value) => {
                    self.value(value);
                    self.give(&[*local]);
                }
                Instruction::Eval(value) | Instruction::DropArray(value) => self.value(value),
                Instruction::Set(local, value) => {
                    self.mark_inside("local assignment");
                    self.value(value);
                    self.give(&[*local]);
                }
                Instruction::SetField(_, _, _, receiver, value, _) => {
                    self.mark_inside("field mutation");
                    self.value(receiver);
                    self.value(value);
                }
                Instruction::For(init, condition, step, body, _) => {
                    self.statements(init);
                    self.value(condition);
                    self.statements(body);
                    self.statements(step);
                }
                Instruction::ForEach(local, counter, element, array, body) => {
                    self.value(array);
                    self.give(&[*local, *counter, *element]);
                    self.statements(body);
                }
                Instruction::Loop(body, _) => self.statements(body),
                Instruction::Break | Instruction::Continue => {}
                Instruction::Panic(value)
                | Instruction::Throw(value)
                | Instruction::Raise(value) => {
                    self.mark_inside("explicit failure");
                    self.value(value);
                }
                Instruction::Protect(body, _, _, cleanup, _) => {
                    self.statements(body);
                    self.statements(cleanup);
                }
                Instruction::Try(body, _, catch) => {
                    self.statements(body);
                    self.statements(catch);
                }
                Instruction::Return(value) => {
                    if let Some(value) = value {
                        self.value(value);
                    }
                }
                Instruction::If(condition, yes, no) => {
                    self.value(condition);
                    self.statements(yes);
                    self.statements(no);
                }
            }
        }
        self.site = enclosing;
    }
    fn give(&mut self, locals: &[usize]) {
        if let Some(given) = &mut self.given {
            given.extend(locals);
        }
    }
    /// The result is part of the last statement.
    fn block(&mut self, body: &'a [Instruction], result: &'a Value) {
        let enclosing = self.site;
        self.statements(body);
        let last = body.iter().rev().find_map(cover);
        self.site = last.or(enclosing);
        self.value(result);
        self.site = enclosing;
    }
    fn value(&mut self, value: &'a Value) {
        match value {
            Value::Int(_) | Value::Text(_) | Value::Local(_) | Value::Viewed(_) => {}
            Value::Unary(_, operand)
            | Value::Field(_, _, operand)
            | Value::TextField(_, _, operand)
            | Value::TextLength(operand)
            | Value::TextCodepoints(operand)
            | Value::TextFromCodepoints(_, operand)
            | Value::ArraySize(operand)
            | Value::ArrayView(operand)
            | Value::SumTest(_, _, operand)
            | Value::SumUnwrap(_, _, operand)
            | Value::InterfaceCast(operand)
            | Value::ToText(_, operand) => self.value(operand),
            Value::Binary(_, left, right)
            | Value::StartsWith(left, right)
            | Value::TextContains(left, right)
            | Value::TextSplit(left, right)
            | Value::ProductIndex(_, _, left, right)
            | Value::ArrayGet(left, right)
            | Value::Row(left, right)
            | Value::ArrayGetCopy(_, left, right) => {
                self.value(left);
                self.value(right);
            }
            Value::Choose(condition, yes, no) => {
                self.conditionals.push(value);
                self.value(condition);
                self.value(yes);
                self.value(no);
            }
            Value::Replace(source, needle, replacement) => {
                self.value(source);
                self.value(needle);
                self.value(replacement);
            }
            Value::New(_, _, fields) | Value::ArrayNew(fields) | Value::Product(_, fields) => {
                if let Some(function) = held::target(value) {
                    self.placed.push((self.site, Reach::Suspending(function)));
                }
                self.values(fields);
            }
            Value::Call(function, args) | Value::CallOrdered(function, args, _) => {
                self.calls.insert(*function);
                let reached = Reach::Functions(vec![*function]);
                self.placed.push((self.site, reached));
                self.values(args);
            }
            Value::InterfaceCall(targets, receiver, args) => {
                let targets = targets.list();
                let reached: Vec<usize> = targets.iter().map(|(_, function)| *function).collect();
                self.calls.extend(&reached);
                self.dispatched.extend(&reached);
                let reached = Reach::Functions(reached);
                self.placed.push((self.site, reached));
                if targets.is_empty() {
                    self.mark("unresolved interface dispatch");
                }
                self.value(receiver);
                self.values(args);
            }
            Value::ArrayAdd(array, element, _) | Value::FlatArrayAdd(_, array, element) => {
                self.mark_inside("array append");
                self.value(array);
                self.value(element);
            }
            Value::ArraySet(array, index, element, _)
            | Value::FlatArraySet(_, array, index, element) => {
                self.mark_inside("array replacement");
                self.value(array);
                self.value(index);
                self.value(element);
            }
            Value::ArrayPop(_, array) => {
                self.mark_inside("array pop");
                self.value(array);
            }
            Value::Sum(_, _, payload) => {
                if let Some(payload) = payload {
                    self.value(payload);
                }
            }
            Value::Print(_, _, _, operand) => {
                self.mark_inside("stdio output");
                self.scheduled.get_or_insert("stdio output");
                self.value(operand);
            }
            Value::Process(_) => self.mark("ambient process operation"),
            Value::Http(op, args) => {
                self.scheduled.get_or_insert("an HTTP operation");
                if !pure_http(*op) {
                    self.mark("HTTP capability effect");
                }
                self.values(args);
            }
            Value::Cli(op, args) => {
                if !actor_cli(*op) {
                    self.rooted
                        .get_or_insert("a file, database, channel or network operation");
                }
                if !thread_cli(*op) {
                    self.scheduled
                        .get_or_insert("an operation of the scheduler");
                }
                if !pure_cli(*op) {
                    self.mark_inside("hosted capability effect");
                }
                if let Some(operation) = outside_cli(*op) {
                    self.outside.get_or_insert(operation);
                }
                match op {
                    CliOp::MailSpawn(actor, _, site, _) => {
                        self.mail.push((self.site, *site));
                        self.placed.push((self.site, Reach::Spawn(*actor)));
                        self.mailed.starts.insert(*actor);
                    }
                    CliOp::MailReserve(actor) => {
                        self.mailed.starts.insert(*actor);
                    }
                    CliOp::MailSend(actor, message, _, site)
                    | CliOp::MailRequest(actor, message, site) => {
                        self.mail.push((self.site, *site));
                        self.mailed.sends.insert((*actor, *message));
                        self.placed.push((self.site, Reach::Send(*actor)));
                    }
                    CliOp::MailStart(site) | CliOp::MailBroadcast(site) => {
                        self.mail.push((self.site, *site));
                        self.mailed.broadcasts |= matches!(op, CliOp::MailBroadcast(_));
                    }
                    _ => {}
                }
                self.values(args);
            }
            Value::CliStaticSelect(_, _, args, arms) => {
                self.root_only("channel selection");
                self.values(args);
                for (_, arm) in arms {
                    self.value(arm);
                }
            }
            Value::CliMixedSelect(args, arms, _, _) => {
                self.root_only("mixed selection");
                for (_, arg) in args {
                    self.value(arg);
                }
                for (_, arm) in arms {
                    self.value(arm);
                }
            }
            Value::TaskSpawn(task, _, _, _, args)
            | Value::TaskSpawnV2(task, _, _, _, _, args)
            | Value::TaskSpawnV3(task, _, _, _, _, _, args) => {
                self.tasks.insert(*task);
                self.scheduled.get_or_insert("task creation");
                self.mark("task creation");
                self.values(args);
            }
            Value::ChannelNew(_, capacity) => {
                self.root_only("a channel, or a task that takes more than plain values");
                self.value(capacity);
            }
            Value::SuspCall(function, args) => {
                self.mark("suspending call");
                self.calls.insert(*function);
                self.placed.push((self.site, Reach::Suspending(*function)));
                self.values(args);
            }
            Value::TrapCall(_, _, value) | Value::TrapFlat(_, value) => self.value(value),
            Value::HeldAwait(future, _, calls) => {
                self.mark("await");
                if calls.is_empty() {
                    self.mark("unresolved interface dispatch");
                }
                self.calls
                    .extend(calls.iter().map(|(_, function, _)| *function));
                self.value(future);
            }
            Value::Await(_, future) | Value::TrapAwait(_, future) => {
                self.mark("await");
                self.value(future);
            }
            Value::StreamSink(source, stages, _, _, _, _, _) => {
                self.root_only("stream subscription and output");
                self.value(source);
                for stage in stages {
                    self.value(&stage.expression);
                }
            }
            Value::PipeOpen(source, actors, _, _) => {
                self.root_only("actor pipe creation");
                self.value(source);
                self.values(actors);
            }
            Value::HttpServe(_, server, receiver, lanes) => {
                self.root_only("HTTP serving");
                self.value(server);
                self.value(receiver);
                self.value(lanes);
            }
            Value::StateGuard(body, result) => {
                self.mark_inside("ambient actor state access");
                let outside = std::mem::take(&mut self.calls);
                self.block(body, result);
                self.guarded_calls.extend(&self.calls);
                self.calls.extend(outside);
            }
            Value::ActorInline(body, result) => {
                if let Some(entry) = body.iter().find_map(cover) {
                    self.placed.push((self.site, Reach::Member(entry)));
                }
                self.block(body, result);
            }
            Value::Block(body, result) => self.block(body, result),
        }
    }
}

// Read explicitly supplied immutable request/response values. Live counters,
// readiness, actor state and I/O are effects, even when returning a scalar.
fn pure_http(op: HttpOp) -> bool {
    matches!(
        op,
        HttpOp::Method
            | HttpOp::Target
            | HttpOp::OperationId
            | HttpOp::RequestId
            | HttpOp::PipelineId
            | HttpOp::ContractId
            | HttpOp::PathSize
            | HttpOp::PathAt
            | HttpOp::Param
            | HttpOp::ParamAt
            | HttpOp::ParamSize
            | HttpOp::Query
            | HttpOp::Header
            | HttpOp::Cookie
            | HttpOp::ClientStatus
            | HttpOp::ClientHeaderValues
            | HttpOp::ClientHeaderValueAt
    )
}
/// Operations on values alone, which also work on a native thread.
fn thread_cli(op: CliOp) -> bool {
    pure_cli(op) && !matches!(op, CliOp::ArgsCount | CliOp::Arg)
        || matches!(op, CliOp::Bytes(..) | CliOp::ByteOptionSet(_))
}
/// Operations the runtime admits on a general actor's own lane.
fn actor_cli(op: CliOp) -> bool {
    pure_cli(op) && !matches!(op, CliOp::ArgsCount | CliOp::Arg)
        || matches!(
            op,
            CliOp::Bytes(..)
                | CliOp::ByteOptionSet(_)
                | CliOp::Nio(
                    NioOp::Sleep
                        | NioOp::ThreadJoin(_)
                        | NioOp::ReadText
                        | NioOp::WriteText
                        | NioOp::HttpGet
                        | NioOp::DurableCall
                )
                | CliOp::ThreadCreate(..)
                | CliOp::ThreadRun
                | CliOp::ThreadRunResult(_)
                | CliOp::TaskAwait
                | CliOp::TaskCancel(_)
                | CliOp::TaskKeep
                | CliOp::TaskScopeOpen
                | CliOp::TaskScopeClose
                | CliOp::Write(..)
                | CliOp::ActorSpawn(_, SupervisorSelection::InheritedLegacy)
                | CliOp::ActorSpawnV2(_, SupervisorSelection::InheritedLegacy)
                | CliOp::ActorAwaitSpawn
                | CliOp::ActorRequest
                | CliOp::ActorRequestV2(_)
                | CliOp::ActorAwaitRequest(_)
                | CliOp::ActorAwaitRequestV2(_)
                | CliOp::ActorAwaitDone
                | CliOp::ActorStop
                | CliOp::MailSpawn(..)
                | CliOp::MailSend(..)
                | CliOp::MailRequest(..)
                | CliOp::MailReply(..)
                | CliOp::MailReserve(_)
                | CliOp::MailRestarted
                | CliOp::MailStart(..)
                | CliOp::MailSlotDrop
                | CliOp::MailTargets
                | CliOp::MailBroadcast(..)
                | CliOp::MailReport
                | CliOp::MailOutput(_)
                | CliOp::MailStateGet(_)
                | CliOp::MailStateSet(_)
                | CliOp::MailStateArray(..)
                | CliOp::MailStateAssign(_)
        )
}
/// What the operation does outside a general actor, other than a send. An
/// operation that is not known here counts.
fn outside_cli(op: CliOp) -> Option<&'static str> {
    if thread_cli(op) {
        return None;
    }
    match op {
        CliOp::MailSend(..)
        | CliOp::MailReply(..)
        | CliOp::MailStateGet(_)
        | CliOp::MailStateSet(_)
        | CliOp::MailStateArray(..)
        | CliOp::MailStateAssign(_) => None,
        CliOp::MailSpawn(..)
        | CliOp::MailReserve(_)
        | CliOp::MailStart(_)
        | CliOp::ActorSpawn(..)
        | CliOp::ActorSpawnV2(..) => Some("starting an actor"),
        CliOp::ActorRequest
        | CliOp::ActorRequestV2(_)
        | CliOp::MailRequest(..)
        | CliOp::ActorAwaitRequest(_)
        | CliOp::ActorAwaitRequestV2(_) => Some("a request to another actor"),
        CliOp::MailTargets | CliOp::MailBroadcast(_) => Some("a broadcast"),
        CliOp::ActorStop => Some("stopping an actor"),
        CliOp::ThreadCreate(..) | CliOp::ThreadRun | CliOp::ThreadRunResult(_) => {
            Some("starting a thread")
        }
        CliOp::Nio(NioOp::Sleep) => Some("waiting for time"),
        CliOp::Nio(_) => Some("a file, socket or thread operation"),
        _ => Some("an operation of the host"),
    }
}
fn pure_cli(op: CliOp) -> bool {
    matches!(
        op,
        CliOp::ArgsCount
            | CliOp::Arg
            | CliOp::EnvState
            | CliOp::EnvText
            | CliOp::ByteOptionNew(_)
            | CliOp::ByteOptionTake(_)
            | CliOp::Bytes(
                BytesOp::Empty
                    | BytesOp::FromString
                    | BytesOp::FromList
                    | BytesOp::Join
                    | BytesOp::Take
                    | BytesOp::Size
                    | BytesOp::At
                    | BytesOp::IndexOf
                    | BytesOp::Slice
                    | BytesOp::Concat
                    | BytesOp::Equals
                    | BytesOp::Copy,
                _
            )
    )
}

fn verify_choice(
    choice: &Value,
    owner: &str,
    summaries: &[Effects<'_>],
    declarations: &Declarations,
) -> Result<(), String> {
    let mut direct = Effects::default();
    direct.value(choice);
    let violation = |effect, path: &[usize]| {
        let names = path
            .iter()
            .map(|index| {
                declarations
                    .functions
                    .get(*index)
                    .map_or("a function value", |function| function.name.as_str())
            })
            .collect::<Vec<_>>();
        if names.is_empty() {
            format!("E_IF_EFFECT: value conditional in {owner} includes {effect}")
        } else {
            format!(
                "E_IF_EFFECT: value conditional in {owner} includes {effect} through {}",
                names.join(" -> ")
            )
        }
    };
    if let Some(effect) = direct.effect {
        return Err(violation(effect, &[]));
    }
    let mut visited = HashSet::new();
    let mut pending: Vec<_> = direct
        .calls
        .iter()
        .rev()
        .map(|index| vec![*index])
        .collect();
    while let Some(path) = pending.pop() {
        let index = *path.last().expect("nonempty resolved call path");
        if !visited.insert(index) {
            continue;
        }
        let Some(summary) = summaries.get(index) else {
            return Err(violation("unresolved callable effect", &path));
        };
        if let Some(effect) = summary.effect {
            return Err(violation(effect, &path));
        }
        for callee in summary.calls.iter().rev() {
            let mut nested = path.clone();
            nested.push(*callee);
            pending.push(nested);
        }
    }
    Ok(())
}

/// Every function `function` may call.
pub(super) fn called(function: &Function) -> BTreeSet<usize> {
    let mut summary = Effects::default();
    summary.statements(&function.body);
    summary.calls
}
/// Whether code outside `inner` calls a function in it. All other code counts, also what
/// nothing calls.
pub(super) fn reaches(
    functions: &[Function],
    tasks: &[TaskSignature],
    inner: &BTreeSet<usize>,
) -> bool {
    let tasks = tasks.iter().map(|task| &task.function);
    let others = functions.iter().enumerate();
    others
        .filter(|(index, _)| !inner.contains(index))
        .map(|(_, function)| function)
        .chain(tasks)
        .any(|function| !called(function).is_disjoint(inner))
}
/// Functions reached through an interface, whose signature is shared.
pub(super) fn dispatched(function: &Function) -> BTreeSet<usize> {
    let mut summary = Effects::default();
    summary.statements(&function.body);
    summary.dispatched
}

/// Marks every function that starts tasks, or gets one from a call, because its
/// scope ends them. An ordinary function has no scope: what it starts belongs to
/// the suspending function that called it, so there has to be one.
pub(super) fn task_scopes(
    declarations: &Declarations,
    functions: &mut [Function],
    tasks: &mut [TaskSignature],
    entry: Option<usize>,
) -> Result<(), String> {
    fn effects(body: &[Instruction]) -> (BTreeSet<usize>, BTreeSet<usize>) {
        let mut summary = Effects::default();
        summary.statements(body);
        (summary.calls, summary.guarded_calls)
    }
    let summaries: Vec<_> = functions.iter().map(|f| effects(&f.body)).collect();
    let gives = |functions: &[Function], callee: usize| {
        let callee = &functions[callee];
        callee.spawns_tasks && (!callee.suspends || callee.gives_task)
    };
    let mut changed = true;
    while changed {
        changed = false;
        for (index, (calls, _)) in summaries.iter().enumerate() {
            if !functions[index].spawns_tasks && calls.iter().any(|c| gives(functions, *c)) {
                functions[index].spawns_tasks = true;
                changed = true;
            }
        }
    }
    let refused = |name: &str, place: &str| {
        error(format!(
            "E_TASK_HOST: {name} starts a task, or calls a function that does, {place}"
        ))
    };
    let starts = |functions: &[Function], callee: &usize| {
        !functions[*callee].suspends && functions[*callee].spawns_tasks
    };
    const ORDINARY: &str = "but nothing here can wait for it; make it a susp function";
    const CRITICAL: &str = "inside critical code; start it before or after";
    for (index, (_, guarded)) in summaries.iter().enumerate() {
        let function = &functions[index];
        let name = || declarations.callable_name(index);
        if !function.suspends
            && function.spawns_tasks
            && (Some(index) == entry || function.routine || function.actor.is_some())
        {
            return Err(refused(name(), ORDINARY));
        }
        if guarded.iter().any(|callee| starts(functions, callee)) {
            return Err(refused(name(), CRITICAL));
        }
    }
    for task in tasks {
        let (calls, guarded) = effects(&task.function.body);
        if guarded.iter().any(|callee| starts(functions, callee)) {
            return Err(refused("a task or receive", CRITICAL));
        }
        task.function.spawns_tasks |= calls.iter().any(|callee| gives(functions, *callee));
    }
    Ok(())
}

pub(super) fn check(
    declarations: &Declarations,
    functions: &[Function],
    tasks: &[TaskSignature],
) -> Result<(), String> {
    // Summaries are independent of root reachability. Private and dead
    // helpers must not conceal their effects from the proof.
    let summaries: Vec<_> = functions
        .iter()
        .map(|function| {
            let mut summary = Effects::default();
            summary.statements(&function.body);
            summary
        })
        .collect();
    for (index, summary) in summaries.iter().enumerate() {
        for choice in &summary.conditionals {
            verify_choice(
                choice,
                declarations.callable_name(index),
                &summaries,
                declarations,
            )?;
        }
    }
    for thread in declarations.thread_entries.borrow().iter() {
        let mut visited = BTreeSet::new();
        let mut pending = vec![thread.function];
        while let Some(index) = pending.pop() {
            if !visited.insert(index) {
                continue;
            }
            if let Some(operation) = summaries[index].scheduled {
                return Err(error(format!(
                    "E_THREAD: {} runs on a thread and reaches {operation} in {}, which needs the scheduler",
                    declarations.callable_name(thread.function),
                    declarations.callable_name(index)
                )));
            }
            pending.extend(&summaries[index].calls);
        }
    }
    let started: Vec<_> = tasks
        .iter()
        .map(|task| {
            let mut summary = Effects::default();
            summary.statements(&task.function.body);
            summary
        })
        .collect();
    for (task, summary) in tasks.iter().zip(&started) {
        if let Some(actor) = task.function.actor {
            // What the receive calls and the tasks it starts run in the actor too.
            let mut visited = (BTreeSet::new(), BTreeSet::new());
            let mut pending = vec![summary];
            let mut rooted = None;
            while let Some(part) = pending.pop() {
                rooted = rooted.or(part.rooted);
                let calls = part.calls.iter().filter(|call| visited.0.insert(**call));
                pending.extend(calls.map(|call| &summaries[*call]));
                let tasks = part.tasks.iter().filter(|task| visited.1.insert(**task));
                pending.extend(tasks.map(|task| &started[*task]));
            }
            if let Some(operation) = rooted {
                return Err(error(format!(
                    "E_ACTOR: actor {} uses {operation}, which general actors do not support yet",
                    declarations.actors[actor].name
                )));
            }
        }
        for choice in &summary.conditionals {
            verify_choice(choice, "task", &summaries, declarations)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::nominal_frontend::check;

    #[test]
    fn pure_value_calls_and_imperative_effects_remain_admitted() {
        let source = r#"
fnc compute(int n): int {
  if n > 0 do return n + 1; fi
  return 0;
}
fnc mutate(): int { let int n = 0; set n <- 42; return n; }
pub fnc main(): int {
  if false do mutate(); fi
  return true ? compute(41) : compute(8);
}"#;
        assert!(check(source, &[]).is_ok(), "{:?}", check(source, &[]));
    }

    #[test]
    fn a_match_that_covers_every_case_cannot_fail() {
        let source = |found: &str| {
            format!(
                r#"define enum Kind {{ Small, Large {{ name: String }} }}
fnc name_of(Kind kind): String {{
  do match kind over on Small -> {{ return "small"; }} on Large {{ name }} -> {{ return name; }} end
}}
fnc either(Option<String> text, bool yes): String {{ return yes ? text.unwrap_or("none") : "no"; }}
fnc both(Result<String, String> text, bool yes): String {{
  return yes ? text.unwrap_or(name_of(Kind.Small)) : name_of(Kind.Large {{ name: "x" }});
}}
fnc failed(Option<String> text): String {{
  do match text over on Some(found) -> {{ return "some"; }} on None -> {{ {found} }} end
}}
pub fnc main(): int {{
  return (either(None, true) + both(Ok("a"), true) + (true ? failed(Some("b")) : "")).length;
}}"#
            )
        };
        let pure = check(&source(r#"return "none";"#), &[]);
        assert!(pure.is_ok(), "{pure:?}");
        let failure = check(&source(r#"throw! new Error("none");"#), &[]).unwrap_err();
        assert!(failure.contains("includes explicit failure"), "{failure}");
    }

    #[test]
    fn rejects_effects_in_dead_values_and_resolved_callees() {
        let cases = [
            (
                r#"define interface Work as result(): int; end
                define class Good implements Work as pub result(): int { return 42; } end
                define class Bad implements Work as pub result(): int { let int n = 0; set n <- 42; return n; } end
                pub fnc main(): int { val Work work = new Good(); return true ? 42 : work.result(); }"#,
                "local assignment",
            ),
            (
                "pub susp fnc main(): int { val queue = Channel<int>.bounded(1); return queue.depth == 0 ? 42 : 1; }",
                "hosted capability effect",
            ),
            (
                r#"fnc mutate(): int { let int n = 0; set n <- 42; return n; }
fnc indirect(): int { return mutate(); }
pub fnc main(): int { return true ? 42 : indirect(); }"#,
                "indirect -> mutate",
            ),
            (
                r#"fnc mutate(): int { val mut items = new Array<int>(); items.add(42); return items.get(0); }
pub fnc main(): int { return true ? 42 : mutate(); }"#,
                "array append",
            ),
            (
                r#"fnc mutate(): int { val mut items = Array.of(1); items.set(0, 42); return items.get(0); }
pub fnc main(): int { return true ? 42 : mutate(); }"#,
                "array replacement",
            ),
            (
                r#"fnc noisy(): int { stdio.println("unexpected"); return 1; }
pub fnc main(): int { return true ? 42 : noisy(); }"#,
                "stdio output",
            ),
            (
                "pub fnc main(): int { return true ? 42 : process.monotonic_ns(); }",
                "ambient process",
            ),
            (
                r#"fnc predicate(): bool { let bool gate = false; set gate <- true; return gate; }
pub fnc main(): int { return predicate() ? 42 : 1; }"#,
                "local assignment",
            ),
            (
                r#"define pub module helper as
fnc mutate(): int { let int n = 0; set n <- 42; return n; }
pub fnc value_of(): int { return true ? 42 : mutate(); }
end"#,
                "E_IF_EFFECT",
            ),
        ];
        for (source, diagnostic) in cases {
            let failure = check(source, &[]).expect_err(source);
            assert!(
                failure.contains("E_IF_EFFECT") && failure.contains(diagnostic),
                "{failure}"
            );
        }
    }
}
