//! Cold typed stream/observable plans, owned through one terminal subscriber.
//! Stages compile source callbacks; no provider knows an application schema.
use super::*;
#[derive(Clone, Copy, Eq, PartialEq)]
enum StreamKind {
    Functional,
    Rx,
}
#[derive(Clone)]
pub(crate) struct StreamStage {
    pub(crate) local: usize,
    pub(crate) expression: Value,
    pub(crate) filter: bool,
}
pub(super) struct StreamPlan {
    kind: StreamKind,
    payload: Ty,
    stages: Vec<StreamStage>,
    max_bytes: i64,
}
pub(super) struct PipePlan {
    source: Value,
    payload: Ty,
    actors: Vec<Value>,
    capacities: Vec<i64>,
    explicit_buffer: bool,
}
impl Checker<'_> {
    pub(super) fn pipe_mail_member(
        &mut self,
        scope: &mut Scope,
        receiver: &Expr,
        name: &str,
        take: bool,
    ) -> Result<Option<TypedValue>, String> {
        let Some(actor) = self.signature.actor else {
            return Ok(None);
        };
        let Some(pipe) = &self.declarations.actors[actor].pipe else {
            return Ok(None);
        };
        let Expr::Name(local) = receiver else {
            return Ok(None);
        };
        let Ok(binding) = Self::local(scope, local) else {
            return Ok(None);
        };
        if binding.index != 0 || !matches!(binding.ty, Ty::GenericMail(_) | Ty::ActorMailString) {
            return Ok(None);
        };
        if name != "value" || binding.moved_fields.contains(&1) {
            return Err(error("invalid or moved emitting actor mail projection"));
        }
        let value = Value::Field(
            (MAIL_SCHEMA - 1) as usize,
            1,
            Box::new(Value::Local(binding.index)),
        );
        if take {
            if !pipe.input.owner()
                || self.temporary_loans.contains(&binding.index)
                || scope.values().any(|b| b.borrows(binding.index))
            {
                return Err(error("mail projection requires an unloaned owner"));
            }
            scope.get_mut(local).unwrap().moved_fields.insert(1);
            self.record_exceptional_ownership(scope);
            return Ok(Some(TypedValue::owned(pipe.input, value)));
        }
        let mut value = TypedValue::borrowed(pipe.input, value);
        if pipe.input.owner() {
            value.root = Some(binding.index);
            value.place = Some(binding.index);
            self.temporary_loans.insert(binding.index);
        }
        Ok(Some(value))
    }
    pub(super) fn pipe_emit(
        &mut self,
        scope: &mut Scope,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        let actor = self
            .signature
            .actor
            .ok_or_else(|| error("emit requires emitting actor receive"))?;
        let output = self.declarations.actors[actor]
            .pipe
            .as_ref()
            .ok_or_else(|| error("emit requires declared emits contract"))?
            .output;
        if !self.can_suspend()
            || self.state_guard.is_some()
            || self.signature.name != format!("$actor_{actor}")
        {
            return Err(error(
                "emit requires suspendable receive outside state guard",
            ));
        }
        let [arg] = args else {
            return Err(error("emit arity"));
        };
        let value = self
            .expression_expected(scope, arg, Some(output))?
            .expect(output, output.owner())?;
        let mail = Value::Field((MAIL_SCHEMA - 1) as usize, 0, Box::new(Value::Local(0)));
        Ok(self.cli_value(Ty::PipeEmitFuture, CliOp::PipeEmit, vec![mail, value]))
    }
    pub(super) fn actor_pipe_graph(
        &mut self,
        scope: &mut Scope,
        left: &Expr,
        right: &Expr,
    ) -> Result<TypedValue, String> {
        // The plan is compiler-only metadata for one connected expression.
        // It cannot move through a local or defer effects from a partial graph.
        if !matches!(left,Expr::Binary(op,..) if op=="pipe") && !matches!(left, Expr::Call(..)) {
            return Err(error(
                "actor pipe requires a connected cold source expression",
            ));
        }
        let source = self.stream_owner(scope, left)?;
        let mut plan = match source.ty {
            Ty::StreamPlan(id) => {
                let cold = self.stream_plans[id]
                    .take()
                    .ok_or_else(|| error("pipe source consumed"))?;
                if cold.kind != StreamKind::Functional
                    || cold.payload != Ty::Text
                    || !cold.stages.is_empty()
                {
                    return Err(error("actor graph requires cold text source"));
                }
                PipePlan {
                    source: source.value,
                    payload: Ty::Text,
                    actors: vec![],
                    capacities: vec![1],
                    explicit_buffer: false,
                }
            }
            Ty::PipePlan(id) => self.pipe_plans[id]
                .take()
                .ok_or_else(|| error("pipe plan consumed"))?,
            _ => return Err(error("invalid actor pipe source")),
        };
        if Self::stdout_endpoint(right) {
            if plan.actors.is_empty() || plan.payload != Ty::Text || plan.explicit_buffer {
                return Err(error(
                    "pipe sink requires text stage and no trailing buffer",
                ));
            }
            let result = self.declarations.result_type(Ty::PipeGraph, Ty::PipeError);
            return Ok(TypedValue::owned(
                result,
                Value::PipeOpen(
                    Box::new(plan.source),
                    plan.actors,
                    plan.capacities,
                    Declarations::sum_schema(result).unwrap(),
                ),
            ));
        }
        if let Expr::PipeBuffer(ty, capacity) = right {
            let ty = self.declarations.resolve_type(self.signature.unit, ty)?;
            let Expr::Int(capacity) = capacity.as_ref() else {
                return Err(error("bounded pipe capacity must be a static integer"));
            };
            if plan.explicit_buffer
                || plan.actors.is_empty()
                || ty != plan.payload
                || !(1..=1024).contains(capacity)
            {
                return Err(error("invalid typed pipe buffer"));
            }
            *plan.capacities.last_mut().unwrap() = *capacity;
            plan.explicit_buffer = true;
        } else {
            if !matches!(right, Expr::Name(_)) {
                return Err(error(
                    "pipe stage requires a checked actor reference binding",
                ));
            }
            let actor = self.expression(scope, right)?;
            let Ty::ActorRef(id) = actor.ty else {
                return Err(error("pipe stage requires ActorRef"));
            };
            let stage = self.declarations.actors[id]
                .pipe
                .as_ref()
                .ok_or_else(|| error("request actor cannot connect to emitting pipe"))?;
            if stage.input != plan.payload || plan.actors.len() >= 32 {
                return Err(error("actor pipe payload type or stage bound mismatch"));
            }
            plan.payload = stage.output;
            plan.actors.push(actor.value);
            plan.capacities.push(1);
            plan.explicit_buffer = false;
        }
        let id = self.pipe_plans.len();
        self.pipe_plans.push(Some(plan));
        Ok(TypedValue::owned(Ty::PipePlan(id), Value::Int(0)))
    }

    fn stream_new(&mut self, kind: StreamKind, source: Value, max_bytes: i64) -> TypedValue {
        let index = self.stream_plans.len();
        self.stream_plans.push(Some(StreamPlan {
            kind,
            payload: Ty::Text,
            stages: vec![],
            max_bytes,
        }));
        self.uses_cli = true;
        TypedValue::owned(Ty::StreamPlan(index), source)
    }
    fn stdout_endpoint(expr: &Expr) -> bool {
        matches!(expr,Expr::Member(root,name) if matches!(root.as_ref(),Expr::Name(alias) if alias=="stdio")&&matches!(name.as_str(),"out"|"stdout"))
    }
    fn stdin_endpoint(expr: &Expr) -> bool {
        matches!(expr,Expr::Member(root,name) if matches!(root.as_ref(),Expr::Name(alias) if alias=="stdio")&&name=="in")
    }
    fn cli_namespace(&self, expr: &Expr, provider: cli::Provider) -> bool {
        matches!(expr,Expr::Name(alias) if self.declarations.units[self.signature.unit].imports.get(alias).is_some_and(|id|self.declarations.units[*id].provider==Some(provider)))
    }
    fn literal_named(args: &[Expr], name: &str, expected: i64) -> bool {
        args.iter().any(|arg|matches!(arg,Expr::NamedArg(key,value) if key==name&&matches!(value.as_ref(),Expr::Int(value) if *value==expected)))
    }
    fn stream_owner(&mut self, scope: &mut Scope, expr: &Expr) -> Result<TypedValue, String> {
        if let Expr::Name(name) = expr {
            self.consume(scope, name)
        } else {
            let value = self.expression(scope, expr)?;
            if value.access != Access::Own {
                return Err(error("stream plan requires unique owner"));
            }
            Ok(value)
        }
    }
    fn consume_stream_receiver(
        &mut self,
        scope: &mut Scope,
        receiver: TypedValue,
    ) -> Result<TypedValue, String> {
        if receiver.access == Access::Own {
            return Ok(receiver);
        }
        let index = receiver
            .place
            .ok_or_else(|| error("stream plan requires owned binding"))?;
        let name = scope
            .iter()
            .find(|(_, binding)| binding.index == index && binding.access == Access::Own)
            .map(|(name, _)| name.clone())
            .ok_or_else(|| error("stream plan requires owner"))?;
        self.temporary_loans.remove(&index);
        self.consume(scope, &name)
    }
    pub(super) fn stream_global(
        &mut self,
        scope: &mut Scope,
        callee: &Expr,
        args: &[Expr],
    ) -> Result<Option<TypedValue>, String> {
        let Expr::Member(receiver, method) = callee else {
            return Ok(None);
        };
        if Self::stdin_endpoint(receiver) && method == "stream" {
            if !args.is_empty() {
                return Err(error("stream() arity"));
            }
            let source = self.cli_value(Ty::LineStream, CliOp::Stdin, vec![]);
            return Ok(Some(self.stream_new(
                StreamKind::Functional,
                source.value,
                65536,
            )));
        }
        if self.cli_namespace(receiver, cli::Provider::Stream) && method == "write_lines" {
            let [source, sink] = args else {
                return Err(error("write_lines arity"));
            };
            if !Self::stdout_endpoint(sink) {
                return Err(error("write_lines requires output endpoint"));
            }
            let source = self.stream_owner(scope, source)?;
            return Ok(Some(self.stream_sink(
                source,
                StreamKind::Functional,
                true,
            )?));
        }
        if let Expr::Member(namespace, class) = receiver.as_ref() {
            if self.cli_namespace(namespace, cli::Provider::Rx)
                && class == "Observable"
                && method == "from_ch"
            {
                if args.len()!=4||!Self::stdin_endpoint(&args[0])||!Self::literal_named(&args[1..],"capacity",1)||!Self::literal_named(&args[1..],"max_bytes",65536)||!args[1..].iter().any(|arg|matches!(arg,Expr::NamedArg(name,value) if name=="strategy"&&matches!(value.as_ref(),Expr::Symbol(value) if value=="reliable"))){return Err(error("cold Rx requires reliable bounded one-item source"));}
                let source = self.cli_value(Ty::LineStream, CliOp::Stdin, vec![]);
                return Ok(Some(self.stream_new(StreamKind::Rx, source.value, 65536)));
            }
            if self.cli_namespace(namespace, cli::Provider::Flow)
                && class == "Flow"
                && method == "from_stream"
            {
                if args.len() != 3
                    || !Self::literal_named(&args[1..], "capacity", 1)
                    || !Self::literal_named(&args[1..], "max_bytes", 65536)
                {
                    return Err(error("Flow requires one-item bounded stream"));
                }
                let source = self.stream_owner(scope, &args[0])?;
                let Ty::StreamPlan(id) = source.ty else {
                    return Err(error("Flow requires Stream"));
                };
                let plan = self.stream_plans[id]
                    .take()
                    .ok_or_else(|| error("stream plan consumed"))?;
                if plan.payload != Ty::Text || !plan.stages.is_empty() {
                    return Err(error("Flow source requires direct text stream"));
                }
                return Ok(Some(TypedValue::owned(Ty::FlowSource, source.value)));
            }
        }
        Ok(None)
    }
    pub(super) fn stream_pipe(
        &mut self,
        scope: &mut Scope,
        left: &Expr,
        right: &Expr,
    ) -> Result<TypedValue, String> {
        let source = self.stream_owner(scope, left)?;
        let Expr::Call(callee, args) = right else {
            return Err(error("functional pipe requires stage factory"));
        };
        let Expr::Member(namespace, method) = callee.as_ref() else {
            return Err(error("typed stream stage factory"));
        };
        if !self.cli_namespace(namespace, cli::Provider::Stream) {
            return Err(error("stream factory requires imported std.stream"));
        }
        self.stream_stage(scope, source, StreamKind::Functional, method, args)
    }
    fn stream_stage(
        &mut self,
        scope: &mut Scope,
        source: TypedValue,
        kind: StreamKind,
        method: &str,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        let Ty::StreamPlan(index) = source.ty else {
            return Err(error("typed stream plan required"));
        };
        let mut plan = self.stream_plans[index]
            .take()
            .ok_or_else(|| error("stream plan consumed"))?;
        if plan.kind != kind {
            return Err(error("stream adapter kind mismatch"));
        }
        let (filter, asynchronous) = match method {
            "map" => (false, false),
            "filter" => (true, false),
            "map_async" if kind == StreamKind::Functional => (false, true),
            "concat_map_async" if kind == StreamKind::Rx => (false, true),
            _ => return Err(error("unsupported lazy stream stage")),
        };
        let Some(Expr::Lambda(name, suspends, body)) = args.first() else {
            return Err(error("typed inline lambda required"));
        };
        if *suspends != asynchronous
            || (method == "concat_map_async"
                && (args.len() != 2 || !Self::literal_named(&args[1..], "max_in_flight", 1)))
            || (method != "concat_map_async" && args.len() != 1)
        {
            return Err(error(
                "lazy stage lambda effect or bounded concurrency mismatch",
            ));
        }
        // These verified stage factories capture only immutable Copy values,
        // whose source slots remain fixed over the exclusively owned plan.
        let mut closure = scope
            .iter()
            .filter(|(_, binding)| {
                !binding.moved
                    && !binding.flavor.rebinds()
                    && matches!(
                        binding.ty,
                        Ty::Int | Ty::Double | Ty::Bool | Ty::Text | Ty::ActorRef(_)
                    )
            })
            .map(|(name, binding)| (name.clone(), binding.clone()))
            .collect::<Scope>();
        let payload = plan.payload;
        let access = if payload.owner() {
            if filter { Access::Read } else { Access::Own }
        } else {
            Access::Copy
        };
        let local = self.bind(
            &mut closure,
            name.clone(),
            payload,
            access,
            BindingFlavor::Read,
            None,
        )?;
        let effect = self.member_suspends.replace(asynchronous);
        let stage = self.expression_expected(&mut closure, body, filter.then_some(Ty::Bool));
        self.member_suspends = effect;
        let stage = stage?;
        if filter && stage.ty != Ty::Bool {
            return Err(error("stream filter must return bool"));
        }
        if !filter && stage.ty.owner() && stage.access != Access::Own {
            return Err(error("stream map result must own payload"));
        }
        if !filter {
            plan.payload = stage.ty;
        }
        plan.stages.push(StreamStage {
            local,
            expression: stage.value,
            filter,
        });
        let id = self.stream_plans.len();
        self.stream_plans.push(Some(plan));
        Ok(TypedValue::owned(Ty::StreamPlan(id), source.value))
    }
    fn stream_sink(
        &mut self,
        source: TypedValue,
        kind: StreamKind,
        newline: bool,
    ) -> Result<TypedValue, String> {
        let Ty::StreamPlan(index) = source.ty else {
            return Err(error("stream sink requires plan"));
        };
        let plan = self.stream_plans[index]
            .take()
            .ok_or_else(|| error("stream plan consumed"))?;
        if plan.kind != kind || plan.payload != Ty::Text {
            return Err(error("stream sink requires typed text output"));
        }
        let local = self.locals;
        self.locals += 1;
        self.local_types.push(Ty::Int);
        let (_, result, option) = self.cli_line_type();
        Ok(TypedValue::owned(
            Ty::StreamSinkFuture,
            Value::StreamSink(
                Box::new(source.value),
                plan.stages,
                local,
                plan.max_bytes,
                newline,
                result,
                option,
            ),
        ))
    }
    pub(super) fn stream_method(
        &mut self,
        scope: &mut Scope,
        receiver: TypedValue,
        name: &str,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        match receiver.ty {
            Ty::PipeGraph => {
                if name != "get_done" || !args.is_empty() {
                    return Err(error("pipe graph only exposes get_done"));
                }
                let graph = self.consume_stream_receiver(scope, receiver)?;
                let Ty::Result(result) = self.declarations.result_type(Ty::Void, Ty::PipeError)
                else {
                    unreachable!()
                };
                Ok(TypedValue::owned(Ty::PipeDoneFuture(result), graph.value))
            }
            Ty::StreamPlan(_) => {
                let receiver = self.consume_stream_receiver(scope, receiver)?;
                if name == "write_to" {
                    if args.len()!=3||!Self::stdout_endpoint(&args[0])||!Self::literal_named(&args[1..],"demand",1)||!args[1..].iter().any(|arg|matches!(arg,Expr::NamedArg(name,value) if name=="flush_on_complete"&&matches!(value.as_ref(),Expr::Bool(true)))){return Err(error("cold Rx sink requires demand one and completion flush"));}
                    self.stream_sink(receiver, StreamKind::Rx, false)
                } else {
                    self.stream_stage(scope, receiver, StreamKind::Rx, name, args)
                }
            }
            Ty::FlowSource => {
                if name != "subscribe" || !args.is_empty() {
                    return Err(error("Flow source subscribe"));
                }
                let source = self.consume_stream_receiver(scope, receiver)?;
                Ok(self.cli_value(
                    Ty::FlowSubscription,
                    CliOp::StreamSubscribe,
                    vec![source.value, Value::Int(65536)],
                ))
            }
            Ty::FlowSubscription => match name {
                "request" => {
                    let [credit] = args else {
                        return Err(error("Flow.request arity"));
                    };
                    let credit = self.expression(scope, credit)?.expect(Ty::Int, false)?;
                    let ty = self.declarations.result_type(Ty::Bool, Ty::IoError);
                    Ok(self.cli_value(
                        ty,
                        CliOp::StreamRequest(Declarations::sum_schema(ty).unwrap()),
                        vec![receiver.value, credit],
                    ))
                }
                "next" => {
                    if !args.is_empty() {
                        return Err(error("Flow.next arity"));
                    }
                    self.channel_reads += 1;
                    let (ty, result, option) = self.cli_line_type();
                    let Ty::Result(id) = ty else { unreachable!() };
                    Ok(self.cli_value(
                        Ty::StreamFuture(id),
                        CliOp::StreamNext(result, option),
                        vec![receiver.value],
                    ))
                }
                "close" => {
                    if !args.is_empty() {
                        return Err(error("Flow.close arity"));
                    }
                    let source = self.consume_stream_receiver(scope, receiver)?;
                    Ok(self.cli_value(
                        Ty::StreamCloseFuture,
                        CliOp::StreamClose,
                        vec![source.value],
                    ))
                }
                _ => Err(error("unknown Flow subscription operation")),
            },
            _ => Err(error("stream receiver type")),
        }
    }
}
