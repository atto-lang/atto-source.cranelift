//! Native threads (atto-spec chapter 30): `thread.create(f, x) with { … }`,
//! `run` and `await handle.join()`. A created thread and a handle each have one
//! owner that has to use them, so no thread is forgotten.
use super::*;

/// One entry function, with the shape of what moves in and out of its thread.
#[derive(Clone)]
pub(crate) struct ThreadEntry {
    pub(crate) function: usize,
    pub(crate) argument: ActorValueLayout,
    pub(crate) result: ActorValueLayout,
}
/// Options travel as arguments whose names no source text can spell.
const NAME: &str = "with name";
const STACK_SIZE: &str = "with stack_size";

impl Parser {
    /// The `with { … }` after `thread.create(…)`.
    pub(super) fn thread_options(
        &mut self,
        callee: &Expr,
        args: &mut Vec<Expr>,
        depth: usize,
    ) -> Result<(), String> {
        let create = matches!(callee, Expr::Member(receiver, name)
            if name == "create" && matches!(receiver.as_ref(), Expr::Name(name) if name == "thread"));
        if !create || self.peek() != "with" {
            return Ok(());
        }
        self.at += 1;
        self.need("{")?;
        while !self.eat("}") {
            let written = self.name()?;
            let option = match written.as_str() {
                "name" => NAME,
                "stack_size" => STACK_SIZE,
                _ => {
                    return Err(error(format!(
                        "E_THREAD: unknown thread option {written}; there are name and stack_size"
                    )));
                }
            };
            if args
                .iter()
                .any(|arg| matches!(arg, Expr::NamedArg(name, _) if name == option))
            {
                return Err(error(format!(
                    "E_THREAD: thread option {written} is repeated"
                )));
            }
            self.need("=")?;
            let value = self.expr(0, depth + 1)?;
            self.need(";")?;
            args.push(Expr::NamedArg(option.into(), Box::new(value)));
        }
        Ok(())
    }
}
impl Ty {
    pub(super) fn thread_receiver(self) -> bool {
        matches!(self, Self::Thread(_) | Self::ThreadHandle(_))
    }
}
impl Declarations {
    /// Why a value of this type cannot be dropped, if it cannot.
    pub(super) fn must_use(&self, ty: Ty) -> Option<&'static str> {
        match ty {
            Ty::RequestFuture(_) | Ty::RequestFutureV2(_) => {
                Some("E_TYPE: the answer of an actor must be awaited: await actor.send(message)")
            }
            Ty::Thread(_) => Some("E_THREAD: a created thread must be run"),
            Ty::ThreadHandle(_) => Some("E_THREAD: a thread handle must be joined"),
            Ty::Option(id) => self.must_use(self.option_types.borrow()[id]),
            Ty::Result(id) => self.must_use(self.result_types.borrow()[id].0),
            // A kept protocol step holds the handle until it is awaited.
            Ty::Future(id) | Ty::CallFuture(id) => self.must_use(self.future_types.borrow()[id]),
            Ty::Class(_) => self.unfinished(ty),
            _ => None,
        }
    }
    /// Values that may cross into another heap: scalars, strings, and what is
    /// built only from them.
    fn thread_value(&self, ty: Ty) -> Result<ActorValueLayout, String> {
        fn plain(d: &Declarations, ty: Ty) -> bool {
            match ty {
                Ty::Int | Ty::Double | Ty::Bool | Ty::Text | Ty::Void | Ty::Enum(_) => true,
                Ty::Data(id) => d.enum_fields(id).all(|field| plain(d, field)),
                Ty::Class(id) => d.classes[id].fields.iter().all(|field| plain(d, field.ty)),
                Ty::Option(id) => plain(d, d.option_types.borrow()[id]),
                Ty::Result(id) => {
                    let (ok, err) = d.result_types.borrow()[id];
                    plain(d, ok) && plain(d, err)
                }
                Ty::Array(id) => plain(d, d.array_element(id)),
                _ => false,
            }
        }
        // The layout comes first: it refuses a type that contains itself.
        match self.actor_value_layout(ty) {
            Ok(layout) if plain(self, ty) => Ok(layout),
            _ => Err(error(
                "E_THREAD: only int, double, bool, string and owned values built from them can move into or out of a thread",
            )),
        }
    }
}
impl Checker<'_> {
    fn thread_entry(&mut self, scope: &Scope, entry: &Expr) -> Result<usize, String> {
        let unit = self.signature.unit;
        let names = &self.declarations.function_names;
        let found = match entry {
            Expr::Name(name) if !scope.contains_key(name) => {
                names.get(&(unit, name.clone(), 1)).copied()
            }
            Expr::Member(module, name) => match module.as_ref() {
                Expr::Name(alias) if !scope.contains_key(alias) => {
                    let owner = self.declarations.units[unit].imports.get(alias).copied();
                    owner.and_then(|owner| {
                        let index = *names.get(&(owner, name.clone(), 1))?;
                        let public = self.declarations.functions[index].public;
                        self.declarations
                            .admits((owner, name, Some(1)), unit, public)
                            .then_some(index)
                    })
                }
                _ => None,
            },
            _ => None,
        };
        let index = found.ok_or_else(|| {
            error("E_THREAD: a thread starts a named function that takes one argument")
        })?;
        let signature = &self.declarations.functions[index];
        if signature.suspends {
            return Err(error(format!(
                "E_THREAD: {} suspends, and a thread has no scheduler to resume it",
                signature.name
            )));
        }
        if signature.owner.is_some()
            || signature.actor.is_some()
            || signature.named_lifetime.is_some()
        {
            return Err(error(
                "E_THREAD: a thread starts a free function that returns an owned value",
            ));
        }
        Ok(index)
    }
    pub(super) fn thread_global(
        &mut self,
        scope: &mut Scope,
        callee: &Expr,
        args: &[Expr],
    ) -> Result<Option<TypedValue>, String> {
        let Expr::Member(receiver, name) = callee else {
            return Ok(None);
        };
        if !matches!(receiver.as_ref(), Expr::Name(alias) if alias == "thread")
            || scope.contains_key("thread")
            || self.declarations.units[self.signature.unit]
                .imports
                .contains_key("thread")
        {
            return Ok(None);
        }
        if name != "create" {
            return Err(error(format!(
                "E_THREAD: unknown operation thread.{name}; a thread is made with thread.create and started with run"
            )));
        }
        if !self.can_suspend() || self.state_guard.is_some() {
            return Err(error(
                "E_THREAD: thread.create needs a susp function, which can wait for the thread",
            ));
        }
        let (options, moved): (Vec<_>, Vec<_>) = args
            .iter()
            .partition(|arg| matches!(arg, Expr::NamedArg(name, _) if name.starts_with("with ")));
        let [named, argument] = moved.as_slice() else {
            return Err(error(
                "E_THREAD: thread.create takes a function and its one argument",
            ));
        };
        let function = self.thread_entry(scope, named)?;
        self.note_function_value(named, function);
        let signature = &self.declarations.functions[function];
        let (parameter, result) = (signature.params[0].ty, signature.result);
        let entry = ThreadEntry {
            function,
            argument: self.declarations.thread_value(parameter)?,
            result: self.declarations.thread_value(result)?,
        };
        let mut operands = vec![
            self.expression_expected(scope, argument, Some(parameter))?
                .expect(parameter, true)?,
        ];
        let mut given = 0;
        for (bit, option, ty) in [(1, NAME, Ty::Text), (2, STACK_SIZE, Ty::Int)] {
            let value = options.iter().find_map(|arg| match arg {
                Expr::NamedArg(name, value) if name == option => Some(value),
                _ => None,
            });
            if let Some(value) = value {
                given |= bit;
                operands.push(
                    self.expression_expected(scope, value, Some(ty))?
                        .expect(ty, false)?,
                );
            }
        }
        let mut entries = self.declarations.thread_entries.borrow_mut();
        let index = entries
            .iter()
            .position(|known| known.function == function)
            .unwrap_or_else(|| {
                entries.push(entry);
                entries.len() - 1
            });
        drop(entries);
        let Ty::Future(payload) = self.declarations.future_type(result) else {
            unreachable!()
        };
        self.uses_nio = true;
        Ok(Some(self.cli_value(
            Ty::Thread(payload),
            CliOp::ThreadCreate(index, given),
            operands,
        )))
    }
    pub(super) fn thread_method(
        &mut self,
        receiver: TypedValue,
        name: &str,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        let (ty, op) = match (receiver.ty, name) {
            (Ty::Thread(payload), "run") => (Ty::ThreadHandle(payload), CliOp::ThreadRun),
            (Ty::ThreadHandle(payload), "join") => {
                let join = NioOp::ThreadJoin(payload);
                (Ty::NioFuture(join), CliOp::Nio(join))
            }
            (Ty::Thread(_), _) => return Err(error("E_THREAD: a created thread only has run")),
            _ => return Err(error("E_THREAD: a thread handle only has join")),
        };
        if !args.is_empty() {
            return Err(error(format!("E_THREAD: {name} takes no arguments")));
        }
        if receiver.access != Access::Own || !self.can_suspend() || self.state_guard.is_some() {
            return Err(error(format!(
                "E_THREAD: {name} needs the owner of the thread"
            )));
        }
        self.uses_nio = true;
        Ok(self.cli_value(ty, op, vec![receiver.value]))
    }
}

