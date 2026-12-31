//! Typed HTTP capability operations in the nominal source graph.
//! Each operation is resolved from the automatic HTTP prelude and the
//! statically known receiver type. Guest code cannot manufacture handles.
use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) enum HttpOp {
    Handler,
    HandlerPooled,
    HandlerDispatch,
    HandlerIsolated,
    HandlerCreated,
    HandlerReused,
    Listen,
    ServerPort,
    ServerActive,
    ServerAccepted,
    ServerRejected,
    ServerCompleted,
    ServerPeakActive,
    Accept,
    Shutdown,
    MailValue,
    Claim,
    UnaryResponse,
    ActorEnd,
    StateReadScalar,
    StateReadText,
    StateWriteScalar,
    StateWriteText,
    Sleep,
    Cooperate,
    FutureDiscard,
    Method,
    Target,
    OperationId,
    RequestId,
    ServerTiming,
    AdmittedNs,
    MoveToClaimNs,
    HttpQueuedNs,
    AcceptReadyNs,
    PipelineId,
    ContractId,
    PathSize,
    PathAt,
    CanRespond,
    Param,
    ParamAt,
    ParamSize,
    Query,
    Header,
    Cookie,
    SetRoute,
    AddParam,
    SetHeader,
    Respond,
    BodyText,
    Start,
    ReadChunk,
    WriteBytes,
    WriteText,
    Finish,
    Abort,
}

impl Ty {
    pub(super) fn http_receiver(self) -> bool {
        matches!(
            self,
            Ty::HttpExchange
                | Ty::HttpHandler
                | Ty::HttpServer
                | Ty::HttpRequest
                | Ty::ActorMailString
                | Ty::ActorMailHttpRequest
        )
    }
}

