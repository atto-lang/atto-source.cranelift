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
        "E_TASK_CONTROL_TARGET: a Future has no {name}; if {owner} is a task, declare it without a type, or as a TaskFuture"
    ))
}
/// An error in a layout. Must match ORES_SOURCE_VALUE_ERROR.
const ERROR_VALUE: u32 = 11;
/// A value that is one of several records, such as a function value, in a layout. Must
/// match ORES_SOURCE_VALUE_FUNCTION.
const FUNCTION_VALUE: u32 = 12;
/// A Future that a task gets or brings: only its handle moves.
const FUTURE_VALUE: u32 = 13;

/// The code that runs before a task, and for each value that the task takes along its
/// name, the channel it goes through and how the task holds it.
type Carried = (Vec<Instruction>, Vec<(String, String, BindingFlavor)>);

/// Where a value goes, which decides what it may be.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Goes {
    /// To an actor.
    Mail,
    /// To or from a task: also errors, products, Futures and `Sendable`
    /// functions.
    Task,
    /// Nowhere. An actor or a waiting function keeps it: also values that are one of
    /// several records, which are function values, kept calls and objects behind an
    /// interface.
    Stays,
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
        self.value_layout(ty, Goes::Mail)
    }
    /// What goes to or comes from a task, also through a channel. That may hold
    /// `Sendable` functions, which `settle_functions` fills in at the end.
    pub(super) fn task_value_layout(&self, ty: Ty) -> Result<ActorValueLayout, String> {
        self.value_layout(ty, Goes::Task)
    }
    /// Gives each function value and error in `layout` the records that it can be.
    /// That is known once every function value of the program has been checked.
    pub(super) fn settle_functions(&self, layout: &mut ActorValueLayout) -> Result<(), String> {
        let mut known = BTreeMap::new();
        let mut at = 0;
        while at < layout.nodes.len() {
            let node = &layout.nodes[at];
            let of_errors =
                node.kind == ERROR_VALUE && node.child_count == 0 && !self.errors.is_empty();
            let of_functions = node.kind == FUNCTION_VALUE && node.schema != 0;
            if !of_errors && !of_functions {
                at += 1;
                continue;
            }
            // `None` stands for errors, which are alike everywhere.
            let ty = of_functions.then(|| node.schema as usize - 1);
            if of_functions {
                layout.nodes[at].schema = 0;
            }
            let records = match ty {
                Some(ty) => (self.records.borrow().iter())
                    .filter(|record| record.of == Ty::Worker(ty))
                    .map(|record| (record.class, record.fields.clone()))
                    .collect(),
                None => self.error_records(),
            };
            if let Some(&(child_begin, child_count)) = known.get(&ty) {
                layout.nodes[at].child_begin = child_begin;
                layout.nodes[at].child_count = child_count;
                at += 1;
                continue;
            }
            let mut children = Vec::new();
            for (record, fields) in records {
                let mut edges = Vec::new();
                for field in fields {
                    let inner = self.task_value_layout(field)?;
                    let (nodes, steps) = (layout.nodes.len() as u64, layout.edges.len() as u64);
                    layout
                        .edges
                        .extend(inner.edges.iter().map(|edge| edge + nodes));
                    layout.nodes.extend(inner.nodes.into_iter().map(|mut node| {
                        node.child_begin += steps;
                        node
                    }));
                    edges.push(nodes + inner.root);
                }
                children.push(layout.nodes.len() as u64);
                layout.nodes.push(ActorValueNode {
                    kind: 4,
                    schema: record as i64 + 1,
                    child_begin: layout.edges.len() as u64,
                    child_count: edges.len() as u64,
                    writable_fields: 0,
                });
                layout.edges.extend(edges);
            }
            let place = (layout.edges.len() as u64, children.len() as u64);
            layout.edges.extend(children);
            (layout.nodes[at].child_begin, layout.nodes[at].child_count) = place;
            known.insert(ty, place);
            if layout.nodes.len() > 1024 {
                return Err(error(
                    "E_FUNCTION_TYPE: too many function values for one Sendable function type",
                ));
            }
            at += 1;
        }
        Ok(())
    }
    pub(super) fn value_layout(&self, ty: Ty, goes: Goes) -> Result<ActorValueLayout, String> {
        fn visit(
            d: &Declarations,
            goes: Goes,
            ty: Ty,
            stack: &mut Vec<Ty>,
            layout: &mut ActorValueLayout,
        ) -> Result<u64, String> {
            if stack.contains(&ty) || stack.len() > 32 || layout.nodes.len() >= 512 {
                return Err(error("recursive or excessive Sendable value shape"));
            }
            stack.push(ty);
            if goes == Goes::Stays
                && matches!(
                    ty,
                    Ty::Interface(_) | Ty::Function(_) | Ty::Worker(_) | Ty::Future(_)
                )
            {
                let children = one_of(d, ty, stack, layout)?;
                if children.is_empty() {
                    return Err(error("nothing of this type is ever made"));
                }
                stack.pop();
                return Ok(node(layout, (FUNCTION_VALUE, 0, children, 0)));
            }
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
                Ty::Future(_) | Ty::TaskFuture(_) if goes == Goes::Task => {
                    (FUTURE_VALUE, 0, vec![], 0)
                }
                // `settle_functions` turns the number into the records.
                Ty::Worker(id) if goes == Goes::Task => (FUNCTION_VALUE, id as i64 + 1, vec![], 0),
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
                Ty::Product(id) | Ty::OwningProduct(id) if goes != Goes::Mail => {
                    let parts = d.product_types.borrow()[id].clone();
                    (4, Declarations::product_schema(id), parts, 0)
                }
                // Who failed, the code and the message.
                Ty::RequestError => (4, REQUEST_ERROR_SCHEMA, vec![Ty::Int, Ty::Int, Ty::Text], 0),
                // Its class, which `Program::error_layouts` lists, is in the record.
                Ty::Error | Ty::ErrorClass(_) if goes != Goes::Mail => {
                    (ERROR_VALUE, ERROR_SCHEMA, vec![], 0)
                }
                _ => return Err(error("non-Sendable actor/task transfer shape")),
            };
            let mut edges = Vec::new();
            for child in children {
                edges.push(visit(d, goes, child, stack, layout)?);
            }
            stack.pop();
            Ok(node(layout, (kind, schema, edges, writable_fields)))
        }
        fn node(
            layout: &mut ActorValueLayout,
            (kind, schema, children, writable_fields): (u32, i64, Vec<u64>, u64),
        ) -> u64 {
            let child_begin = layout.edges.len() as u64;
            let child_count = children.len() as u64;
            layout.edges.extend(children);
            layout.nodes.push(ActorValueNode {
                kind,
                schema,
                child_begin,
                child_count,
                writable_fields,
            });
            layout.nodes.len() as u64 - 1
        }
        /// The records that a value of this type can be, each with its own schema.
        fn one_of(
            d: &Declarations,
            ty: Ty,
            stack: &mut Vec<Ty>,
            layout: &mut ActorValueLayout,
        ) -> Result<Vec<u64>, String> {
            let mut children = Vec::new();
            if let Ty::Interface(interface) = ty {
                for class in 0..d.classes.len() {
                    if d.implements.contains(&(class, interface)) {
                        children.push(visit(d, Goes::Stays, Ty::Class(class), stack, layout)?);
                    }
                }
                return Ok(children);
            }
            for record in d.records.borrow().iter().filter(|record| record.of == ty) {
                let fields = record.fields.iter();
                let fields = fields
                    .map(|field| visit(d, Goes::Stays, *field, stack, layout))
                    .collect::<Result<Vec<_>, _>>()?;
                children.push(node(layout, (4, record.class as i64 + 1, fields, 0)));
            }
            Ok(children)
        }
        let mut layout = ActorValueLayout {
            nodes: vec![],
            edges: vec![],
            root: 0,
        };
        layout.root = visit(self, goes, ty, &mut vec![], &mut layout)?;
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
impl Declarations {
    /// Each message of a request actor with the answer that it names.
    pub(super) fn actor_protocols(
        &self,
        message: Ty,
        reply: Ty,
    ) -> Result<Vec<ActorProtocol>, String> {
        let allowed = self.union_members(reply);
        let mut protocols: Vec<ActorProtocol> = Vec::new();
        for request in self.union_members(message) {
            let Ty::Class(class) = request else {
                return Err(error("UnaryRequest payload must be nominal"));
            };
            let response = *self
                .unary_requests
                .get(&class)
                .ok_or_else(|| error("nominal UnaryRequest required"))?;
            if !allowed.contains(&response) {
                return Err(error("declared actor reply differs from nominal contract"));
            }
            protocols.push(ActorProtocol {
                message: class,
                reply: response,
                payload_layout: self.actor_value_layout(request)?,
                reply_layout: self.actor_value_layout(response)?,
            });
        }
        if allowed
            .iter()
            .any(|ty| !protocols.iter().any(|protocol| protocol.reply == *ty))
        {
            return Err(error("unused actor sends contract"));
        }
        Ok(protocols)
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
        scope: &Scope,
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
            if matches!(ty, Ty::Class(_)) || self.declarations.state_cells(ty).is_none() {
                return self.mail_state_owner(scope, index, ty, mutable);
            }
            return self.mail_state_read(index, ty);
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
                let known = !scope[&name_of_owner].task_as_future;
                if !known && name != "cancel" {
                    return Err(no_control(name, &name_of_owner));
                }
                if !args.is_empty() {
                    return Err(error("task control arity"));
                }
                match name {
                    "get_ready" => {
                        let owner = scope.get_mut(&name_of_owner).unwrap();
                        if owner.task_result_consumed {
                            return Err(error("task result already consumed"));
                        }
                        owner.task_result_consumed = true;
                        self.record_exceptional_ownership(scope);
                        Ok(TypedValue::owned(Ty::TaskReady(payload), receiver.value))
                    }
                    "cancel" | "cancel_task" => {
                        // Cancellation is part of the recursive value runtime,
                        // even when this task's own result is a plain scalar.
                        self.uses_arrays = true;
                        Ok(
                            self.cli_value(
                                Ty::Void,
                                CliOp::TaskCancel(known),
                                vec![receiver.value],
                            ),
                        )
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
                Ok(self.cli_value(Ty::Void, CliOp::TaskCancel(false), vec![receiver.value]))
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
                    "send" => {
                        let (message, timeout) = match args {
                            [message] => (message, None),
                            [message, Expr::NamedArg(label, value)] if label == "timeout_ms" => {
                                (message, Some(value))
                            }
                            _ => {
                                return Err(error(
                                    "expected message and optional timeout_ms on send",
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
                    "request" | "ask" => Err(error(mail::NO_REQUEST)),
                    _ => Err(error("ActorRef exposes send and get_done only")),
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
    /// A task reads scalars, strings and channels of the code around it. Anything
    /// else that it uses goes through a channel for one value, and so is copied:
    /// the task has its own memory. An object moves.
    fn carry_into_task(&mut self, scope: &mut Scope, body: &[Stmt]) -> Result<Carried, String> {
        let (mut code, mut carried) = (Vec::new(), Vec::new());
        for name in function::free_names(std::iter::empty(), body)? {
            let Some(binding) = scope.get(&name) else {
                continue;
            };
            // Of a task declared as a Future, only the result goes along.
            let ty = match binding.ty {
                Ty::TaskFuture(at) if binding.task_as_future => Ty::Future(at),
                ty => ty,
            };
            let shared = matches!(
                ty,
                Ty::Int | Ty::Double | Ty::Bool | Ty::Text | Ty::ActorRef(_) | Ty::Channel(_)
            );
            if binding.moved || shared || self.declarations.must_use(ty).is_some() {
                continue;
            }
            if matches!(ty, Ty::TaskFuture(_)) {
                return Err(error(format!(
                    "E_TASK_CAPTURE: {name} can cancel its task, so another task cannot capture it; declare it as a Future to pass only its result"
                )));
            }
            let Ok(layout) = self.declarations.task_value_layout(ty) else {
                continue;
            };
            let moves = ty.owner() && !self.declarations.copy_sum(ty);
            if moves && binding.access != Access::Own {
                return Err(error(format!(
                    "E_TASK_CAPTURE: {name} is only lent here, so a task cannot take it; take it as a rebind parameter"
                )));
            }
            let flavor = match moves && binding.flavor.writable() {
                true => BindingFlavor::MutableValue,
                false => BindingFlavor::Read,
            };
            let holder = self.declarations.channel_type(ty);
            let channel = format!("$carried{}", self.locals);
            let local = self.bind(
                scope,
                channel.clone(),
                holder,
                Access::Copy,
                BindingFlavor::Read,
                None,
            )?;
            let one = Box::new(Value::Int(1));
            code.push(Instruction::Let(local, Value::ChannelNew(layout, one)));
            let write = Expr::TryChannelWrite(
                Box::new(Expr::Name(channel.clone())),
                Box::new(match (moves, ty.owner()) {
                    (true, _) => Expr::Prefix("take!".into(), Box::new(Expr::Name(name.clone()))),
                    (_, true) => Expr::Prefix("copy!".into(), Box::new(Expr::Name(name.clone()))),
                    _ => Expr::Name(name.clone()),
                }),
            );
            let written = self.expression(scope, &write)?;
            code.push(Instruction::Eval(written.value));
            carried.push((name, channel, flavor));
        }
        Ok((code, carried))
    }
    /// The first step of the task: takes `name` out of its channel.
    fn receive_carried(
        &mut self,
        scope: &mut Scope,
        name: &str,
        channel: &str,
        flavor: BindingFlavor,
    ) -> Result<Instruction, String> {
        let read = Expr::Prefix("try readch".into(), Box::new(Expr::Name(channel.into())));
        let first = Expr::Call(
            Box::new(Expr::Member(Box::new(read), "unwrap".into())),
            vec![],
        );
        let value = self.expression(scope, &first)?;
        let local = self.bind(scope, name.to_owned(), value.ty, value.access, flavor, None)?;
        Ok(Instruction::Let(local, value.value))
    }
    pub(super) fn generic_task(
        &mut self,
        scope: &mut Scope,
        result: Ty,
        body: &[Stmt],
    ) -> Result<TypedValue, String> {
        if !self.can_start() {
            return Err(error("task admission requires suspendable owner scope"));
        }
        let shape = self.declarations.actor_value_shape(result).ok();
        let layout = self.declarations.task_value_layout(result)?;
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
            result,
            named_lifetime: None,
            body: vec![],
        };
        let (before, carried) = self.carry_into_task(scope, body)?;
        let mut task_scope = scope
            .iter()
            .filter(|(_, binding)| {
                !binding.moved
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
            starts_channels: false,
            uses_futures: false,
            uses_nio: false,
            uses_files: false,
            uses_http_get: false,
            uses_durable_calls: false,
            uses_env: false,
            tail_initial_reads: 0,
            channel_reads: 0,
            tasks: Vec::new(),
            lambdas: Vec::new(),
            lambda_base: self.lambda_base + self.lambdas.len(),
            stream_plans: vec![],
            pipe_plans: vec![],
            task_base: self.task_base + self.tasks.len(),
            capture_limit: Some(self.locals),
            external_reads: HashSet::new(),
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
            message_arms: Vec::new(),
            state_taken: HashSet::new(),
            in_init: false,
            state_owners: BTreeMap::new(),
            state_guard: None,
            migration_source: None,
            actor_member_stack: vec![],
            member_effects: None,
            member_suspends: None,
            loop_edges: Vec::new(),
            exceptional_ownership: Vec::new(),
            given: Vec::new(),
            caught: Vec::new(),
            enclosing_loans: EnclosingLoans::default(),
            needs: Default::default(),
            arm_needs: Default::default(),
            handler_needs: Default::default(),
            value_needs: None,
            around_value: liveness::Needs::default(),
            cleanup_suspends: true,
            callback_waits: true,
            uses_cleanup: false,
            in_cleanup: false,
            loan_control_depth: 0,
            task_blocks: 0,
            moves_controls: false,
            reads_part: false,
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
            calling: names::Calling::default(),
        };
        let mut opening = Vec::new();
        for (name, channel, flavor) in &carried {
            let received = inner.receive_carried(&mut task_scope, name, channel, *flavor)?;
            opening.push(received);
        }
        let (body, returned) = inner.statements(&mut task_scope, body)?;
        let mut instructions = opening;
        instructions.extend(body);
        if !returned {
            if result != Ty::Void {
                return Err(error("task has no return on all paths"));
            }
            instructions.push(Instruction::Return(None));
        }
        if inner.uses_http || !inner.serve_callbacks.is_empty() {
            return Err(error("task HTTP host profile unavailable"));
        }
        let mut indexes = std::mem::take(&mut inner.external_reads)
            .into_iter()
            .collect::<Vec<_>>();
        indexes.sort_unstable();
        if indexes.len() > 64 {
            return Err(error("task capture limit"));
        }
        if let Some(audit) = &mut self.audit
            && (!indexes.is_empty() || inner.local_types[self.locals..].iter().any(|ty| ty.owner()))
        {
            audit.unsupported(
                "task body/owner captures outside bounded scalar task ownership observation",
            );
        }
        let captures = indexes
            .iter()
            .map(|index| (*index, self.local_types[*index]))
            .collect::<Vec<_>>();
        let mut actor_mask = 0u64;
        let mut text_mask = 0u64;
        let mut channel_mask = 0u64;
        let mut handed = 0u64;
        let mut nio_masks = [0u64; 3];
        for (bit, (index, ty)) in captures.iter().enumerate() {
            if carried
                .iter()
                .any(|(_, channel, _)| scope.get(channel).is_some_and(|b| b.index == *index))
            {
                handed |= 1 << bit;
            }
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
            if self.capture_limit.is_some_and(|limit| *index < limit) {
                self.external_reads.insert(*index);
            }
        }
        self.adopt_uses(&inner);
        self.uses_cli = true;
        self.lambdas.extend(inner.lambdas);
        let spawns_tasks = !inner.tasks.is_empty() || inner.starts_channels;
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
            body: instructions,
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
            handed,
            layout: v2.then(|| layout.clone()),
        });
        function::stays_here(result)?;
        let Ty::Future(payload) = self.declarations.future_type(result) else {
            unreachable!()
        };
        let started = if v3 {
            Value::TaskSpawnV3(
                index,
                layout,
                actor_mask,
                text_mask,
                channel_mask,
                nio_masks,
                indexes.into_iter().map(Value::Local).collect(),
            )
        } else if v2 {
            Value::TaskSpawnV2(
                index,
                layout,
                actor_mask,
                text_mask,
                channel_mask,
                indexes.into_iter().map(Value::Local).collect(),
            )
        } else {
            Value::TaskSpawn(
                index,
                shape.unwrap(),
                actor_mask,
                text_mask,
                indexes.into_iter().map(Value::Local).collect(),
            )
        };
        let started = if before.is_empty() {
            started
        } else {
            Value::Block(before, Box::new(started))
        };
        Ok(TypedValue::owned(Ty::TaskFuture(payload), started))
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
