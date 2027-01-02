//! Typed directional process, file and SQLite provider operations. Provider
//! names come from authenticated compiler-owned namespace imports.
use super::*;

pub(crate) const IO_ERROR_SCHEMA: i64 = (1 << 25) + 1;
pub(crate) const DB_ERROR_SCHEMA: i64 = (1 << 25) + 2;
pub(crate) const SELECT_RESULT_SCHEMA: i64 = (1 << 25) + 3;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Provider {
    Fs,
    Sqlite,
    HttpClient,
    Stream,
    Rx,
    Flow,
}
impl Provider {
    /// Whether its unit is a file of the library, and the compiler only adds to it.
    pub(super) fn has_source(self) -> bool {
        matches!(self, Self::Fs | Self::HttpClient | Self::Stream)
    }
    pub(super) fn ty(self, name: &str) -> Option<Ty> {
        match (self, name) {
            (Self::Fs, "TextTail") => Some(Ty::TextTail),
            (Self::HttpClient, "HttpBodyStream") => Some(Ty::HttpClientBody),
            (Self::Sqlite, "Connection") => Some(Ty::SqliteConnection),
            (Self::Sqlite, "Statement") => Some(Ty::SqliteStatement),
            (Self::Sqlite, "DbError") => Some(Ty::DbError),
            _ => None,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) enum CliOp {
    Bytes(BytesOp, u64),
    ByteOptionNew(i64),
    ByteOptionTake(i64),
    ByteOptionSet(i64),
    Nio(NioOp),
    /// Whether an environment variable is set, as a number.
    EnvState,
    /// Its value, and the empty string if there is none.
    EnvText,
    /// The entry function, and which options are given: 1 name, 2 stack size.
    ThreadCreate(usize, i64),
    ThreadRun,
    ThreadRunResult(i64),
    ArgsCount,
    Arg,
    Stdin,
    TailOpen(i64),
    TailInitialCount,
    TailInitialAt,
    TailInitialRelease,
    TailClose(i64),
    Plan,
    PlanClose,
    Read(i64, i64),
    TryRead(i64, i64, i64),
    Select(i64, i64),
    Write(i64, bool),
    SqliteOpen(i64),
    Prepare(i64),
    BindText(i64),
    Step(i64),
    ColumnText(i64),
    StatementClose(i64),
    ConnectionClose(i64),
    ActorSpawn(usize, SupervisorSelection),
    ActorSpawnV2(usize, SupervisorSelection),
    ActorAwaitSpawn,
    ActorRequest,
    ActorRequestV2(usize),
    ActorAwaitRequest(i64),
    ActorAwaitRequestV2(i64),
    ActorStageReply(i64),
    ActorStageReplyV2(i64),
    ActorStop,
    ActorAwaitDone,
    TaskAwait,
    /// Of a handle whose type says that it is a task, or of a Future.
    TaskCancel(bool),
    TaskDiscard,
    /// The task is stored in another value, and comes back.
    TaskKeep,
    TaskScopeOpen,
    /// The scope and how its body ended. Only the last cleanup of a scope.
    TaskScopeClose,
    ActorStateGet(usize, i64, bool),
    ActorStateSet(usize, i64),
    ActorScalarStateSet(usize),
    ChannelRead,
    ChannelWrite,
    ChannelTryWrite(i64),
    ChannelTryRead(i64),
    ChannelTryReadResult(i64, i64),
    /// `nb readch` and `nb writech`. Each gives the handle that `TaskAwait` takes.
    /// Of a list of Futures, or of one.
    FutureWatch(bool),
    FutureState,
    EndCancelled,
    ChannelIsClosed,
    ChannelStartRead,
    ChannelStartWrite,
    ChannelDepth,
    ChannelClose,
    StreamSubscribe,
    StreamRequest(i64),
    StreamNext(i64, i64),
    StreamClose,
    PipeSpawn(usize, i64, SupervisorSelection),
    PipeAwaitDone(i64),
    PipeEmit,
    /// Spawns and sends end with their statement, if the source has a plan.
    MailSpawn(usize, SupervisorSelection, Option<u32>, Option<u32>),
    /// The actor, the position of the message in its mail type, and the schema.
    MailSend(usize, usize, i64, Option<u32>),
    /// A message that waits for its answer: the actor type, the message and the
    /// statement. Two more operands than a send with a time limit, one without.
    MailRequest(usize, usize, Option<u32>),
    /// The answer of the receive that runs: the actor type, the message and the
    /// schema of the result.
    MailReply(usize, usize, i64),
    MailReserve(usize),
    /// Whether this start hook follows a restart, and whether its state
    /// writes then outlive the stored state.
    MailRestarted,
    MailStart(Option<u32>),
    MailSlotDrop,
    MailTargets,
    MailBroadcast(Option<u32>),
    MailReport,
    /// An output of the message for the host: 1 int, 2 bool, 3 String.
    MailOutput(i64),
    MailStateGet(usize),
    MailStateSet(usize),
    /// Array of the running actor by position, and how many arrays from there
    /// the loan may write.
    MailStateArray(usize, usize),
    /// Moves the elements of an array into the actor's own.
    MailStateAssign(usize),
}
impl Ty {
    pub(super) fn cli_receiver(self) -> bool {
        matches!(
            self,
            Self::TextTail | Self::SqliteConnection | Self::SqliteStatement | Self::SelectPlan
        )
    }
}
impl Checker<'_> {
    pub(super) fn lower_try_write_match(
        &mut self,
        scope: &mut Scope,
        target: &Expr,
        arms: &[(i64, Option<String>, Vec<Stmt>)],
    ) -> Result<(Vec<Instruction>, bool), String> {
        if arms.iter().any(|(tag, _, _)| *tag >= mail::RESULT_OK) {
            return self.result_match(scope, target, arms);
        }
        let receipt = if let Expr::Name(name) = target {
            self.consume(scope, name)?
        } else {
            self.expression(scope, target)?
        };
        if matches!(receipt.ty, Ty::Enum(_) | Ty::Data(_)) {
            return self.outcome_enum(scope, receipt, arms);
        }
        let Ty::TryWrite(id) = receipt.ty else {
            return Err(error("immediate write match requires TryWriteResult"));
        };
        if receipt.access != Access::Own || arms.len() != 3 {
            return Err(error(
                "immediate write result needs exhaustive owning match",
            ));
        }
        if self.locals >= MAX_LOCALS {
            return Err(error("immediate write result local limit"));
        }
        let local = self.locals;
        self.locals += 1;
        self.local_types.push(receipt.ty);
        let class = (Declarations::try_write_schema(id) - 1) as usize;
        let payload_ty = self.declarations.channel_types.borrow()[id];
        let mut code = vec![Instruction::Let(local, receipt.value)];
        let mut chain = vec![Instruction::Panic(Value::Text(
            "invalid immediate write outcome".into(),
        ))];
        let mut seen = HashSet::new();
        let mut all_terminate = true;
        let mut continuing: Option<Scope> = None;
        let reply_before = self.claimed_http;
        let mut continuing_reply = false;
        for (tag, payload, body) in arms.iter().rev() {
            if !matches!(tag, 1..=3) || !seen.insert(*tag) || (*tag == 1) != payload.is_none() {
                return Err(error("duplicate or malformed immediate write result arm"));
            }
            self.claimed_http = reply_before;
            let mut arm_scope = scope.clone();
            let mut selected = vec![];
            if let Some(name) = payload
                && name != "_"
            {
                let index = self.bind(
                    &mut arm_scope,
                    name.clone(),
                    payload_ty,
                    if payload_ty.owner() {
                        Access::Own
                    } else {
                        Access::Copy
                    },
                    BindingFlavor::MutableValue,
                    None,
                )?;
                selected.push(Instruction::Let(
                    index,
                    Value::Field(class, 1, Box::new(Value::Local(local))),
                ));
            }
            let taken = self.state_taken.clone();
            let (body, returned) = self.arm(&mut arm_scope, body)?;
            if !returned && self.state_taken != taken {
                return Err(error(
                    "critical state take must agree on every continuing branch",
                ));
            }
            self.state_taken = taken;
            selected.extend(body);
            all_terminate &= returned;
            if !returned {
                continuing_reply |= self.claimed_http;
                if let Some(previous) = &mut continuing {
                    self.check_request_join(scope, previous, &arm_scope)?;
                    for (name, binding) in scope.iter() {
                        if self.declarations.holds_unsent(binding.ty)
                            && previous[name].moved != arm_scope[name].moved
                        {
                            return Err(error(
                                "immediate write outcomes must be consumed on each continuing match arm",
                            ));
                        }
                    }
                    Self::merge_moves(previous, &arm_scope);
                } else {
                    continuing = Some(arm_scope);
                }
            }
            let selected_tag = Value::Binary(
                Binary::Eq,
                Box::new(Value::Field(class, 0, Box::new(Value::Local(local)))),
                Box::new(Value::Int(*tag)),
            );
            chain = vec![Instruction::If(selected_tag, selected, chain)];
        }
        self.claimed_http = continuing_reply;
        if let Some(continuing) = &continuing {
            Self::merge_moves(scope, continuing);
        }
        code.extend(chain);
        Ok((code, all_terminate))
    }
    pub(super) fn cli_try_channel_write(
        &mut self,
        scope: &mut Scope,
        channel: &Expr,
        payload: &Expr,
    ) -> Result<TypedValue, String> {
        if self.state_guard.is_some() {
            return Err(error("immediate write outside critical guard"));
        }
        let channel = self.expression(scope, channel)?;
        let Ty::Channel(id) = channel.ty else {
            return Err(error("try writech requires Channel"));
        };
        let ty = self.declarations.channel_types.borrow()[id];
        let payload = self
            .expression_expected(scope, payload, Some(ty))?
            .expect(ty, ty.owner())?;
        self.uses_channel_probe = true;
        Ok(self.cli_value(
            Ty::TryWrite(id),
            CliOp::ChannelTryWrite(Declarations::try_write_schema(id)),
            vec![channel.value, payload],
        ))
    }
    pub(super) fn cli_channel_depth(&mut self, channel: TypedValue) -> Result<TypedValue, String> {
        if self.state_guard.is_some() {
            return Err(error("channel depth outside critical guard"));
        }
        self.uses_channel_probe = true;
        Ok(self.cli_value(Ty::Int, CliOp::ChannelDepth, vec![channel.value]))
    }
    pub(super) fn cli_channel_close(
        &mut self,
        channel: TypedValue,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        if self.state_guard.is_some() || !args.is_empty() {
            return Err(error(
                "Channel.close requires no arguments outside critical guard",
            ));
        }
        self.uses_channel_probe = true;
        Ok(self.cli_value(Ty::Void, CliOp::ChannelClose, vec![channel.value]))
    }
    pub(super) fn cli_value(&mut self, ty: Ty, op: CliOp, args: Vec<Value>) -> TypedValue {
        self.uses_cli = true;
        self.uses_text = true;
        if op == CliOp::TailInitialAt {
            self.tail_initial_reads += 1;
        }
        let value = Value::Cli(op, args);
        if ty.owner() {
            TypedValue::owned(ty, value)
        } else {
            TypedValue::plain(ty, value)
        }
    }
    pub(super) fn cli_line_type(&self) -> (Ty, i64, i64) {
        let option = self.declarations.option_type(Ty::Text);
        let result = self.declarations.result_type(option, Ty::IoError);
        (
            result,
            Declarations::sum_schema(result).unwrap(),
            Declarations::sum_schema(option).unwrap(),
        )
    }
    fn result(&self, ty: Ty, error: Ty) -> (Ty, i64) {
        let result = self.declarations.result_type(ty, error);
        (result, Declarations::sum_schema(result).unwrap())
    }
    fn cli_provider(&self, alias: &str) -> Option<Provider> {
        let unit = *self.declarations.units[self.signature.unit]
            .imports
            .get(alias)?;
        self.declarations.units[unit].provider
    }
    pub(super) fn cli_args(
        &mut self,
        scope: &mut Scope,
        args: &[Expr],
        types: &[Ty],
    ) -> Result<Vec<Value>, String> {
        if args.len() != types.len() {
            return Err(error("provider operation arity"));
        }
        args.iter()
            .zip(types)
            .map(|(arg, ty)| {
                self.expression_expected(scope, arg, Some(*ty))?
                    .expect(*ty, false)
            })
            .collect()
    }
    fn cli_stream(&mut self, scope: &mut Scope, stream: &Expr) -> Result<Value, String> {
        let stream = self.expression(scope, stream)?;
        if !matches!(stream.ty, Ty::TextTail | Ty::LineStream) {
            return Err(error("read requires text line stream"));
        }
        Ok(stream.value)
    }
    pub(super) fn cli_write_channel(
        &mut self,
        scope: &mut Scope,
        channel: &Expr,
        value: &Expr,
    ) -> Result<TypedValue, String> {
        if !self.can_suspend() || self.state_guard.is_some() {
            return Err(error("writech requires suspendable channel owner"));
        }
        let channel = self.expression(scope, channel)?;
        let Ty::Channel(id) = channel.ty else {
            return Err(error("writech requires Channel"));
        };
        let ty = self.declarations.channel_types.borrow()[id];
        let value = self
            .expression_expected(scope, value, Some(ty))?
            .expect(ty, ty.owner())?;
        self.expire_local_loans(scope)?;
        let pending = self.cli_value(Ty::Void, CliOp::ChannelWrite, vec![channel.value, value]);
        Ok(TypedValue::plain(
            Ty::Void,
            Value::Await(Ty::Void, Box::new(pending.value)),
        ))
    }
    pub(super) fn cli_channel_new(
        &mut self,
        scope: &mut Scope,
        ty: &TypeSyntax,
        capacity: &Expr,
    ) -> Result<TypedValue, String> {
        let ty = self.declarations.resolve_type(self.signature.unit, ty)?;
        let Ty::Channel(id) = ty else {
            return Err(error("Channel type expected"));
        };
        let payload = self.declarations.channel_types.borrow()[id];
        let layout = self.declarations.task_value_layout(payload)?;
        let capacity = self.expression(scope, capacity)?.expect(Ty::Int, false)?;
        self.uses_cli = true;
        Ok(TypedValue::plain(
            ty,
            Value::ChannelNew(layout, Box::new(capacity)),
        ))
    }
    pub(super) fn cli_try_read(
        &mut self,
        scope: &mut Scope,
        stream: &Expr,
    ) -> Result<TypedValue, String> {
        if self.state_guard.is_some() {
            return Err(error("checked read outside critical guard"));
        }
        let stream = self.expression(scope, stream)?;
        if let Ty::Channel(id) = stream.ty {
            let ty = self
                .declarations
                .option_type(self.declarations.channel_types.borrow()[id]);
            self.uses_channel_probe = true;
            return Ok(self.cli_value(
                ty,
                CliOp::ChannelTryRead(Declarations::sum_schema(ty).unwrap()),
                vec![stream.value],
            ));
        }
        if !matches!(stream.ty, Ty::LineStream | Ty::TextTail) {
            return Err(error("try readch requires stream or channel"));
        }
        let stream = stream.value;
        let (line, result, option) = self.cli_line_type();
        let ty = self.declarations.option_type(line);
        let outer = Declarations::sum_schema(ty).unwrap();
        Ok(self.cli_value(ty, CliOp::TryRead(result, option, outer), vec![stream]))
    }
    pub(super) fn cli_read(
        &mut self,
        scope: &mut Scope,
        stream: &Expr,
    ) -> Result<TypedValue, String> {
        if !self.can_suspend() || self.state_guard.is_some() {
            return Err(error("readch requires suspendable callable"));
        }
        self.channel_reads += 1;
        let stream = self.expression(scope, stream)?;
        self.expire_local_loans(scope)?;
        if let Ty::Channel(id) = stream.ty {
            let ty = self.declarations.channel_types.borrow()[id];
            let value = self.cli_value(ty, CliOp::ChannelRead, vec![stream.value]);
            let awaited = Value::Await(ty, Box::new(value.value));
            return Ok(if ty.owner() {
                TypedValue::owned(ty, awaited)
            } else {
                TypedValue::plain(ty, awaited)
            });
        }
        if !matches!(stream.ty, Ty::TextTail | Ty::LineStream) {
            return Err(error("readch requires stream or channel"));
        }
        let stream = stream.value;
        let (ty, result, option) = self.cli_line_type();
        let pending = self.cli_value(ty, CliOp::Read(result, option), vec![stream]);
        Ok(TypedValue::owned(
            ty,
            Value::Await(ty, Box::new(pending.value)),
        ))
    }
    pub(super) fn cli_select_plan(
        &mut self,
        scope: &mut Scope,
        plan: &Expr,
    ) -> Result<TypedValue, String> {
        if !self.can_suspend() || self.state_guard.is_some() {
            return Err(error("await select requires suspendable callable"));
        }
        let plan = self
            .expression(scope, plan)?
            .expect(Ty::SelectPlan, false)?;
        self.expire_local_loans(scope)?;
        self.channel_reads += 1;
        let (_, result, option) = self.cli_line_type();
        let pending = self.cli_value(Ty::SelectResult, CliOp::Select(result, option), vec![plan]);
        Ok(TypedValue::owned(
            Ty::SelectResult,
            Value::Await(Ty::SelectResult, Box::new(pending.value)),
        ))
    }
    pub(super) fn cli_select_static(
        &mut self,
        scope: &mut Scope,
        ty: &TypeSyntax,
        arms: &[SelectArmSyntax],
    ) -> Result<TypedValue, String> {
        if !self.can_suspend() || self.state_guard.is_some() {
            return Err(error("await select requires suspendable callable"));
        }
        let ty = self.declarations.resolve_type(self.signature.unit, ty)?;
        let (line, result, option) = self.cli_line_type();
        let mut streams = Vec::new();
        let mut payloads = Vec::new();
        let mut mixed = false;
        for arm in arms {
            let endpoint = self.expression(scope, &arm.endpoint)?;
            let (kind, payload) = if arm.future {
                match endpoint.ty {
                    Ty::TaskReady(id) | Ty::Future(id) => {
                        (3, self.declarations.future_types.borrow()[id])
                    }
                    _ => return Err(error("select await requires owned task result receipt")),
                }
            } else {
                match endpoint.ty {
                    Ty::LineStream | Ty::TextTail => (1, line),
                    Ty::Channel(id) => (2, self.declarations.channel_types.borrow()[id]),
                    _ => return Err(error("select read requires stream or channel")),
                }
            };
            if kind != 1 {
                mixed = true;
            }
            if let Some(annotation) = &arm.annotation
                && self
                    .declarations
                    .resolve_type(self.signature.unit, annotation)?
                    != payload
            {
                return Err(error("select arm payload annotation mismatch"));
            }
            streams.push((kind, endpoint.value));
            payloads.push(payload);
        }
        self.expire_local_loans(scope)?;
        self.channel_reads += 1;
        let mut selected = Vec::new();
        let mut moved = scope.clone();
        self.temporary_loans.clear();
        self.temporary_field_loans.clear();
        self.temporary_exclusive.clear();
        for (arm, payload) in arms.iter().zip(payloads) {
            let mut arm_scope = scope.clone();
            let local = self.bind(
                &mut arm_scope,
                arm.binding.clone(),
                payload,
                if payload.owner() {
                    Access::Own
                } else {
                    Access::Copy
                },
                BindingFlavor::Read,
                None,
            )?;
            let value = self
                .expression_expected(&mut arm_scope, &arm.arm, Some(ty))?
                .expect(ty, ty.owner())?;
            selected.push((local, value));
            Self::merge_moves(&mut moved, &arm_scope);
            self.temporary_loans.clear();
            self.temporary_field_loans.clear();
            self.temporary_exclusive.clear();
        }
        Self::merge_moves(scope, &moved);
        self.uses_cli = true;
        self.uses_text = true;
        let value = if mixed {
            Value::CliMixedSelect(streams, selected, result, option)
        } else {
            Value::CliStaticSelect(
                result,
                option,
                streams.into_iter().map(|(_, v)| v).collect(),
                selected,
            )
        };
        Ok(if ty.owner() {
            TypedValue::owned(ty, value)
        } else {
            TypedValue::plain(ty, value)
        })
    }
    pub(super) fn cli_global(
        &mut self,
        scope: &mut Scope,
        callee: &Expr,
        args: &[Expr],
    ) -> Result<Option<TypedValue>, String> {
        let Expr::Member(receiver, name) = callee else {
            return Ok(None);
        };
        if let Expr::Name(alias) = receiver.as_ref() {
            if alias == "process" && matches!(name.as_str(), "args_count" | "arg") {
                let (ty, op, params): (_, _, &[_]) = if name == "args_count" {
                    (Ty::Int, CliOp::ArgsCount, &[])
                } else {
                    (Ty::Text, CliOp::Arg, &[Ty::Int])
                };
                let args = self.cli_args(scope, args, params)?;
                return Ok(Some(self.cli_value(ty, op, args)));
            }
            if alias == "SelectCase" && name == "read" {
                let [stream] = args else {
                    return Err(error("SelectCase.read arity"));
                };
                let stream = self.cli_stream(scope, stream)?;
                self.uses_cli = true;
                return Ok(Some(TypedValue::plain(Ty::SelectCase, stream)));
            }
            if alias == "SelectPlan" && name == "from_list" {
                let [Expr::List(cases)] = args else {
                    return Err(error("SelectPlan.from_list requires descriptor list"));
                };
                if cases.is_empty() || cases.len() > 32 {
                    return Err(error("select plan count"));
                }
                let mut cases_out = Vec::new();
                for case in cases {
                    cases_out.push(
                        self.expression(scope, case)?
                            .expect(Ty::SelectCase, false)?,
                    );
                }
                return Ok(Some(self.cli_value(Ty::SelectPlan, CliOp::Plan, cases_out)));
            }
            if let Some(provider) = self
                .cli_provider(alias)
                .filter(|provider| *provider != Provider::HttpClient)
            {
                let (ty, op, params): (_, _, &[_]) = match (provider, name.as_str()) {
                    (Provider::Fs, "open_text_tail") => {
                        let (ty, schema) = self.result(Ty::TextTail, Ty::IoError);
                        (ty, CliOp::TailOpen(schema), &[Ty::Text, Ty::Int])
                    }
                    (Provider::Sqlite, "open_readonly") => {
                        let (ty, schema) = self.result(Ty::SqliteConnection, Ty::DbError);
                        (ty, CliOp::SqliteOpen(schema), &[Ty::Text])
                    }
                    _ if provider.has_source() => return Ok(None),
                    _ => return Err(error("unknown imported provider operation")),
                };
                let args = self.cli_args(scope, args, params)?;
                return Ok(Some(self.cli_value(ty, op, args)));
            }
        }
        if let Expr::Member(outer, endpoint) = receiver.as_ref()
            && matches!(outer.as_ref(), Expr::Name(alias) if alias == "stdio")
        {
            let channel = match endpoint.as_str() {
                "out" | "stdout" => 1,
                "err" | "stderr" => 2,
                "meta" => 3,
                _ => return Err(error("write requires directional output endpoint")),
            };
            if self.state_guard.is_some() {
                return Err(error("output cannot park in critical state loan"));
            }
            let newline = match name.as_str() {
                "write_line" => true,
                "write" => false,
                _ => return Err(error("output endpoint operation")),
            };
            let [arg] = args else {
                return Err(error("provider operation arity"));
            };
            let text = self.displayed(scope, arg)?;
            return Ok(Some(self.cli_value(
                Ty::Void,
                CliOp::Write(channel, newline),
                vec![text],
            )));
        }
        Ok(None)
    }
    pub(super) fn cli_method(
        &mut self,
        scope: &mut Scope,
        mut receiver: TypedValue,
        name: &str,
        args: &[Expr],
        previous_reads: &HashSet<usize>,
    ) -> Result<TypedValue, String> {
        let io = || Ty::IoError;
        let (ty, op, params, write): (_, _, &[_], _) = match (receiver.ty, name) {
            (Ty::TextTail, "initial_count") => (Ty::Int, CliOp::TailInitialCount, &[], false),
            (Ty::TextTail, "initial_at") => (Ty::Text, CliOp::TailInitialAt, &[Ty::Int], false),
            (Ty::TextTail, "release_initial") => (Ty::Void, CliOp::TailInitialRelease, &[], true),
            (Ty::TextTail, "close") => {
                let (ty, schema) = self.result(Ty::Bool, io());
                (ty, CliOp::TailClose(schema), &[], true)
            }
            (Ty::SelectPlan, "close") => (Ty::Void, CliOp::PlanClose, &[], true),
            (Ty::SqliteConnection, "prepare") => {
                let (ty, schema) = self.result(Ty::SqliteStatement, Ty::DbError);
                (ty, CliOp::Prepare(schema), &[Ty::Text], true)
            }
            (Ty::SqliteConnection, "close") => {
                let (ty, schema) = self.result(Ty::Bool, Ty::DbError);
                (ty, CliOp::ConnectionClose(schema), &[], true)
            }
            (Ty::SqliteStatement, "bind_text") => {
                let (ty, schema) = self.result(Ty::Bool, Ty::DbError);
                (ty, CliOp::BindText(schema), &[Ty::Int, Ty::Text], true)
            }
            (Ty::SqliteStatement, "step") => {
                let (ty, schema) = self.result(Ty::Bool, Ty::DbError);
                (ty, CliOp::Step(schema), &[], true)
            }
            (Ty::SqliteStatement, "column_text") => {
                let (ty, schema) = self.result(Ty::Text, Ty::DbError);
                (ty, CliOp::ColumnText(schema), &[Ty::Int], false)
            }
            (Ty::SqliteStatement, "close") => {
                let (ty, schema) = self.result(Ty::Bool, Ty::DbError);
                (ty, CliOp::StatementClose(schema), &[], true)
            }
            _ => return Err(error(format!("unknown provider method {name}"))),
        };
        let args = self.cli_args(scope, args, params)?;
        if write {
            receiver = self.acquire_write(scope, receiver, previous_reads)?;
        }
        let mut operands = vec![receiver.value];
        operands.extend(args);
        Ok(self.cli_value(ty, op, operands))
    }
}

// Each admitted snapshot row starts a fresh ephemeral generation. Reject a
// String or an object that escapes through a loop-carried local or a field;
// owned record/array publication must use its typed retained-storage path.
pub(super) fn rebinds_outer_text(
    code: &[Instruction],
    local_start: usize,
    local_types: &[Ty],
) -> bool {
    code.iter().any(|instruction| match instruction {
        Instruction::Set(index, _) => {
            let ty = local_types[*index];
            *index < local_start
                && (matches!(ty, Ty::Text | Ty::Data(_)) || (ty.owner() && ty != Ty::Bytes))
        }
        // An exchange (`true`) stores an object that it already had.
        Instruction::SetField(_, _, ty, _, _, false) => ty.owner() && !matches!(ty, Ty::Array(_)),
        Instruction::If(_, yes, no) | Instruction::Try(yes, _, no) => {
            rebinds_outer_text(yes, local_start, local_types)
                || rebinds_outer_text(no, local_start, local_types)
        }
        Instruction::Protect(body, _, _, cleanup, _) => {
            rebinds_outer_text(body, local_start, local_types)
                || rebinds_outer_text(cleanup, local_start, local_types)
        }
        Instruction::For(init, _, step, body, _) => {
            rebinds_outer_text(init, local_start, local_types)
                || rebinds_outer_text(step, local_start, local_types)
                || rebinds_outer_text(body, local_start, local_types)
        }
        Instruction::ForEach(_, _, _, _, body) | Instruction::Loop(body, _) => {
            rebinds_outer_text(body, local_start, local_types)
        }
        _ => false,
    })
}