impl Checker<'_> {
    pub(super) fn http_value(&mut self, ty: Ty, op: HttpOp, operands: Vec<Value>) -> TypedValue {
        self.uses_http = true;
        if ty == Ty::Text {
            self.uses_text = true;
        }
        let value = Value::Http(op, operands);
        if ty.owner() {
            TypedValue::owned(ty, value)
        } else {
            TypedValue::plain(ty, value)
        }
    }
    fn http_args(
        &mut self,
        scope: &mut Scope,
        args: &[Expr],
        expected: &[Ty],
    ) -> Result<Vec<Value>, String> {
        if args.len() != expected.len() {
            return Err(error("HTTP operation arity"));
        }
        args.iter()
            .zip(expected)
            .map(|(arg, ty)| {
                let value = self.expression_expected(scope, arg, Some(*ty))?;
                self.expect_value(value, *ty, false)
            })
            .collect()
    }
    pub(super) fn http_global(
        &mut self,
        scope: &mut Scope,
        name: &str,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        match name {
            "handler" => {
                if let [Expr::Text(name)] = args
                    && !self
                        .declarations
                        .actors
                        .iter()
                        .any(|actor| &actor.name == name)
                {
                    return Err(error(format!("HTTP handler names undeclared actor {name}")));
                }
                let values = self.http_args(scope, args, &[Ty::Text])?;
                Ok(self.http_value(Ty::HttpHandler, HttpOp::Handler, values))
            }
            "listen" => {
                if !self.signature.suspends || self.signature.actor.is_some() {
                    return Err(error("http.listen requires the source supervisor"));
                }
                let values =
                    self.http_args(scope, args, &[Ty::Text, Ty::Int, Ty::Int, Ty::Int, Ty::Int])?;
                Ok(self.http_value(Ty::HttpServer, HttpOp::Listen, values))
            }
            "claim" => {
                let actor = self
                    .signature
                    .actor
                    .ok_or_else(|| error("http.claim outside actor receive"))?;
                if self.declarations.actors[actor].unary || self.claimed_http {
                    return Err(error("duplicate or wrong-mode HTTP claim"));
                }
                let [Expr::Member(mail, member)] = args else {
                    return Err(error("HTTP claim requires its authenticated mail value"));
                };
                if member != "value"
                    || !matches!(mail.as_ref(), Expr::Name(name) if name == &self.signature.params[0].name)
                {
                    return Err(error("HTTP claim requires its authenticated mail value"));
                }
                let values = self.http_args(scope, args, &[Ty::Text])?;
                self.claimed_http = true;
                Ok(self.http_value(Ty::HttpExchange, HttpOp::Claim, values))
            }
            "response" => {
                let actor = self
                    .signature
                    .actor
                    .ok_or_else(|| error("typed unary response outside receive"))?;
                if !self.declarations.actors[actor].unary {
                    return Err(error("typed HttpResponse requires unary role"));
                }
                let values = self.http_args(scope, args, &[Ty::Int, Ty::Text, Ty::Text])?;
                Ok(self.http_value(Ty::HttpResponse, HttpOp::UnaryResponse, values))
            }
            _ => Err(error(format!("unknown global HTTP operation {name}"))),
        }
    }
    pub(super) fn actor_end(&mut self, args: &[Expr]) -> Result<TypedValue, String> {
        let actor = self
            .signature
            .actor
            .ok_or_else(|| error("self.end outside actor receive"))?;
        if self.declarations.actors[actor].unary || !args.is_empty() {
            return Err(error("invalid ordinary actor terminal call"));
        }
        Ok(self.http_value(Ty::Void, HttpOp::ActorEnd, Vec::new()))
    }
    pub(super) fn http_member(
        &mut self,
        receiver: TypedValue,
        name: &str,
    ) -> Result<TypedValue, String> {
        let (op, ty) = match (receiver.ty, name) {
            (Ty::ActorMailString, "value") => (HttpOp::MailValue, Ty::Text),
            (Ty::ActorMailHttpRequest, "value") => (HttpOp::MailValue, Ty::HttpRequest),
            (Ty::HttpHandler, "isolated") => (HttpOp::HandlerIsolated, Ty::Bool),
            (Ty::HttpHandler, "created") => (HttpOp::HandlerCreated, Ty::Int),
            (Ty::HttpHandler, "reused") => (HttpOp::HandlerReused, Ty::Int),
            (Ty::HttpServer, "port") => (HttpOp::ServerPort, Ty::Int),
            (Ty::HttpServer, "active") => (HttpOp::ServerActive, Ty::Int),
            (Ty::HttpServer, "accepted") => (HttpOp::ServerAccepted, Ty::Int),
            (Ty::HttpServer, "rejected") => (HttpOp::ServerRejected, Ty::Int),
            (Ty::HttpServer, "completed") => (HttpOp::ServerCompleted, Ty::Int),
            (Ty::HttpServer, "peak_active") => (HttpOp::ServerPeakActive, Ty::Int),
            (Ty::HttpExchange | Ty::HttpRequest, "method") => (HttpOp::Method, Ty::Text),
            (Ty::HttpExchange | Ty::HttpRequest, "target") => (HttpOp::Target, Ty::Text),
            (Ty::HttpExchange, "operation_id") => (HttpOp::OperationId, Ty::Text),
            (Ty::HttpExchange, "request_id") => (HttpOp::RequestId, Ty::Text),
            (Ty::HttpExchange, "server_timing") => (HttpOp::ServerTiming, Ty::Text),
            (Ty::HttpExchange, "admitted_ns") => (HttpOp::AdmittedNs, Ty::Int),
            (Ty::HttpExchange, "move_to_claim_ns") => (HttpOp::MoveToClaimNs, Ty::Int),
            (Ty::HttpExchange, "http_queued_ns") => (HttpOp::HttpQueuedNs, Ty::Int),
            (Ty::HttpExchange, "accept_ready_ns") => (HttpOp::AcceptReadyNs, Ty::Int),
            (Ty::HttpExchange, "pipeline_id") => (HttpOp::PipelineId, Ty::Int),
            (Ty::HttpExchange, "contract_id") => (HttpOp::ContractId, Ty::Int),
            (Ty::HttpExchange | Ty::HttpRequest, "path_size") => (HttpOp::PathSize, Ty::Int),
            (Ty::HttpExchange, "can_respond") => (HttpOp::CanRespond, Ty::Bool),
            _ => return Err(error(format!("unknown typed HTTP property {name}"))),
        };
        Ok(self.http_value(ty, op, vec![receiver.value]))
    }
    pub(super) fn http_method(
        &mut self,
        scope: &mut Scope,
        mut receiver: TypedValue,
        name: &str,
        args: &[Expr],
        previous_reads: &HashSet<usize>,
    ) -> Result<TypedValue, String> {
        if receiver.ty == Ty::HttpServer && name == "serve" {
            let [dispatcher, Expr::Text(method), lanes] = args else {
                return Err(error(
                    "HttpServer.serve requires receiver, literal callback name and lane count",
                ));
            };
            let dispatcher = self.expression(scope, dispatcher)?;
            let Ty::Class(class) = dispatcher.ty else {
                return Err(error("HttpServer.serve callback receiver must be nominal"));
            };
            let callback = self
                .declarations
                .method_names
                .get(&(class, method.clone(), 1))
                .copied()
                .ok_or_else(|| error("HttpServer.serve callback not found"))?;
            let signature = &self.declarations.functions[callback];
            if !signature.suspends
                || signature.result != Ty::Void
                || !signature.public
                || signature.params.len() != 2
                || signature.params[0].loan != Loan::Borrow
                || signature.params[1].ty != Ty::HttpExchange
                || signature.params[1].loan != Loan::Take
            {
                return Err(error(
                    "HttpServer.serve requires public suspending read receiver and consuming exchange callback",
                ));
            }
            let lanes = self.expression(scope, lanes)?.expect(Ty::Int, false)?;
            self.serve_callbacks.insert(callback);
            self.uses_http = true;
            let future = self.declarations.future_type(Ty::Void);
            return Ok(TypedValue::owned(
                future,
                Value::HttpServe(
                    callback,
                    Box::new(receiver.value),
                    Box::new(dispatcher.value),
                    Box::new(lanes),
                ),
            ));
        }
        if receiver.ty == Ty::HttpHandler && name == "dispatch" {
            let [arg] = args else {
                return Err(error("handler.dispatch arity"));
            };
            let before = self.temporary_loans.clone();
            let mut exchange = self.expression_expected(scope, arg, Some(Ty::HttpExchange))?;
            if exchange.access != Access::Write {
                if matches!(arg, Expr::Name(name) if Self::local(scope, name)?.access == Access::Write)
                {
                    exchange = self.acquire_write(scope, exchange, &before)?;
                } else {
                    return Err(error("handler.dispatch requires exclusive exchange loan"));
                }
            }
            return Ok(self.http_value(
                Ty::Void,
                HttpOp::HandlerDispatch,
                vec![receiver.value, exchange.value],
            ));
        }
        if receiver.ty == Ty::HttpHandler && name == "pooled" {
            if receiver.access != Access::Own {
                return Err(error("pooled requires owned handler"));
            }
            let values = self.http_args(scope, args, &[Ty::Int])?;
            let mut all = vec![receiver.value];
            all.extend(values);
            return Ok(self.http_value(Ty::HttpHandler, HttpOp::HandlerPooled, all));
        }
        let future_void = self.declarations.future_type(Ty::Void);
        let future_text = self.declarations.future_type(Ty::Text);
        let future_exchange = self.declarations.future_type(Ty::HttpExchange);
        let bytes = self.declarations.array_type(Ty::Int);
        let future_bytes = self.declarations.future_type(bytes);
        let (op, result, formals, write): (HttpOp, Ty, &[Ty], bool) = match (receiver.ty, name) {
            (Ty::HttpServer, "accept") => (HttpOp::Accept, future_exchange, &[], false),
            (Ty::HttpServer, "shutdown") => (HttpOp::Shutdown, future_void, &[Ty::Int], false),
            (Ty::HttpExchange | Ty::HttpRequest, "path_at") => {
                (HttpOp::PathAt, Ty::Text, &[Ty::Int], false)
            }
            (Ty::HttpExchange, "param") => (HttpOp::Param, Ty::Text, &[Ty::Text], false),
            (Ty::HttpExchange, "param_at") => {
                (HttpOp::ParamAt, Ty::Text, &[Ty::Text, Ty::Int], false)
            }
            (Ty::HttpExchange, "param_size") => (HttpOp::ParamSize, Ty::Int, &[Ty::Text], false),
            (Ty::HttpExchange | Ty::HttpRequest, "query") => {
                (HttpOp::Query, Ty::Text, &[Ty::Text], false)
            }
            (Ty::HttpExchange | Ty::HttpRequest, "header") => {
                (HttpOp::Header, Ty::Text, &[Ty::Text], false)
            }
            (Ty::HttpExchange | Ty::HttpRequest, "cookie") => {
                (HttpOp::Cookie, Ty::Text, &[Ty::Text], false)
            }
            (Ty::HttpExchange, "set_route") => (
                HttpOp::SetRoute,
                Ty::Void,
                &[Ty::Text, Ty::Int, Ty::Int],
                true,
            ),
            (Ty::HttpExchange, "add_param") => {
                (HttpOp::AddParam, Ty::Void, &[Ty::Text, Ty::Text], true)
            }
            (Ty::HttpExchange, "set_header") => {
                (HttpOp::SetHeader, Ty::Void, &[Ty::Text, Ty::Text], true)
            }
            (Ty::HttpExchange, "respond") => (
                HttpOp::Respond,
                future_void,
                &[Ty::Int, Ty::Text, Ty::Text],
                true,
            ),
            (Ty::HttpExchange, "body_text") => (HttpOp::BodyText, future_text, &[], true),
            (Ty::HttpRequest, "body_text") => (HttpOp::BodyText, future_text, &[], false),
            (Ty::HttpExchange, "start") => (HttpOp::Start, future_void, &[Ty::Int, Ty::Text], true),
            (Ty::HttpExchange, "read_chunk") => (HttpOp::ReadChunk, future_bytes, &[Ty::Int], true),
            (Ty::HttpExchange, "write_bytes") => (HttpOp::WriteBytes, future_void, &[bytes], true),
            (Ty::HttpExchange, "write") => (HttpOp::WriteText, future_void, &[Ty::Text], true),
            (Ty::HttpExchange, "finish") => (HttpOp::Finish, future_void, &[], true),
            (Ty::HttpExchange, "abort") => (HttpOp::Abort, Ty::Void, &[], true),
            _ => return Err(error(format!("unknown typed HTTP method {name}"))),
        };
        let values = self.http_args(scope, args, formals)?;
        if write {
            receiver = self.acquire_write(scope, receiver, previous_reads)?;
        }
        let mut all = vec![receiver.value];
        all.extend(values);
        Ok(self.http_value(result, op, all))
    }
    pub(super) fn await_value(
        &mut self,
        scope: &mut Scope,
        expression: &Expr,
    ) -> Result<TypedValue, String> {
        if !self.can_suspend() || self.state_guard.is_some() {
            return Err(error(
                "await requires suspendable callable outside a critical state loan",
            ));
        }
        let value = if let Expr::Name(name) = expression {
            if let Ty::TaskFuture(payload) = Self::local(scope, name)?.ty {
                let owner = scope.get_mut(name).unwrap();
                if owner.task_result_consumed || owner.access != Access::Own {
                    return Err(error("task result already consumed"));
                }
                owner.task_result_consumed = true;
                TypedValue::owned(Ty::TaskReady(payload), Value::Local(owner.index))
            } else {
                self.consume(scope, name)?
            }
        } else {
            self.expression(scope, expression)?
        };
        if matches!(
            value.ty,
            Ty::SpawnFuture(_)
                | Ty::RequestFuture(_)
                | Ty::RequestFutureV2(_)
                | Ty::DoneFuture
                | Ty::TaskFuture(_)
                | Ty::TaskReady(_)
                | Ty::CallFuture(_)
                | Ty::StreamFuture(_)
                | Ty::StreamCloseFuture
                | Ty::StreamSinkFuture
                | Ty::PipeDoneFuture(_)
                | Ty::PipeEmitFuture
        ) {
            return self.generic_await(value);
        }
        let Ty::Future(index) = value.ty else {
            return Err(error("await requires Future<T>"));
        };
        if value.access != Access::Own {
            return Err(error("await requires owned future"));
        }
        let result = self.declarations.future_types.borrow()[index];
        if self
            .declarations
            .actors
            .iter()
            .any(|actor| actor.generic.is_some())
            || self.uses_cli
        {
            let value = Value::Await(
                result,
                Box::new(Value::Cli(CliOp::TaskAwait, vec![value.value])),
            );
            return Ok(if result.owner() {
                TypedValue::owned(result, value)
            } else {
                TypedValue::plain(result, value)
            });
        }
        self.uses_http = true;
        if result == Ty::Text {
            self.uses_text = true;
        }
        let value = Value::Await(result, Box::new(value.value));
        Ok(if result.owner() {
            TypedValue::owned(result, value)
        } else {
            TypedValue::plain(result, value)
        })
    }
}