#[cfg(test)]
mod tests {
    use super::super::check;

    const DECLARATIONS: &str = r#"
define class Job as pub val int size; end
define class Sink as pub val Channel<int> out; end
define class Helper as
  pub val int n;
  pub double(int by): int { return self.n * by; }
end
fnc work(int n): int { return n; }
fnc weigh(Job job): int { return job.size; }
fnc two(int a, int b): int { return a + b; }
fnc nothing(int n): void { return; }
fnc drain(Sink sink): int { return 0; }
fnc noisy(int n): int { stdio.println("hi"); return n; }
fnc indirect(int n): int { return noisy(n); }
fnc wait(Channel<int> queue): int { return queue.depth; }
susp fnc slow(int n): int { await process.sleep_async(n); return n; }
"#;
    fn checked(body: &str) -> Result<(), String> {
        let source = format!("{DECLARATIONS}pub susp fnc main(): int {{ {body} return 0; }}");
        check(&source, &[])
    }

    #[test]
    fn every_path_that_runs_and_joins_is_accepted() {
        for body in [
            "let w = thread.create(work, 1); let h = w.run(); let n = await h.join();",
            "let n = await thread.create(work, 1).run().join();",
            "let h = thread.create(weigh, new Job(1)).run(); let n = await h.join();",
            "val job = new Job(1); let h = thread.create(weigh, take! job).run(); let n = await h.join();",
            "let h = thread.create(nothing, 1).run(); await h.join();",
            "let h = thread.create(work, 1) with {}.run(); let n = await h.join();",
            "let h = thread.create(work, 1) with { stack_size = 300000; name = \"a\"; }.run(); let n = await h.join();",
            "let h = thread.create(work, 1).run(); if process.unix_ms() > 0 do let n = await h.join(); else let m = await h.join(); fi",
            "let h = thread.create(work, 1).run(); if process.unix_ms() > 0 do throw! new Error(\"x\"); fi let n = await h.join();",
            "let h = thread.create(work, 1).run(); if process.unix_ms() > 0 do return await h.join(); fi let n = await h.join();",
            "let h = thread.create(work, 1).run(); loop { let n = await h.join(); break; }",
            "match trap! thread.create(work, 1).run() over on Ok(h) -> { let n = await h.join(); } on Err(e) -> { return 1; } end",
            "val r = trap! thread.create(work, 1).run(); match r over on Ok(h) -> { let n = await h.join(); } on Err(e) -> { return 1; } end",
        ] {
            assert_eq!(checked(body), Ok(()), "{body}");
        }
    }

