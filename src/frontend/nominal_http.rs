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
    ListenProxy,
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
    ClientConfigurePool(i64),
    ClientRequest(i64),
    ClientForward(i64),
    ClientStatus,
    ClientHeaderValues,
    ClientHeaderValueAt,
    ClientTakeBody,
    ClientTakeBodyResult(i64),
    ClientReadChunk,
    ClientBodyClose,
    ClientResponseClose,
    RespondBytes,
    Relay,
    RelayResponse,
    Tunnel,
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
                | Ty::HttpClientResponse
                | Ty::HttpClientBody
                | Ty::ActorMailString
                | Ty::ActorMailHttpRequest
        )
    }
}

/// What `http` means without an import, and also when `std.http` is imported under that name.
pub(super) const SERVER_OPERATIONS: [&str; 5] =
    ["handler", "listen", "listen_proxy", "claim", "response"];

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
            "listen" | "listen_proxy" => {
                if !self.signature.suspends || self.signature.actor.is_some() {
                    return Err(error(format!("http.{name} requires the source supervisor")));
                }
                let values =
                    self.http_args(scope, args, &[Ty::Text, Ty::Int, Ty::Int, Ty::Int, Ty::Int])?;
                let op = if name == "listen" {
                    HttpOp::Listen
                } else {
                    HttpOp::ListenProxy
                };
                Ok(self.http_value(Ty::HttpServer, op, values))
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
    /// The receive of an ordinary actor, which may own a claimed exchange.
    fn in_http_actor(&self) -> bool {
        self.can_suspend()
            && self.signature.actor.is_some_and(|id| {
                self.declarations.actors[id].generic.is_none()
                    && self.declarations.actors[id].pipe.is_none()
            })
    }
    pub(super) fn http_client_global(
        &mut self,
        scope: &mut Scope,
        name: &str,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        if self.state_guard.is_some() {
            return Err(error("HTTP client capability outside critical state loan"));
        }
        match name {
            "configure_pool" => {
                if !self.signature.suspends || self.signature.actor.is_some() {
                    return Err(error("HTTP pool configuration requires root supervisor"));
                }
                let values = self.http_args(
                    scope,
                    args,
                    &[Ty::Text, Ty::Int, Ty::Int, Ty::Int, Ty::Int, Ty::Int],
                )?;
                let result = self.declarations.result_type(Ty::Void, Ty::Error);
                Ok(self.http_value(
                    result,
                    HttpOp::ClientConfigurePool(Declarations::sum_schema(result).unwrap()),
                    values,
                ))
            }
            "request" | "forward" => {
                if !self.in_http_actor() {
                    return Err(error(format!(
                        "HTTP client {name} requires an admitted suspendable HTTP actor in this native profile",
                    )));
                }
                let tuple = self.declarations.product_type(vec![Ty::Text; 2]);
                let Ty::Product(product) = tuple else {
                    unreachable!()
                };
                let headers = self.declarations.array_type(tuple);
                let (values, op) = if name == "request" {
                    (
                        self.http_args(scope, args, &[Ty::Text, Ty::Text, headers])?,
                        HttpOp::ClientRequest(Declarations::product_schema(product)),
                    )
                } else {
                    let [request, rest @ ..] = args else {
                        return Err(error("HTTP operation arity"));
                    };
                    // A read loan: the other arguments may read the request too.
                    // The runtime lets the unread body be taken only once, and
                    // the exchange stays respondable.
                    if !matches!(request, Expr::Prefix(op, _) if op == "borrow!") {
                        return Err(error(
                            "HTTP client forward requires borrow! for its request",
                        ));
                    }
                    let request = self
                        .argument_value(scope, request, Ty::HttpExchange, false)?
                        .expect(Ty::HttpExchange, false)?;
                    let mut values = vec![request];
                    values.extend(self.http_args(
                        scope,
                        rest,
                        &[Ty::Text, Ty::Text, headers, Ty::Int],
                    )?);
                    (
                        values,
                        HttpOp::ClientForward(Declarations::product_schema(product)),
                    )
                };
                self.uses_arrays = true;
                let future = self.declarations.future_type(Ty::HttpClientResponse);
                Ok(self.http_value(future, op, values))
            }
            _ => Err(error(format!(
                "unknown imported HTTP client operation {name}"
            ))),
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
            (Ty::HttpClientResponse, "status") => (HttpOp::ClientStatus, Ty::Int),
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
            self.declarations.uses_method(callback);
            let signature = &self.declarations.functions[callback];
            if !signature.suspends
                || signature.result != Ty::Void
                || signature.public != Visibility::Public
                || signature.params.len() != 2
                || signature.params[0].loan != Loan::Borrow
                || signature.params[1].ty != Ty::HttpExchange
                || !(signature.params[1].loan == Loan::Take || signature.params[1].transfer)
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
            let mut exchange = self.argument_value(scope, arg, Ty::HttpExchange, true)?;
            if !matches!(exchange.access, Access::Write | Access::Own) {
                if matches!(arg, Expr::Name(name) if Self::local(scope, name)?.access == Access::Write)
                {
                    exchange = self.acquire_write(scope, exchange, &before)?;
                } else {
                    return Err(error(
                        "handler.dispatch requires owned exchange or exclusive loan",
                    ));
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
        let text_array = self.declarations.array_type(Ty::Text);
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
            (Ty::HttpClientResponse, "header_values") => {
                (HttpOp::ClientHeaderValues, text_array, &[Ty::Text], false)
            }
            (Ty::HttpClientResponse, "take_body") => {
                (HttpOp::ClientTakeBody, Ty::HttpClientBody, &[], true)
            }
            (Ty::HttpClientResponse, "close") => {
                (HttpOp::ClientResponseClose, future_void, &[], true)
            }
            (Ty::HttpClientBody, "read_chunk") => {
                (HttpOp::ClientReadChunk, future_bytes, &[Ty::Int], true)
            }
            (Ty::HttpClientBody, "close") => (HttpOp::ClientBodyClose, future_void, &[], true),
            (Ty::HttpExchange, "respond_bytes") => (
                HttpOp::RespondBytes,
                future_void,
                &[Ty::Int, Ty::Text, bytes],
                true,
            ),
            (Ty::HttpExchange, "relay") => (
                HttpOp::Relay,
                future_void,
                &[Ty::Int, Ty::Text, Ty::HttpClientBody, Ty::Int],
                true,
            ),
            (Ty::HttpExchange, "relay_response") => (
                HttpOp::RelayResponse,
                future_void,
                &[Ty::HttpClientResponse, Ty::Int],
                true,
            ),
            (Ty::HttpExchange, "tunnel") => {
                (HttpOp::Tunnel, future_void, &[Ty::Text, Ty::Int], true)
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
        if matches!(op, HttpOp::Relay | HttpOp::RelayResponse | HttpOp::Tunnel) {
            if !self.in_http_actor() {
                return Err(error(format!(
                    "HttpExchange.{name} requires an admitted suspendable HTTP actor"
                )));
            }
            // The body and the response are moved into the runtime.
            for (arg, ty) in args.iter().zip(formals) {
                if ty.owner()
                    && matches!(ty, Ty::HttpClientBody | Ty::HttpClientResponse)
                    && !matches!(arg, Expr::Prefix(op, _) if op == "take!")
                {
                    return Err(error(format!(
                        "HttpExchange.{name} consumes this argument; pass it with take!"
                    )));
                }
            }
        }
        // A response Future created through a borrowed exchange retains
        // that loan's origin. It can be discarded by a synchronous middleware
        // callback, but cannot be returned or awaited as an owned Future.
        let borrowed_response = matches!(op, HttpOp::Respond | HttpOp::RespondBytes)
            && receiver.access != Access::Own
            && !receiver.place.is_some_and(|place| {
                scope
                    .values()
                    .any(|binding| binding.index == place && binding.access == Access::Own)
            });
        let response_root = receiver.root;
        let values = self.http_args(scope, args, formals)?;
        if write {
            receiver = self.acquire_write(scope, receiver, previous_reads)?;
        }
        let mut all = vec![receiver.value];
        all.extend(values);
        let mut value = self.http_value(result, op, all);
        if borrowed_response {
            value.access = Access::Read;
            value.root = response_root;
            value.writable = false;
        }
        Ok(value)
    }
    /// Waits for a call that the compiler itself awaits. It gives the declared
    /// result, and opens no `Future`.
    pub(super) fn finish_call(
        &mut self,
        scope: &mut Scope,
        call: &Expr,
    ) -> Result<TypedValue, String> {
        if !self.can_suspend() || self.state_guard.is_some() {
            return Err(error(
                "await requires suspendable callable outside a critical state loan",
            ));
        }
        let value = self.expression_context(scope, call, true)?;
        self.expire_local_loans(scope)?;
        if matches!(value.ty, Ty::CallFuture(_)) {
            return self.generic_await(value);
        }
        Ok(value)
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
                if let (Some(audit), Some(binding)) = (&mut self.audit, scope.get(name)) {
                    audit.take_task_result(binding);
                }
                let owner = scope.get_mut(name).unwrap();
                if owner.task_result_consumed || owner.access != Access::Own {
                    return Err(error("task result already consumed"));
                }
                owner.task_result_consumed = true;
                let index = owner.index;
                self.record_exceptional_ownership(scope);
                TypedValue::owned(Ty::TaskReady(payload), Value::Local(index))
            } else if let ty = Self::local(scope, name)?.ty
                && (ty.awaited() || self.declarations.step_future(ty).is_some())
            {
                self.consume(scope, name)?
            } else {
                self.expression(scope, expression)?
            }
        } else {
            let value = self.expression_context(scope, expression, true)?;
            match value.ty {
                // `await spawn X()` waits until the actor is ready.
                Ty::ActorRef(id)
                    if self.declarations.is_mail_actor(id)
                        && matches!(expression, Expr::Spawn(..)) =>
                {
                    TypedValue::owned(Ty::SpawnFuture(id), value.value)
                }
                _ => value,
            }
        };
        self.expire_local_loans(scope)?;
        let value = if self.declarations.step_future(value.ty).is_some() {
            self.await_step(scope, value)?
        } else {
            value
        };
        // A call gives its declared result. If that is a Future, this `await`
        // opens it, as it does for a function that does not suspend.
        let value = match value.ty {
            Ty::CallFuture(id)
                if matches!(
                    self.declarations.future_types.borrow()[id],
                    Ty::Future(_) | Ty::TaskFuture(_)
                ) =>
            {
                self.generic_await(value)?
            }
            _ => value,
        };
        if matches!(value.ty, Ty::NioFuture(_)) {
            return self.nio_await(value);
        }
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
            if value.ty == Ty::Void {
                return Err(error("E_AWAIT_TYPE: there is no value to await"));
            }
            let warning = format!(
                "warning[redundant_await]: this value in {} is not a Future, so its `await` does nothing and is removed",
                self.signature.name
            );
            self.declarations.warnings.borrow_mut().insert(warning);
            return Ok(value);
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
        // Whether this is a response or a task is known once every body is
        // checked.
        self.awaits_future = true;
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
