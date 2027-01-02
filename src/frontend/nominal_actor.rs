//! Nominal unary request contracts and scheduler-owned actor capability types.
//! No response mode is inferred from an ordinary handler's return declaration.
use super::*;

pub(crate) const MAIL_SCHEMA: i64 = (1 << 25) + 4;
pub(crate) const REQUEST_ERROR_SCHEMA: i64 = (1 << 25) + 5;
pub(crate) const REPLY_ERROR_SCHEMA: i64 = (1 << 25) + 6;
pub(crate) const PIPE_ERROR_SCHEMA: i64 = (1 << 25) + 7;
#[derive(Clone, Copy)]
pub(crate) struct ActorValueShape {
    pub(crate) schema: i64,
    pub(crate) fields: u64,
    pub(crate) text_mask: u64,
    pub(crate) bool_mask: u64,
    pub(crate) kind: u32,
}
#[derive(Clone, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) struct ActorValueNode {
    pub(crate) kind: u32,
    pub(crate) schema: i64,
    pub(crate) child_begin: u64,
    pub(crate) child_count: u64,
    pub(crate) writable_fields: u64,
}
#[derive(Clone, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) struct ActorValueLayout {
    pub(crate) nodes: Vec<ActorValueNode>,
    pub(crate) edges: Vec<u64>,
    pub(crate) root: u64,
}
pub(crate) struct ActorProtocol {
    pub(crate) message: usize,
    pub(crate) reply: Ty,
    pub(crate) payload_layout: ActorValueLayout,
    pub(crate) reply_layout: ActorValueLayout,
}
pub(crate) struct GenericActorSignature {
    pub(crate) message: Ty,
    pub(crate) reply: Ty,
    pub(crate) payload_shape: Option<ActorValueShape>,
    pub(crate) reply_shape: Option<ActorValueShape>,
    pub(crate) protocols: Vec<ActorProtocol>,
    pub(crate) init_types: Vec<Ty>,
    pub(crate) init_layouts: Vec<ActorValueLayout>,
    pub(crate) v2: bool,
}
pub(crate) struct PipeActorSignature {
    pub(crate) input: Ty,
    pub(crate) output: Ty,
    pub(crate) input_layout: ActorValueLayout,
    pub(crate) output_layout: ActorValueLayout,
    pub(crate) init_types: Vec<Ty>,
    pub(crate) init_layouts: Vec<ActorValueLayout>,
    pub(crate) init_actor_mask: u64,
}
fn no_control(name: &str, owner: &str) -> String {
    error(format!(
        "E_TASK_CONTROL_TARGET: a Future has no {name}; declare {owner} without a type, or as a TaskFuture"
    ))
}
impl Declarations {
    pub(super) fn union_members(&self, ty: Ty) -> Vec<Ty> {
        if let Ty::Union(index) = ty {
            self.union_types.borrow()[index].clone()
        } else {
            vec![ty]
        }
    }
    pub(super) fn channel_type(&self, payload: Ty) -> Ty {
        let mut types = self.channel_types.borrow_mut();
        if let Some(id) = types.iter().position(|ty| *ty == payload) {
            return Ty::Channel(id);
        }
        let id = types.len();
        types.push(payload);
        Ty::Channel(id)
    }
    pub(super) fn actor_value_layout(&self, ty: Ty) -> Result<ActorValueLayout, String> {
        self.value_layout(ty, false)
    }
    /// With `stays`, also of what an actor can keep but not send: errors and products.
    pub(super) fn value_layout(&self, ty: Ty, stays: bool) -> Result<ActorValueLayout, String> {
        fn visit(
            d: &Declarations,
            stays: bool,
            ty: Ty,
            stack: &mut Vec<Ty>,
            layout: &mut ActorValueLayout,
        ) -> Result<u64, String> {
            if stack.contains(&ty) || stack.len() > 32 || layout.nodes.len() >= 512 {
                return Err(error("recursive or excessive Sendable value shape"));
            }
            stack.push(ty);
            let (kind, schema, children, writable_fields) = match ty {
                Ty::Int => (1, 0, vec![], 0),
                // A general actor reference is an unforgeable address.
                Ty::ActorRef(actor) if d.is_mail_actor(actor) => (1, 0, vec![], 0),
                Ty::Double => (1, 0, vec![], 0),
                Ty::Bool => (2, 0, vec![], 0),
                Ty::Text => (3, 0, vec![], 0),
                Ty::Bytes => (9, 0, vec![], 0),
                Ty::Channel(id) => (10, 0, vec![d.channel_types.borrow()[id]], 0),
                Ty::Void => (5, 0, vec![], 0),
                Ty::Enum(_) => (1, 0, vec![], 0),
                Ty::Data(id) => (
                    4,
                    Declarations::enum_schema(id),
                    d.enum_cells(ty).unwrap_or_default().to_vec(),
                    0,
                ),
                Ty::Class(id) => {
                    let fields = &d.classes[id].fields;
                    let writable = fields.iter().enumerate().fold(0u64, |mask, (i, f)| {
                        if f.mutable { mask | 1 << i } else { mask }
                    });
                    (
                        4,
                        id as i64 + 1,
                        fields.iter().map(|f| f.ty).collect(),
                        writable,
                    )
                }
                Ty::Option(id) => (
                    6,
                    Declarations::sum_schema(ty).unwrap(),
                    vec![d.option_types.borrow()[id]],
                    0,
                ),
                Ty::Result(id) => {
                    let (ok, err) = d.result_types.borrow()[id];
                    (7, Declarations::sum_schema(ty).unwrap(), vec![ok, err], 0)
                }
                Ty::Array(id) => (8, 0, vec![d.array_element(id)], 0),
                Ty::Product(id) if stays => {
                    let (element, count) = d.product_types.borrow()[id];
                    (4, Declarations::product_schema(id), vec![element; count], 0)
                }
                // Its class, which `Program::error_layouts` lists, is in the record.
                Ty::Error | Ty::ErrorClass(_) if stays => (11, ERROR_SCHEMA, vec![], 0),
                _ => return Err(error("non-Sendable actor/task transfer shape")),
            };
            let mut edges = Vec::new();
            for child in children {
                edges.push(visit(d, stays, child, stack, layout)?);
            }
            let child_begin = layout.edges.len() as u64;
            let child_count = edges.len() as u64;
            layout.edges.extend(edges);
            let index = layout.nodes.len() as u64;
            layout.nodes.push(ActorValueNode {
                kind,
                schema,
                child_begin,
                child_count,
                writable_fields,
            });
            stack.pop();
            Ok(index)
        }
        let mut layout = ActorValueLayout {
            nodes: vec![],
            edges: vec![],
            root: 0,
        };
        layout.root = visit(self, stays, ty, &mut vec![], &mut layout)?;
        Ok(layout)
    }
    pub(super) fn actor_index(&self, unit: usize, ty: &TypeSyntax) -> Result<usize, String> {
        if !ty.args.is_empty() {
            return Err(error("generic actor name"));
        }
        let (owner, name) = match ty.name.as_slice() {
            [name] => (unit, name),
            [module, name] => (
                *self.units[unit]
                    .imports
                    .get(module)
                    .ok_or_else(|| error("unknown actor module"))?,
                name,
            ),
            path => match &generics::placed_name(path)? {
                Some((owner, name)) => return self.actor_named(*owner, name),
                None => return Err(error("actor name path")),
            },
        };
        let (home, declared) = namespace::type_home(&self.units, owner, name);
        let public = self.units[home]
            .actors
            .iter()
            .find(|actor| actor.name == declared)
            .map_or(Visibility::Private, |actor| actor.public);
        if !self.admits((owner, name, None), unit, public) {
            return Err(error("private actor"));
        }
        self.actor_named(owner, name)
    }
    fn actor_named(&self, owner: usize, name: &str) -> Result<usize, String> {
        self.actor_names
            .get(&(owner, name.to_owned()))
            .copied()
            .ok_or_else(|| error("unknown actor"))
    }
    pub(super) fn actor_value_shape(&self, ty: Ty) -> Result<ActorValueShape, String> {
        let kind = match ty {
            Ty::Int | Ty::Double => 1,
            Ty::Bool => 2,
            Ty::Text => 3,
            Ty::Void => 5,
            Ty::Class(_) => 4,
            _ => {
                return Err(error(
                    "recursive actor transfer shape requires extended native profile",
                ));
            }
        };
        let mut shape = ActorValueShape {
            schema: 0,
            fields: 0,
            text_mask: 0,
            bool_mask: 0,
            kind,
        };
        if let Ty::Class(id) = ty {
            let flat = self.flat_shape(ty).ok_or_else(|| {
                error("actor payload/reply must be immutable flat Sendable record")
            })?;
            shape.schema = flat.schema;
            shape.fields = flat.fields;
            shape.text_mask = flat.text_mask;
            for (index, field) in self.classes[id].fields.iter().enumerate() {
                if field.ty == Ty::Bool {
                    shape.bool_mask |= 1 << index;
                }
            }
        }
        Ok(shape)
    }
}
impl Checker<'_> {
    fn state_option_schema(&self, ty: Ty) -> Result<i64, String> {
        if let Ty::Option(id) = ty {
            if self.declarations.option_types.borrow()[id] != Ty::SqliteConnection {
                return Err(error(
                    "actor state Option payload requires explicit persistent capability layout",
                ));
            }
            Ok(Declarations::sum_schema(ty).unwrap())
        } else {
            Ok(0)
        }
    }
    pub(super) fn generic_state_read(
        &mut self,
        index: usize,
        ty: Ty,
        mutable: bool,
    ) -> Result<TypedValue, String> {
        if self.mail_actor().is_some() {
            if self.declarations.target_message(ty).is_some() {
                return Err(error(
                    "E_SEALED: an ActorTargets field is only broadcast to",
                ));
            }
            if ty.owner() {
                return self.mail_state_array(index, ty, mutable);
            }
            return Ok(self.mail_state_read(index, ty));
        }
        if self.state_taken.contains(&index) {
            return Err(error("state read after take"));
        }
        if self
            .signature
            .actor
            .is_some_and(|actor| self.declarations.actors[actor].pipe.is_some())
            && self.signature.name.starts_with("$actor_init_")
        {
            return Err(error(
                "emitting actor init reads parameters before publishing state",
            ));
        }
        let schema = self.state_option_schema(ty)?;
        let root = MAX_LOCALS + index;
        let op = CliOp::ActorStateGet(index, schema, false);
        let mut value = self.cli_value(ty, op, vec![]);
        if ty.owner() {
            value.access = Access::Read;
            value.root = Some(root);
            value.place = Some(root);
            value.writable = mutable && self.state_guard.as_ref().is_some_and(|(_, write)| *write);
            self.temporary_loans.insert(root);
        }
        Ok(value)
    }
    pub(super) fn generic_state_take(
        &mut self,
        index: usize,
        ty: Ty,
        mutable: bool,
    ) -> Result<TypedValue, String> {
        if !self.signature.actor.is_some_and(|id| {
            self.declarations.actors[id]
                .generic
                .as_ref()
                .is_some_and(|g| g.v2)
        }) || !mutable
            || !ty.owner()
            || !self.state_guard.as_ref().is_some_and(|(_, write)| *write)
            || self.temporary_loans.contains(&(MAX_LOCALS + index))
            || !self.state_taken.insert(index)
        {
            return Err(error("state take requires exclusive owned field"));
        }
        // A failure between the take and the set would enter the handler with
        // an empty slot that the checker believes is occupied.
        if !self.exceptional_ownership.is_empty() {
            return Err(error("critical state take cannot occur inside try"));
        }
        let schema = self.state_option_schema(ty)?;
        Ok(self.cli_value(ty, CliOp::ActorStateGet(index, schema, true), vec![]))
    }
    pub(super) fn generic_state_set(
        &mut self,
        index: usize,
        ty: Ty,
        value: Value,
    ) -> Result<TypedValue, String> {
        if self.mail_actor().is_some() {
            let actor = self.signature.actor.expect("mail actor state");
            let write = self.mail_state_write(actor, index, ty, value)?;
            return Ok(TypedValue::plain(Ty::Void, write));
        }
        let schema = self.state_option_schema(ty)?;
        if self
            .signature
            .actor
            .is_some_and(|actor| self.declarations.actors[actor].pipe.is_some())
            && !self.signature.name.starts_with("$actor_init_")
        {
            return Err(error(
                "emitting actor persistent state mutation requires initialization in this profile",
            ));
        }
        self.state_taken.remove(&index);
        if matches!(ty, Ty::Int | Ty::Double | Ty::Bool) {
            return Ok(self.cli_value(Ty::Void, CliOp::ActorScalarStateSet(index), vec![value]));
        }
        Ok(self.cli_value(Ty::Void, CliOp::ActorStateSet(index, schema), vec![value]))
    }
    pub(super) fn lower_actor_match(
        &mut self,
        scope: &mut Scope,
        target: &Expr,
        arms: &[(TypeSyntax, String, Vec<Stmt>)],
    ) -> Result<(Vec<Instruction>, bool), String> {
        if self.mail_actor().is_some() {
            return self.mail_match(scope, target, arms);
        }
        let actor = self
            .signature
            .actor
            .ok_or_else(|| error("actor protocol match outside receive"))?;
        let contract = self.declarations.actors[actor]
            .generic
            .as_ref()
            .ok_or_else(|| error("actor protocol match contract"))?;
        let receiver = self.expression(scope, target)?;
        if receiver.ty != contract.message || !matches!(receiver.ty, Ty::Union(_)) {
            return Err(error("protocol match requires typed union mail"));
        }
        if arms.len() != contract.protocols.len() {
            return Err(error("nonexhaustive actor message match"));
        }
        let local = self.bind(
            scope,
            format!("$mail_match{}", self.locals),
            receiver.ty,
            Access::Copy,
            BindingFlavor::Read,
            None,
        )?;
        let mut code = vec![Instruction::Let(local, receiver.value)];
        let mut chain = vec![Instruction::Panic(Value::Text(
            "invalid actor protocol".into(),
        ))];
        let mut seen = HashSet::new();
        let mut all_return = true;
        let mut continuing_reply = false;
        let before = self.claimed_http;
        let mut moved = scope.clone();
        let mut continuing: Option<Scope> = None;
        for (ty, name, body) in arms.iter().rev() {
            let Ty::Class(class) = self.declarations.resolve_type(self.signature.unit, ty)? else {
                return Err(error("nominal protocol match arm"));
            };
            let ordinal = contract
                .protocols
                .iter()
                .position(|p| p.message == class)
                .ok_or_else(|| error("unknown actor message arm"))?;
            if !seen.insert(ordinal) {
                return Err(error("duplicate actor message arm"));
            }
            self.reply_protocol = Some(ordinal);
            self.claimed_http = before;
            let mut arm_scope = scope.clone();
            let index = self.bind(
                &mut arm_scope,
                name.clone(),
                Ty::Class(class),
                Access::Read,
                BindingFlavor::Read,
                None,
            )?;
            let mut selected = vec![Instruction::Let(
                index,
                Value::Field((MAIL_SCHEMA - 1) as usize, 1, Box::new(Value::Local(local))),
            )];
            let taken = self.state_taken.clone();
            let (body, returned) = self.arm(&mut arm_scope, body)?;
            if !returned && self.state_taken != taken {
                return Err(error(
                    "critical state take must agree on every continuing branch",
                ));
            }
            self.state_taken = taken;
            selected.extend(body);
            all_return &= returned;
            if !returned {
                if let Some(previous) = &continuing {
                    self.check_request_join(scope, previous, &arm_scope)?;
                }
                Self::merge_moves(&mut moved, &arm_scope);
                continuing_reply |= self.claimed_http;
                continuing = Some(arm_scope);
            }
            let tag = Value::Field((MAIL_SCHEMA - 1) as usize, 2, Box::new(Value::Local(local)));
            chain = vec![Instruction::If(
                Value::Binary(
                    Binary::Eq,
                    Box::new(tag),
                    Box::new(Value::Int(ordinal as i64)),
                ),
                selected,
                chain,
            )];
        }
        self.reply_protocol = None;
        self.claimed_http = continuing_reply;
        Self::merge_moves(scope, &moved);
        code.extend(chain);
        Ok((code, all_return))
    }
    pub(super) fn generic_spawn(
        &mut self,
        scope: &mut Scope,
        actor: &TypeSyntax,
        args: &[Expr],
        capacity: Option<i64>,
        selection: SupervisorSelection,
    ) -> Result<TypedValue, String> {
        if selection == SupervisorSelection::Workers {
            let unit_index = self.signature.unit;
            let unit = &self.declarations.units[unit_index];
            if self.signature.actor.is_some()
                || scope.contains_key("workers")
                || unit.imports.contains_key("workers")
                || unit
                    .module
                    .as_ref()
                    .is_some_and(|(name, _)| name == "workers")
                || self
                    .declarations
                    .class_names
                    .contains_key(&(unit_index, "workers".into()))
                || self
                    .declarations
                    .actor_names
                    .contains_key(&(unit_index, "workers".into()))
                || self
                    .declarations
                    .interface_names
                    .contains_key(&(unit_index, "workers".into()))
                || self
                    .declarations
                    .function_names
                    .keys()
                    .any(|(u, name, _)| *u == unit_index && name == "workers")
            {
                return Err(error(
                    "E_SUPERVISOR_SELECTION: trusted workers supervisor is unavailable or shadowed",
                ));
            }
        }
        let id = self.declarations.actor_index(self.signature.unit, actor)?;
        self.only_started(id)?;
        if self.declarations.is_mail_actor(id) {
            return self.mail_spawn(scope, id, args, capacity, selection);
        }
        if let Some(pipe) = &self.declarations.actors[id].pipe {
            let capacity = capacity.unwrap_or(1);
            if capacity != 1 {
                return Err(error(
                    "stage mailbox resource profile requires capacity one",
                ));
            }
            if args.len() != pipe.init_types.len() {
                return Err(error("stage init arity"));
            }
            let mut values = vec![];
            for (arg, ty) in args.iter().zip(&pipe.init_types) {
                values.push(
                    self.expression_expected(scope, arg, Some(*ty))?
                        .expect(*ty, ty.owner())?,
                );
            }
            let ordinal = self.declarations.actors[..id]
                .iter()
                .filter(|a| a.pipe.is_some())
                .count();
            return Ok(self.cli_value(
                Ty::ActorRef(id),
                CliOp::PipeSpawn(ordinal, capacity, selection),
                values,
            ));
        }
        // The request-actor provider authenticates the root continuation.
        // A pipeline stage has a separate authenticated task-capable ABI
        // above. Do not accept a request spawn that could outlive or execute
        // outside its supported source-root admission authority.
        if selection == SupervisorSelection::Workers
            && (self.signature.name != "main"
                || self.signature.unit + 1 != self.declarations.files()
                || self.signature.owner.is_some()
                || self.signature.public != Visibility::Public
                || !self.signature.params.is_empty())
        {
            return Err(error(
                "E_SUPERVISOR_SELECTION: request actor worker admission requires the source root main",
            ));
        }
        if capacity.is_some() {
            return Err(error(
                "mailbox resource policy not supported on request actor profile",
            ));
        }
        let contract = self.declarations.actors[id]
            .generic
            .as_ref()
            .ok_or_else(|| error("generic actor spawn contract"))?;
        if args.len() != contract.init_types.len() {
            return Err(error("actor init arity"));
        }
        let mut operands = Vec::new();
        for (arg, ty) in args.iter().zip(&contract.init_types) {
            operands.push(
                self.expression_expected(scope, arg, Some(*ty))?
                    .expect(*ty, ty.owner())?,
            );
        }
        // Its place among the unary actors, which have a table of their own.
        let descriptor = self.declarations.actors[..id]
            .iter()
            .filter(|a| a.generic.is_some())
            .count();
        Ok(self.cli_value(
            Ty::SpawnFuture(id),
            if contract.v2 {
                CliOp::ActorSpawnV2(descriptor, selection)
            } else {
                CliOp::ActorSpawn(descriptor, selection)
            },
            operands,
        ))
    }
    pub(super) fn generic_stop(
        &mut self,
        scope: &mut Scope,
        actor: &Expr,
    ) -> Result<TypedValue, String> {
        let actor = self.expression(scope, actor)?;
        let Ty::ActorRef(id) = actor.ty else {
            return Err(error("stop! requires ActorRef"));
        };
        if self.declarations.is_mail_actor(id) && self.state_guard.is_some() {
            return Err(error("E_STATE: stop! inside a critical state loan"));
        }
        Ok(self.cli_value(Ty::Void, CliOp::ActorStop, vec![actor.value]))
    }
    pub(super) fn generic_actor_method(
        &mut self,
        scope: &mut Scope,
        receiver: TypedValue,
        name: &str,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        match receiver.ty {
            Ty::TaskFuture(payload) => {
                let place = receiver
                    .place
                    .ok_or_else(|| error("task control requires local owner"))?;
                let name_of_owner = scope
                    .iter()
                    .find(|(_, b)| b.index == place && b.access == Access::Own)
                    .map(|(name, _)| name.clone())
                    .ok_or_else(|| error("task control requires owned handle"))?;
                if scope[&name_of_owner].task.projected && name != "cancel" {
                    return Err(no_control(name, &name_of_owner));
                }
                if !args.is_empty() {
                    return Err(error("task control arity"));
                }
                match name {
                    "get_ready" => {
                        let owner = scope.get_mut(&name_of_owner).unwrap();
                        if owner.task.result_consumed {
                            return Err(error(
                                "E_TASK_RESULT_CONSUMED: task result already consumed",
                            ));
                        }
                        owner.task.result_consumed = true;
                        self.record_exceptional_ownership(scope);
                        Ok(TypedValue::owned(Ty::TaskReady(payload), receiver.value))
                    }
                    "cancel" | "cancel_task" => {
                        // A completed join retires the runtime handle. Cancelling
                        // that terminal task is idempotent. Never send a stale ID.
                        if scope[&name_of_owner].task.joined {
                            return Ok(TypedValue::plain(Ty::Void, Value::Int(0)));
                        }
                        // Cancellation is part of the recursive value runtime,
                        // even when this task's own result is a plain scalar.
                        self.uses_arrays = true;
                        Ok(self.cli_value(Ty::Void, CliOp::TaskCancel, vec![receiver.value]))
                    }
                    _ => Err(error("unknown task control method")),
                }
            }
            // Where the Future comes from is known once every body is checked.
            Ty::Future(_) => {
                let owner = scope
                    .iter()
                    .find(|(_, b)| Some(b.index) == receiver.place && b.access == Access::Own)
                    .map(|(name, _)| name.as_str())
                    .ok_or_else(|| error("task control requires owned handle"))?;
                if name != "cancel" {
                    return Err(no_control(name, owner));
                }
                if !args.is_empty() {
                    return Err(error("task control arity"));
                }
                self.uses_arrays = true;
                Ok(self.cli_value(Ty::Void, CliOp::TaskCancel, vec![receiver.value]))
            }
            Ty::ActorRef(actor) if self.declarations.is_mail_actor(actor) => {
                self.mail_method(scope, actor, receiver.value, name, args)
            }
            Ty::ActorRef(actor) => {
                if self.declarations.actors[actor].pipe.is_some() {
                    if name != "get_done" || !args.is_empty() {
                        return Err(error("emitting actor only exposes DONE capability"));
                    }
                    return Ok(TypedValue::owned(Ty::DoneFuture, receiver.value));
                }
                let contract = self.declarations.actors[actor]
                    .generic
                    .as_ref()
                    .ok_or_else(|| error("generic actor reference contract"))?;
                match name {
                    "request" | "ask" => {
                        let (message, timeout) = match args {
                            [message] => (message, None),
                            [message, Expr::NamedArg(label, value)]
                                if name == "ask" && label == "timeout_ms" =>
                            {
                                (message, Some(value))
                            }
                            _ => {
                                return Err(error(
                                    "expected message and optional timeout_ms on ask",
                                ));
                            }
                        };
                        let message = self.expression(scope, message)?;
                        let Ty::Class(class) = message.ty else {
                            return Err(error("actor request requires nominal owner"));
                        };
                        let (ordinal, protocol) = contract
                            .protocols
                            .iter()
                            .enumerate()
                            .find(|(_, p)| p.message == class)
                            .ok_or_else(|| error("message outside actor receives contract"))?;
                        let reply = protocol.reply;
                        let message = message.expect(Ty::Class(class), true)?;
                        let Ty::Result(result) =
                            self.declarations.result_type(reply, Ty::RequestError)
                        else {
                            unreachable!()
                        };
                        let mut operands = vec![receiver.value, message];
                        if let Some(timeout) = timeout {
                            operands.push(self.expression(scope, timeout)?.expect(Ty::Int, false)?);
                        }
                        Ok(self.cli_value(
                            if contract.v2 {
                                Ty::RequestFutureV2(result)
                            } else {
                                Ty::RequestFuture(result)
                            },
                            if contract.v2 {
                                CliOp::ActorRequestV2(ordinal)
                            } else {
                                CliOp::ActorRequest
                            },
                            operands,
                        ))
                    }
                    "get_done" => {
                        if !args.is_empty() {
                            return Err(error("ActorRef.get_done arity"));
                        }
                        Ok(TypedValue::owned(Ty::DoneFuture, receiver.value))
                    }
                    _ => Err(error(
                        "ActorRef exposes request or get_done, no direct methods",
                    )),
                }
            }
            Ty::GenericMail(_) | Ty::UnionMail(_) if matches!(name, "respond_with" | "reply") => {
                let actor = self
                    .signature
                    .actor
                    .ok_or_else(|| error("reply capability outside receive"))?;
                let signature = &self.declarations.actors[actor];
                let contract = signature
                    .generic
                    .as_ref()
                    .ok_or_else(|| error("generic reply contract"))?;
                if signature.unary || self.claimed_http {
                    return Err(error("duplicate or wrong-mode explicit reply"));
                }
                let [reply] = args else {
                    return Err(error("respond_with arity"));
                };
                let ordinal = self
                    .reply_protocol
                    .or_else(|| (contract.protocols.len() == 1).then_some(0))
                    .ok_or_else(|| error("union mail reply requires narrowed protocol"))?;
                let expected = contract.protocols[ordinal].reply;
                let reply = self
                    .expression_expected(scope, reply, Some(expected))?
                    .expect(expected, expected.owner())?;
                self.claimed_http = true;
                let result = self.declarations.result_type(Ty::Void, Ty::ReplyError);
                let mail = Value::Field((MAIL_SCHEMA - 1) as usize, 0, Box::new(receiver.value));
                Ok(self.cli_value(
                    result,
                    if contract.v2 {
                        CliOp::ActorStageReplyV2(Declarations::sum_schema(result).unwrap())
                    } else {
                        CliOp::ActorStageReply(Declarations::sum_schema(result).unwrap())
                    },
                    vec![mail, reply],
                ))
            }
            _ => Err(error("unknown actor capability method")),
        }
    }
    /// Task record handles are local to a task's arena. Submit only scalar
    /// fields through the existing capture ABI and reconstruct the record in
    /// the child on entry, without re-running constructors or initializers.
    /// The caller first proves Sendable and consumes the entire source owner.
    fn capture_record(
        &mut self,
        ty: Ty,
        source: Value,
        captures: &mut Vec<(usize, Ty)>,
        arguments: &mut Vec<Value>,
    ) -> Result<Value, String> {
        match ty {
            Ty::Class(class) => {
                let mut mask = 0;
                let mut values = vec![];
                for (index, field) in self.declarations.classes[class].fields.iter().enumerate() {
                    if field.mutable {
                        mask |= 1 << index;
                    }
                    let read = if field.ty == Ty::Text {
                        Value::TextField(class, index, Box::new(source.clone()))
                    } else {
                        Value::Field(class, index, Box::new(source.clone()))
                    };
                    values.push(self.capture_record(field.ty, read, captures, arguments)?);
                }
                Ok(Value::New(class, mask, values))
            }
            Ty::Int | Ty::Bool | Ty::Double | Ty::Text => {
                if self.locals >= MAX_LOCALS {
                    return Err(error("E_TASK_CAPTURE: child local limit"));
                }
                let slot = self.locals;
                self.locals += 1;
                self.local_types.push(ty);
                captures.push((slot, ty));
                arguments.push(source);
                Ok(Value::Local(slot))
            }
            _ => Err(error("E_TASK_CAPTURE: unsupported owned field transfer")),
        }
    }
    pub(super) fn generic_task(
        &mut self,
        scope: &mut Scope,
        requested: Option<Ty>,
        body: &[Stmt],
    ) -> Result<TypedValue, String> {
        // An ordinary function starts a task in the scope of its caller.
        let ordinary = self.signature.actor.is_none()
            && !self.signature.routine
            && self.signature.constructor.is_none()
            && self.member_suspends.is_none();
        if !(self.can_suspend() || ordinary) || self.state_guard.is_some() {
            return Err(error("task admission requires suspendable owner scope"));
        }
        let signature = Signature {
            checked_on_call: false,
            copy: false,
            name: "$task".into(),
            unit: self.signature.unit,
            owner: None,
            constructor: None,
            public: Visibility::Private,
            routine: false,
            suspends: true,
            actor: None,
            instance_receiver: false,
            implicit_receiver: false,
            params: vec![],
            result: requested.unwrap_or(Ty::Void),
            named_lifetime: None,
            body: vec![],
        };
        let mut task_scope = scope
            .iter()
            .filter(|(_, binding)| {
                matches!(binding.ty, Ty::Class(_))
                    || !binding.moved
                        && (matches!(
                            binding.ty,
                            Ty::Int
                                | Ty::Double
                                | Ty::Bool
                                | Ty::Text
                                | Ty::ActorRef(_)
                                | Ty::Channel(_)
                        ) || (binding.ty.nio_capability()
                            && binding.access == Access::Own
                            && binding.loan_root.is_none()))
            })
            .map(|(name, binding)| {
                let mut binding = binding.clone();
                // A task that takes a socket over gets no more rights than the
                // name it took it from.
                if !binding.ty.nio_capability() {
                    binding.flavor = BindingFlavor::Read;
                }
                binding.end_loans();
                (name.clone(), binding)
            })
            .collect::<Scope>();
        let mut inner = Checker {
            declarations: self.declarations,
            signature: &signature,
            locals: self.locals,
            local_types: self.local_types.clone(),
            uses_text: false,
            uses_arrays: false,
            uses_stdout: false,
            uses_process: false,
            uses_http: false,
            awaits_future: false,
            uses_cli: true,
            uses_channel_probe: false,
            uses_nio: false,
            uses_files: false,
            tail_initial_reads: 0,
            channel_reads: 0,
            tasks: Vec::new(),
            lambdas: Vec::new(),
            lambda_base: self.lambda_base + self.lambdas.len(),
            stream_plans: vec![],
            pipe_plans: vec![],
            task_base: self.task_base + self.tasks.len(),
            capture_limit: Some(self.locals),
            return_type: requested,
            external_reads: Vec::new(),
            kept_variables: self.kept_variables.clone(),
            lends_lambda: false,
            uses_pop: false,
            uses_codepoints: false,
            uses_double_text: false,
            uses_split: false,
            uses_dispatch: false,
            uses_array_set: false,
            serve_callbacks: HashSet::new(),
            claimed_http: false,
            reply_protocol: None,
            state_taken: HashSet::new(),
            in_init: false,
            state_arrays: BTreeMap::new(),
            state_guard: None,
            migration_source: None,
            actor_member_stack: vec![],
            member_effects: None,
            member_suspends: None,
            loop_edges: Vec::new(),
            exceptional_ownership: Vec::new(),
            caught: Vec::new(),
            enclosing_loans: EnclosingLoans::default(),
            needs: Default::default(),
            arm_needs: Default::default(),
            handler_needs: Default::default(),
            value_needs: None,
            cleanup_suspends: true,
            uses_cleanup: false,
            in_cleanup: false,
            loan_control_depth: 0,
            task_blocks: 0,
            moves_controls: false,
            temporary_loans: HashSet::new(),
            temporary_field_loans: HashSet::new(),
            temporary_exclusive: HashSet::new(),
            suspension_count: 0,
            audit: None,
            checked_rows: HashSet::new(),
            receiver_effects: None,
            owned_parameters: HashSet::new(),
            inferring: false,
            site: self.site,
        };
        let (mut instructions, returned) = inner.statements(&mut task_scope, body)?;
        let result = inner.return_type.unwrap_or(Ty::Void);
        let shape = self.declarations.actor_value_shape(result).ok();
        let layout = self.declarations.actor_value_layout(result)?;
        if !returned {
            if result != Ty::Void {
                return Err(error("E_TASK_RETURN_TYPE: task has no return on all paths"));
            }
            instructions.push(Instruction::Return(None));
        }
        if inner.uses_http || !inner.serve_callbacks.is_empty() {
            return Err(error("task HTTP host profile unavailable"));
        }
        let indexes = std::mem::take(&mut inner.external_reads);
        if let Some(audit) = &mut self.audit
            && (!indexes.is_empty() || inner.local_types[self.locals..].iter().any(|ty| ty.owner()))
        {
            audit.unsupported(
                "task body/owner captures outside bounded scalar task ownership observation",
            );
        }
        let mut captures = vec![];
        let mut arguments = vec![];
        let mut entry = vec![];
        for index in indexes {
            let ty = self.local_types[index];
            if matches!(ty, Ty::Class(_)) {
                let (name, owner) = scope
                    .iter()
                    .find(|(_, binding)| binding.index == index)
                    .ok_or_else(|| error("E_TASK_CAPTURE: missing owner"))?;
                if owner.access != Access::Own || owner.loan_root.is_some() {
                    return Err(error(
                        "E_TASK_BORROW_ESCAPE: task requires an independent owner",
                    ));
                }
                self.declarations.actor_value_layout(ty)?;
                let name = name.clone();
                let source = self.consume(scope, &name)?;
                let record =
                    inner.capture_record(ty, source.value, &mut captures, &mut arguments)?;
                entry.push(Instruction::Let(index, record));
            } else {
                captures.push((index, ty));
                arguments.push(Value::Local(index));
            }
        }
        // Both native scheduler entry points admit at most sixteen words.
        if captures.len() > 16 {
            return Err(error("E_TASK_CAPTURE: task capture limit"));
        }
        entry.append(&mut instructions);
        let mut actor_mask = 0u64;
        let mut text_mask = 0u64;
        let mut channel_mask = 0u64;
        let mut nio_masks = [0u64; 3];
        for (bit, (index, ty)) in captures.iter().enumerate() {
            if matches!(ty, Ty::ActorRef(_)) {
                actor_mask |= 1 << bit;
            } else if *ty == Ty::Text {
                text_mask |= 1 << bit;
            } else if matches!(ty, Ty::Channel(_)) {
                channel_mask |= 1 << bit;
            }
            if ty.nio_capability() {
                let direction = match ty {
                    Ty::NioConnection => 0,
                    Ty::NioReader => 1,
                    Ty::NioWriter => 2,
                    _ => unreachable!(),
                };
                nio_masks[direction] |= 1 << bit;
                let name = scope
                    .iter()
                    .find(|(_, b)| b.index == *index)
                    .map(|(name, _)| name.clone())
                    .ok_or_else(|| error("NIO task capture owner"))?;
                self.consume(scope, &name)?;
            }
            self.note_capture(*index);
        }
        self.adopt_uses(&inner);
        self.uses_cli = true;
        self.lambdas.extend(inner.lambdas);
        let spawns_tasks = !inner.tasks.is_empty();
        self.tasks.extend(inner.tasks);
        let index = self.task_base + self.tasks.len();
        let function = Function {
            routine: false,
            suspends: true,
            spawns_tasks,
            gives_task: false,
            actor: None,
            result,
            parameters: 0,
            locals: inner.locals,
            local_types: inner.local_types,
            body: entry,
        };
        let v3 = nio_masks != [0; 3];
        let v2 = v3
            || shape.is_none()
            || channel_mask != 0
            || self
                .declarations
                .actors
                .iter()
                .any(|actor| actor.generic.as_ref().is_some_and(|g| g.v2));
        self.tasks.push(TaskSignature {
            function,
            captures,
            layout: v2.then(|| layout.clone()),
        });
        function::stays_here(result)?;
        let Ty::Future(payload) = self.declarations.future_type(result) else {
            unreachable!()
        };
        Ok(TypedValue::owned(
            Ty::TaskFuture(payload),
            if v3 {
                Value::TaskSpawnV3(
                    index,
                    layout,
                    actor_mask,
                    text_mask,
                    channel_mask,
                    nio_masks,
                    arguments,
                )
            } else if v2 {
                Value::TaskSpawnV2(
                    index,
                    layout,
                    actor_mask,
                    text_mask,
                    channel_mask,
                    arguments,
                )
            } else {
                Value::TaskSpawn(index, shape.unwrap(), actor_mask, text_mask, arguments)
            },
        ))
    }
    pub(super) fn generic_await(&mut self, value: TypedValue) -> Result<TypedValue, String> {
        if value.access != Access::Own {
            return Err(error("await requires owned actor future"));
        }
        if let Ty::CallFuture(index) = value.ty {
            let ty = self.declarations.future_types.borrow()[index];
            let value = Value::Await(ty, Box::new(value.value));
            return Ok(if ty.owner() {
                TypedValue::owned(ty, value)
            } else {
                TypedValue::plain(ty, value)
            });
        }
        if value.ty == Ty::StreamSinkFuture {
            return Ok(TypedValue::plain(
                Ty::Void,
                Value::Await(Ty::Void, Box::new(value.value)),
            ));
        }
        if value.ty == Ty::StreamCloseFuture {
            return Ok(TypedValue::plain(Ty::Void, value.value));
        }
        if let Ty::StreamFuture(id) = value.ty {
            let ty = Ty::Result(id);
            return Ok(TypedValue::owned(
                ty,
                Value::Await(ty, Box::new(value.value)),
            ));
        }
        let (ty, op) = match value.ty {
            Ty::SpawnFuture(actor) => {
                if self.declarations.is_mail_actor(actor)
                    || self.declarations.actors[actor]
                        .generic
                        .as_ref()
                        .is_some_and(|g| g.v2)
                {
                    (Ty::ActorRef(actor), CliOp::ActorAwaitSpawn)
                } else {
                    return Ok(TypedValue::plain(Ty::ActorRef(actor), value.value));
                }
            }
            Ty::RequestFuture(result) => (
                Ty::Result(result),
                CliOp::ActorAwaitRequest(Declarations::sum_schema(Ty::Result(result)).unwrap()),
            ),
            Ty::RequestFutureV2(result) => (
                Ty::Result(result),
                CliOp::ActorAwaitRequestV2(Declarations::sum_schema(Ty::Result(result)).unwrap()),
            ),
            Ty::DoneFuture => (Ty::Void, CliOp::ActorAwaitDone),
            Ty::PipeDoneFuture(result) => (
                Ty::Result(result),
                CliOp::PipeAwaitDone(Declarations::sum_schema(Ty::Result(result)).unwrap()),
            ),
            Ty::PipeEmitFuture => {
                return Ok(TypedValue::plain(
                    Ty::Void,
                    Value::Await(Ty::Void, Box::new(value.value)),
                ));
            }
            Ty::TaskFuture(payload) | Ty::TaskReady(payload) => (
                self.declarations.future_types.borrow()[payload],
                CliOp::TaskAwait,
            ),
            _ => return Err(error("actor future type")),
        };
        self.uses_cli = true;
        let pending = Value::Cli(op, vec![value.value]);
        let awaited = Value::Await(ty, Box::new(pending));
        Ok(if ty.owner() {
            TypedValue::owned(ty, awaited)
        } else {
            TypedValue::plain(ty, awaited)
        })
    }
}
