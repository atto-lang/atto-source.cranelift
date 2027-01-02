//! Statements, cleanups, tasks and functions in the model of an actor program.
//!
//! Every way out of protected code goes through one copy of its cleanup, as in the
//! compiled program. A variable says how the code ended, and what follows the
//! cleanup looks at it.
use super::model::{ERROR, Item, Modelled, Number, Writer, refuse};
use super::*;

/// Calls inside calls. A recursive function is refused earlier.
const MAX_CALLS: usize = 64;
/// How protected code ended, next to its jumps, which count from 1.
const THREW: i64 = 1000;
const CANCELLED: i64 = 1002;
/// Learned once the program cancels a task of its own.
pub(super) const CANCELS: &str = "cancels";
/// As the C library of the target has it.
const ECANCELED: i64 = if cfg!(target_os = "linux") { 125 } else { 89 };

/// Code whose errors, or whose end, something around it takes up.
pub(super) struct Region {
    id: usize,
    kind: Around,
}
enum Around {
    /// `try` or `trap!`. What is raised passes.
    Catch,
    /// `defer` or `finally`, with the jumps that leave it.
    Cleanup(Vec<(String, usize)>),
    /// The cleanup itself.
    Sweep,
    /// A suspending function: its end is also the end of a step.
    Step,
    /// A function that ends its own tasks.
    Scope,
    Task,
}

fn returns(code: &[Instruction]) -> bool {
    code.iter().any(|instruction| match instruction {
        Instruction::Return(_) => true,
        Instruction::If(_, a, b) | Instruction::Try(a, _, b) => returns(a) || returns(b),
        Instruction::Protect(a, _, _, b, _) => returns(a) || returns(b),
        Instruction::For(a, _, b, c, _) => returns(a) || returns(b) || returns(c),
        Instruction::ForEach(_, _, _, _, a) | Instruction::Loop(a, _) => returns(a),
        _ => false,
    })
}