    #[test]
    fn a_thread_or_handle_cannot_be_forgotten() {
        for body in [
            "thread.create(work, 1);",
            "let w = thread.create(work, 1);",
            "thread.create(work, 1).run();",
            "let h = thread.create(work, 1).run();",
            "let h = thread.create(work, 1).run(); if process.unix_ms() > 0 do let n = await h.join(); fi",
            "let h = thread.create(work, 1).run(); if process.unix_ms() > 0 do return 1; fi let n = await h.join();",
            "for (let int i = 0; i < 3; set i <- i + 1) { let h = thread.create(work, i).run(); }",
            "for (let int i = 0; i < 3; set i <- i + 1) { let h = thread.create(work, i).run(); if i > 1 do break; fi let n = await h.join(); }",
            "let h = thread.create(work, 1).run(); for (let int i = 0; i < 3; set i <- i + 1) { if i > 1 do let n = await h.join(); break; fi }",
            "let h = thread.create(work, 1).run(); loop { if process.unix_ms() > 0 do let n = await h.join(); break; fi break; }",
            "let h = thread.create(work, 1).run(); try { val a = 1; } catch (e) { let n = await h.join(); }",
            "val r = trap! thread.create(work, 1).run();",
            "trap! thread.create(work, 1).run();",
            "match trap! thread.create(work, 1).run() over on Ok(h) -> { val a = 1; } on Err(e) -> { return 1; } end",
            "match trap! thread.create(work, 1).run() over on Ok(_) -> { val a = 1; } on Err(e) -> { return 1; } end",
            "val r = Some(thread.create(work, 1).run());",
            "val all = Array.of(thread.create(work, 1).run());",
        ] {
            let failure = checked(body).expect_err(body);
            assert!(failure.contains("E_THREAD"), "{body}: {failure}");
        }
    }