impl Writer<'_> {
    // ---- errors ----

    fn enter(&mut self, kind: Around) -> usize {
        let id = self.number_of_name();
        self.regions.push(Region { id, kind });
        self.handler();
        id
    }
    /// From here on an error of the arithmetic goes to the innermost region.
    fn handler(&mut self) {
        self.handler_at(self.regions.len());
    }
    fn handler_at(&mut self, depth: usize) {
        match self.regions[..depth].last() {
            Some(region) => self.line(format!("handler __fault{} __f", region.id)),
            None => self.line("handler none"),
        }
    }
    /// Throws, or raises if `raised` is not 0.
    pub(super) fn throw(&mut self, error: Item, raised: Number) -> Modelled<()> {
        let passes = |region: &Region| !matches!(region.kind, Around::Catch);
        let thrown = self.regions.last().map(|region| region.id);
        let raise = self.regions.iter().rfind(|region| passes(region));
        let raise = raise.map(|region| region.id);
        if thrown == raise || raised.constant.is_some() {
            let to = if raised.constant == Some(0) {
                thrown
            } else {
                raise
            };
            return self.throw_to(to, error, raised);
        }
        let other = error.clone();
        self.branch(
            raised,
            |this| {
                this.throw_to(raise, error, Number::of(1))?;
                Ok(true)
            },
            |this| {
                this.throw_to(thrown, other, Number::of(0))?;
                Ok(true)
            },
        )?;
        Ok(())
    }
    fn throw_to(&mut self, to: Option<usize>, error: Item, raised: Number) -> Modelled<()> {
        let Some(id) = to else {
            self.line("throw");
            return Ok(());
        };
        self.keep_error(id, error)?;
        self.line(format!("let __x{id}r {}", raised.text));
        self.line(format!("goto __caught{id}"));
        Ok(())
    }
    fn keep_error(&mut self, id: usize, error: Item) -> Modelled<()> {
        let values = self.sent(ERROR, error)?;
        if !values.is_empty() {
            for (at, value) in values.split(", ").enumerate() {
                self.line(format!("let __x{id}_{at} {value}"));
            }
        }
        Ok(())
    }
    /// The error that a region keeps, whether it was raised, and all its names.
    fn kept_error(&self, id: usize) -> Modelled<(Item, Number, String)> {
        let (error, names) = self.named(&self.shape(ERROR), &format!("__x{id}"))?;
        let raised = format!("__x{id}r");
        let all = std::iter::once(raised.clone()).chain(names);
        let all = all.collect::<Vec<_>>();
        Ok((error, Number::named(raised), all.join(" ")))
    }
    /// Where the errors of a region arrive that has just been closed.
    fn catch(&mut self, id: usize) -> Modelled<(Item, Number)> {
        self.line(format!("label __fault{id}"));
        self.line("if __f == 1");
        self.keep_error(id, Self::fault(1, "integer overflow"))?;
        self.line("else");
        self.keep_error(id, Self::fault(1, "division by zero"))?;
        self.line("end");
        self.line(format!("let __x{id}r 0"));
        self.line(format!("label __caught{id}"));
        self.handler();
        let (error, raised, _) = self.kept_error(id)?;
        Ok((error, raised))
    }
    /// `trap!`: a thrown error becomes Err, everything else passes.
    pub(super) fn trap(
        &mut self,
        node: &Value,
        keeps: bool,
        operand: impl FnOnce(&mut Self) -> Modelled<Item>,
    ) -> Modelled<Item> {
        let name = self.place(node);
        let id = self.enter(Around::Catch);
        let item = operand(self)?;
        let item = if keeps { item } else { Self::sum(true, item) };
        self.set(&name, item)?;
        self.regions.pop();
        self.handler();
        self.line(format!("goto __tried{id}"));
        let (error, _) = self.catch(id)?;
        self.set(&name, Self::sum(false, error))?;
        self.line(format!("label __tried{id}"));
        Ok(self.slots[&name].clone())
    }

    // ---- statements ----

    pub(super) fn branch(
        &mut self,
        condition: Number,
        yes: impl FnOnce(&mut Self) -> Modelled<bool>,
        no: impl FnOnce(&mut Self) -> Modelled<bool>,
    ) -> Modelled<bool> {
        match condition.constant {
            Some(0) => no(self),
            Some(_) => yes(self),
            None => {
                self.line(format!("if {}", condition.text));
                let yes = yes(self)?;
                self.line("else");
                let no = no(self)?;
                self.line("end");
                Ok(yes && no)
            }
        }
    }
    /// Whether the code never reaches its end. What follows such code is left out.
    pub(super) fn code(&mut self, code: &[Instruction]) -> Modelled<bool> {
        for instruction in code {
            if self.too_long() {
                return refuse("the model is too long");
            }
            if self.instruction(instruction)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
    /// Leaves the regions beyond `depth` for a label.
    fn jump(&mut self, label: String, depth: usize) {
        for region in self.regions[depth..].iter_mut().rev() {
            if let Around::Cleanup(exits) = &mut region.kind {
                exits.push((label, depth));
                let (id, exit) = (region.id, exits.len());
                self.line(format!("let __k{id} {exit}"));
                self.line(format!("goto __clean{id}"));
                return;
            }
        }
        if depth < self.regions.len() {
            self.handler_at(depth);
        }
        self.line(format!("goto {label}"));
    }
    fn instruction(&mut self, instruction: &Instruction) -> Modelled<bool> {
        match instruction {
            Instruction::Cover(_) => {}
            Instruction::Let(local, value) | Instruction::Set(local, value) => {
                let item = self.value(value)?;
                let name = self.local(*local);
                self.set(&name, item)?;
            }
            // Nobody asks whether the mail was refused.
            Instruction::Eval(Value::Cli(CliOp::MailSend(actor, ordinal, ..), arguments)) => {
                let items = self.operands(&[&arguments[0], &arguments[1]])?;
                self.send(*actor, *ordinal, items, None)?;
            }
            Instruction::Eval(value) => {
                // Unused, but it can still fail.
                let item = self.value(value)?;
                let name = self.fresh("t");
                self.store(&name, item)?;
            }
            Instruction::If(condition, yes, no) => {
                let condition = self.number(condition)?;
                return self.branch(condition, |this| this.code(yes), |this| this.code(no));
            }
            Instruction::For(init, condition, step, body, _) => {
                self.code(init)?;
                self.repeat(Some(condition), step, body)?;
            }
            Instruction::Loop(body, _) => self.repeat(None, &[], body)?,
            Instruction::ForEach(array, counter, element, value, body) => {
                self.each([*array, *counter, *element], value, body)?;
            }
            Instruction::Break | Instruction::Continue => {
                let Some((next, done, depth)) = self.frame().loops.last().cloned() else {
                    return refuse("break outside a loop");
                };
                let breaks = matches!(instruction, Instruction::Break);
                self.jump(if breaks { done } else { next }, depth);
                return Ok(true);
            }
            Instruction::Return(value) => {
                let item = match value {
                    Some(value) => self.value(value)?,
                    None => Item::Nothing,
                };
                let name = format!("__r{}", self.frame().id);
                let Some((end, depth)) = self.frame().end.clone() else {
                    return refuse("return outside a function");
                };
                self.set(&name, item)?;
                self.jump(end, depth);
                return Ok(true);
            }
            // A panic runs no cleanup in an actor. In `main` it ends the program.
            Instruction::Panic(value) => {
                self.value(value)?;
                self.line("fail");
                return Ok(true);
            }
            Instruction::Throw(value) | Instruction::Raise(value) => {
                let error = self.value(value)?;
                let raised = matches!(instruction, Instruction::Raise(_));
                self.throw(error, Number::of(raised as i64))?;
                return Ok(true);
            }
            Instruction::SetField(..) => return refuse("changing an object"),
            Instruction::DropArray(_) => {}
            Instruction::Try(body, slot, catch) => {
                let id = self.enter(Around::Catch);
                let leaves = self.code(body)?;
                self.regions.pop();
                if !leaves {
                    self.handler();
                    self.line(format!("goto __tried{id}"));
                }
                let (error, _) = self.catch(id)?;
                let name = self.local(*slot);
                self.set(&name, error)?;
                let leaves = self.code(catch)? && leaves;
                self.line(format!("label __tried{id}"));
                return Ok(leaves);
            }
            Instruction::Protect(body, _, _, cleanup, finally) => {
                return self.protect(body, cleanup, *finally);
            }
        }
        Ok(false)
    }
    fn protect(
        &mut self,
        body: &[Instruction],
        cleanup: &[Instruction],
        finally: bool,
    ) -> Modelled<bool> {
        if let [Instruction::Eval(Value::Cli(CliOp::TaskScopeClose, _))] = cleanup {
            return refuse("task scope");
        }
        let id = self.enter(Around::Cleanup(vec![]));
        let leaves = self.code(body)?;
        let Some(Region {
            kind: Around::Cleanup(exits),
            ..
        }) = self.regions.pop()
        else {
            unreachable!("regions are closed in order");
        };
        if !leaves {
            self.line(format!("let __k{id} 0"));
            self.line(format!("goto __clean{id}"));
        }
        let (error, _) = self.catch(id)?;
        self.line(format!("let __k{id} {THREW} + __x{id}r"));
        self.line(format!("goto __clean{id}"));
        self.line(format!("label __cancel{id}"));
        self.line(format!("let __k{id} {CANCELLED}"));
        self.line(format!("label __clean{id}"));

        self.cleaning += 1;
        let sweep = self.enter(Around::Sweep);
        let stuck = self.code(cleanup)?;
        self.regions.pop();
        self.cleaning -= 1;
        if !stuck {
            self.handler();
            self.line(format!("goto __swept{id}"));
        }
        let (second, raised) = self.catch(sweep)?;
        if !finally {
            self.line("fail");
        } else {
            // An error that leaves a `finally` takes the place of what was going
            // on, but a second error is a panic in an actor.
            let first = if self.actor.is_some() {
                THREW
            } else {
                CANCELLED
            };
            self.line(format!("if __k{id} >= {first}"));
            self.line("fail");
            self.line("end");
            if self.actor.is_none() {
                self.line(format!("if __k{id} == {} && __x{sweep}r == 0", THREW + 1));
                self.throw(error.clone(), Number::of(1))?;
                self.line("end");
            }
            self.throw(second, raised)?;
        }
        if stuck {
            return Ok(true);
        }
        self.line(format!("label __swept{id}"));
        for (at, (label, depth)) in exits.into_iter().enumerate() {
            self.line(format!("if __k{id} == {}", at + 1));
            self.jump(label, depth);
            self.line("end");
        }
        self.line(format!("if __k{id} == {CANCELLED}"));
        match self.cleanup_around() {
            Some(outer) => self.line(format!("goto __cancel{outer}")),
            None => self.line("quit"),
        }
        self.line("end");
        self.line(format!("if __k{id} >= {THREW}"));
        self.throw(error, Number::named(format!("(__k{id} - {THREW})")))?;
        self.line("end");
        Ok(leaves)
    }
    fn cleanup_around(&self) -> Option<usize> {
        let cleans = |region: &&Region| matches!(region.kind, Around::Cleanup(_));
        self.regions.iter().rev().find(cleans).map(|r| r.id)
    }
    fn repeat(
        &mut self,
        condition: Option<&Value>,
        step: &[Instruction],
        body: &[Instruction],
    ) -> Modelled<()> {
        let (top, next, done) = self.open_loop();
        self.line(format!("label {top}"));
        if let Some(condition) = condition {
            let condition = self.number(condition)?;
            let done = format!("goto {done}");
            self.branch(
                condition,
                |_| Ok(false),
                |this| {
                    this.line(done);
                    Ok(true)
                },
            )?;
        }
        self.code(body)?;
        self.line(format!("label {next}"));
        self.code(step)?;
        self.line(format!("goto {top}"));
        self.line(format!("label {done}"));
        self.frame().loops.pop();
        Ok(())
    }
    fn open_loop(&mut self) -> (String, String, String) {
        let (top, next, done) = (self.fresh("top"), self.fresh("next"), self.fresh("done"));
        let depth = self.regions.len();
        let names = (next.clone(), done.clone(), depth);
        self.frame().loops.push(names);
        (top, next, done)
    }
    fn each(
        &mut self,
        [array, counter, element]: [usize; 3],
        value: &Value,
        body: &[Instruction],
    ) -> Modelled<()> {
        let item = self.value(value)?;
        let (key, list) = match &item {
            Item::List(key, list) => (key.clone(), list.clone()),
            // No code of this pass makes it.
            Item::Unknown => return Ok(()),
            _ => return refuse("a loop over an array that the model does not have"),
        };
        let name = self.local(array);
        self.set(&name, item)?;
        let size = self.fresh("t");
        self.line(format!("let {size} {list}_0.size"));
        let at = self.local(counter);
        self.slots
            .insert(at.clone(), Item::Number(Number::named(at.clone())));
        self.line(format!("let {at} 0"));
        let (top, next, done) = self.open_loop();
        self.line(format!("label {top}"));
        self.line(format!("if {at} >= {size}"));
        self.line(format!("goto {done}"));
        self.line("end");
        let item = self.read(&key, &list, &Number::named(at.clone()))?;
        let name = self.local(element);
        self.set(&name, item)?;
        self.code(body)?;
        self.line(format!("label {next}"));
        self.line(format!("let {at} {at} + 1"));
        self.line(format!("goto {top}"));
        self.line(format!("label {done}"));
        self.frame().loops.pop();
        Ok(())
    }

    // ---- waiting ----

    /// An `await`. Each ends a step of its actor, whether it has to wait or not.
    fn wait(&mut self, what: &str) {
        let space = if what.is_empty() { "" } else { " " };
        let end = if self.cleaning > 0 {
            " kept".into()
        } else if let Some(id) = self.cleanup_around() {
            format!(" else __cancel{id}")
        } else {
            String::new()
        };
        self.line(format!("await{space}{what}{end}"));
    }
    pub(super) fn awaited(&mut self, future: &Value) -> Modelled<Item> {
        match future {
            Value::Cli(CliOp::ActorAwaitSpawn, arguments) => {
                let actor = self.number(&arguments[0])?;
                let actor = self.single(actor);
                self.wait(&format!("ready @{actor}"));
                Ok(Item::Number(Number::named(actor)))
            }
            Value::Cli(CliOp::ActorAwaitDone, arguments) => {
                let actor = self.number(&arguments[0])?;
                let actor = self.single(actor);
                self.wait(&format!("done @{actor}"));
                Ok(Item::Nothing)
            }
            Value::Cli(CliOp::TaskAwait, arguments) => {
                let (task, number) = match self.value(&arguments[0])? {
                    Item::Task(task, number) => (task, number),
                    Item::Unknown => return Ok(Item::Unknown),
                    _ => return refuse("a task that the model does not have"),
                };
                let number = self.single(number);
                self.wait(&format!("task {number}"));
                let result = self.fresh("e");
                let (item, names) = self.named(&self.shape(&format!("task {task}")), &result)?;
                let id = self.number_of_name();
                let (error, raised, all) = self.kept_error(id)?;
                let names = names.join(" ");
                self.line(format!("take {number} {names} else __lost{id} {all}"));
                self.line(format!("goto __got{id}"));
                self.line(format!("label __lost{id}"));
                if self.learned.contains_key(CANCELS) {
                    self.line(format!("if {} == 2", raised.text));
                    self.throw(
                        Self::fault(ECANCELED, "task failed or cancelled"),
                        Number::of(0),
                    )?;
                    self.line("end");
                }
                self.throw(error, raised)?;
                self.line(format!("label __got{id}"));
                Ok(item)
            }
            Value::Cli(CliOp::Nio(NioOp::Sleep), arguments) => {
                self.value(&arguments[0])?;
                self.wait("");
                Ok(Item::Nothing)
            }
            Value::SuspCall(function, arguments) => self.step(future, *function, arguments),
            Value::HeldAwait(held, local, calls) => {
                let item = self.value(held)?;
                let name = self.local(*local);
                self.set(&name, item)?;
                let [(_, function, arguments)] = calls.as_slice() else {
                    return refuse("an await of one of several kept calls");
                };
                self.step(future, *function, arguments)
            }
            other => {
                let item = self.value(other)?;
                let name = self.fresh("t");
                let item = self.store(&name, item)?;
                self.wait("");
                Ok(item)
            }
        }
    }
    /// A call of a suspending function. What it did counts also if it throws.
    fn step(&mut self, node: &Value, function: usize, arguments: &[Value]) -> Modelled<Item> {
        let arguments = self.all(arguments)?;
        let id = self.enter(Around::Step);
        let item = self.inline(node, function, arguments)?;
        let name = self.fresh("t");
        let item = self.store(&name, item)?;
        self.regions.pop();
        self.handler();
        self.wait("");
        self.line(format!("goto __past{id}"));
        let (error, raised) = self.catch(id)?;
        self.wait("");
        self.throw(error, raised)?;
        self.line(format!("label __past{id}"));
        Ok(item)
    }

    // ---- tasks ----

    /// The code of the task, which has copies of all it reads.
    pub(super) fn task(&mut self, node: &Value, task: usize, items: Vec<Item>) -> Modelled<Item> {
        let program = self.program;
        let signature = &program.tasks[task];
        let mut captures = vec![];
        for ((local, _), item) in signature.captures.iter().zip(items) {
            let name = self.fresh("c");
            captures.push((*local, self.store(&name, item)?));
        }
        let scope = self.scope();
        let name = self.fresh("j");
        self.line(format!("task {name} {scope}"));
        let outside = std::mem::take(&mut self.regions);
        let cleaning = std::mem::take(&mut self.cleaning);
        let id = self.enter(Around::Task);
        let item = self.body(node, &signature.function, captures, false)?;
        let values = self.sent(&format!("task {task}"), item)?;
        self.line(format!("give {values}"));
        self.regions.pop();
        self.catch(id)?;
        let (_, _, all) = self.kept_error(id)?;
        self.line(format!("throw {}", all.replace(' ', ", ")));
        self.line("end");
        self.regions = outside;
        self.cleaning = cleaning;
        Ok(Item::Task(task, Number::named(name)))
    }
    /// The scope of a task that starts here.
    fn scope(&self) -> usize {
        let scopes = |region: &&Region| matches!(region.kind, Around::Scope);
        self.regions.iter().rev().find(scopes).map_or(0, |r| r.id)
    }
    /// Ends the tasks of a function that returns or fails.
    fn end_scope(&mut self, id: usize) {
        self.line(format!("cancel-tasks {id}"));
        self.wait(&format!("tasks {id}"));
    }

    // ---- functions ----

    pub(super) fn inline(
        &mut self,
        node: &Value,
        index: usize,
        arguments: Vec<Item>,
    ) -> Modelled<Item> {
        if self.stack.contains(&index) {
            return refuse("a recursive function");
        }
        self.stack.push(index);
        let program = self.program;
        let function = &program.functions[index];
        let arguments = arguments.into_iter().enumerate().collect();
        // A function that does not suspend leaves its tasks to its caller.
        let scoped = function.suspends && function.spawns_tasks;
        let result = self.body(node, function, arguments, scoped);
        self.stack.pop();
        result
    }
    /// A receive or hook.
    pub(super) fn root(&mut self, task: &TaskSignature, arguments: Vec<Item>) -> Modelled<()> {
        let locals = task.captures.iter().map(|capture| capture.0);
        let arguments = locals.zip(arguments).collect();
        self.body(task, &task.function, arguments, false)?;
        Ok(())
    }
    pub(super) fn body<T>(
        &mut self,
        node: &T,
        function: &Function,
        arguments: Vec<(usize, Item)>,
        scoped: bool,
    ) -> Modelled<Item> {
        if self.frames.len() >= MAX_CALLS {
            return refuse("too many calls inside calls");
        }
        let id = self.site(node);
        self.frames.push(super::model::Frame {
            id,
            end: None,
            loops: vec![],
        });
        for (local, item) in arguments {
            let name = self.local(local);
            self.set(&name, item)?;
        }
        let scope = scoped.then(|| self.enter(Around::Scope));
        // One return at the end needs no jump.
        let item = match function.body.split_last() {
            Some((Instruction::Return(value), before)) if !returns(before) => match value {
                _ if self.code(before)? => Item::Unknown,
                Some(value) => {
                    // It may read locals that a second call would overwrite.
                    let item = self.value(value)?;
                    let name = self.fresh("r");
                    self.store(&name, item)?
                }
                None => Item::Nothing,
            },
            _ => {
                let end = self.fresh("end");
                let depth = self.regions.len();
                self.frame().end = Some((end.clone(), depth));
                self.code(&function.body)?;
                self.line(format!("label {end}"));
                let item = self.slots.get(&format!("__r{id}"));
                item.cloned().unwrap_or(Item::Nothing)
            }
        };
        if let Some(scope) = scope {
            self.regions.pop();
            self.handler();
            if let Item::Task(_, number) = &item {
                // The caller gets the task that the function returns.
                let (number, around) = (number.clone(), self.scope());
                let number = self.single(number);
                self.line(format!("hand {number} {around}"));
            }
            self.end_scope(scope);
            let (error, raised, all) = self.kept_error(scope)?;
            self.line(format!("hear {scope} else __lost{scope} {all}"));
            self.line(format!("goto __over{scope}"));
            self.line(format!("label __lost{scope}"));
            self.throw(error, raised)?;
            // The first error wins over what the tasks still do.
            let (error, raised) = self.catch(scope)?;
            self.end_scope(scope);
            self.line(format!("hear {scope} else __less{scope}"));
            self.line(format!("label __less{scope}"));
            self.throw(error, raised)?;
            self.line(format!("label __over{scope}"));
        }
        self.frames.pop();
        Ok(item)
    }
}