    #[test]
    fn a_handle_has_one_owner_and_one_join() {
        for (body, reason) in [
            (
                "let h = thread.create(work, 1).run(); let n = await h.join(); let m = await h.join();",
                "E_MOVED",
            ),
            (
                "let w = thread.create(work, 1); let h = w.run(); let g = w.run(); let n = await h.join(); let m = await g.join();",
                "E_MOVED",
            ),
            (
                "let h = thread.create(work, 1).run(); let g = h; let n = await g.join();",
                "E_",
            ),
            (
                "let h = thread.create(work, 1).run(); let pending = h.join(); let n = await pending;",
                "E_NOMINAL_SOURCE",
            ),
            (
                "let h = thread.create(work, 1).run(); h.join();",
                "E_NOMINAL_SOURCE",
            ),
            (
                "let h = thread.create(work, 1).run(); val t = async: int { return await h.join(); }; let n = await t;",
                "E_NOMINAL_SOURCE",
            ),
        ] {
            let failure = checked(body).expect_err(body);
            assert!(failure.contains(reason), "{body}: {failure}");
        }
    }

    #[test]
    fn only_a_plain_function_and_plain_values_go_to_a_thread() {
        for (body, reason) in [
            (
                "let n = await thread.spawn(work, 1).join();",
                "unknown operation thread.spawn",
            ),
            (
                "let n = await thread.create(work).run().join();",
                "one argument",
            ),
            (
                "let n = await thread.create(two, 1).run().join();",
                "one argument",
            ),
            (
                "let n = await thread.create(missing, 1).run().join();",
                "one argument",
            ),
            (
                "let n = await thread.create(|n| -> n, 1).run().join();",
                "one argument",
            ),
            (
                "let n = await thread.create(slow, 1).run().join();",
                "slow suspends",
            ),
            (
                "let n = await thread.create(work, \"a\").run().join();",
                "type mismatch",
            ),
            (
                "val job = new Job(1); let n = await thread.create(weigh, job).run().join();",
                "E_BORROW",
            ),
            (
                "val job = new Job(1); let n = await thread.create(weigh, take! job).run().join(); let m = job.size;",
                "E_MOVED",
            ),
            (
                "val queue = Channel<int>.bounded(1); let n = await thread.create(wait, queue).run().join();",
                "only int, double, bool, string",
            ),
            (
                "val queue = Channel<int>.bounded(1); let n = await thread.create(drain, new Sink(queue)).run().join();",
                "only int, double, bool, string",
            ),
            (
                "let n = await thread.create(noisy, 1).run().join();",
                "stdio output in noisy",
            ),
            (
                "let n = await thread.create(indirect, 1).run().join();",
                "stdio output in noisy",
            ),
            (
                "let n = await thread.create(work, 1).start().join();",
                "only has run",
            ),
            (
                "let n = await thread.create(work, 1).run().wait();",
                "only has join",
            ),
        ] {
            let failure = checked(body).expect_err(body);
            assert!(failure.contains(reason), "{body}: {failure}");
        }
        let plain = format!(
            "{DECLARATIONS}pub fnc main(): int {{ let w = thread.create(work, 1); return 0; }}"
        );
        let failure = check(&plain, &[]).unwrap_err();
        assert!(failure.contains("needs a susp function"), "{failure}");
    }

    #[test]
    fn options_are_checked() {
        for (options, reason) in [
            ("{ colour = 1; }", "unknown thread option colour"),
            ("{ name = \"a\"; name = \"b\"; }", "name is repeated"),
            ("{ name = 1; }", "type mismatch"),
            ("{ stack_size = \"big\"; }", "type mismatch"),
            ("{ stack_size: 4 }", "expected ="),
            ("{ stack_size = 4 }", "expected ;"),
        ] {
            let body = format!("let n = await thread.create(work, 1) with {options}.run().join();");
            let failure = checked(&body).expect_err(&body);
            assert!(failure.contains(reason), "{body}: {failure}");
        }
        // No spelling reaches the options except the clause.
        let failure =
            checked("let n = await thread.create(work, 1, name: \"a\").run().join();").unwrap_err();
        assert!(failure.contains("one argument"), "{failure}");
    }
}
