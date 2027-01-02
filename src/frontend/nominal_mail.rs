//! General actors: `receive(ActorMail<T>)` with one-way `send`. Every receive,
//! start hook and tear_down hook is compiled as a resumable task that the
//! runtime runs on the owning actor's lane, with its frame in that actor's
//! memory. State is reached only through critical loans.
use super::migration::{MailField, MailMigration, Migration, StateSlot};
use super::*;

/// Runtime kind of an array in actor state (NativeSourceMailActorsV1.h).
pub(crate) const STATE_ARRAY: u64 = 4;
/// The same for an array of text, which the actor keeps a copy of.
pub(crate) const STATE_TEXT_ARRAY: u64 = 5;
pub(crate) fn is_state_array(kind: u64) -> bool {
    matches!(kind, STATE_ARRAY | STATE_TEXT_ARRAY)
}

pub(crate) struct MailActorSignature {
    mailbox_capacity: Option<u32>,
    pub(crate) messages: Vec<Ty>,
    /// What each of them is answered with, in an actor that takes requests.
    pub(super) answers: Vec<ActorProtocol>,
    pub(crate) init_types: Vec<Ty>,
    init_names: Vec<String>,
    pub(crate) state_kinds: Vec<u64>,
    /// Each state field and its first runtime cell; an enum takes several, and an
    /// `InvertedArray` takes one per column.
    pub(super) slots: Vec<StateSlot>,
    /// What an upgrade can start each field from.
    pub(super) literals: Vec<Option<MailDefault>>,
    pub(super) migrations: Vec<Migration>,
    pub(super) message_layouts: Vec<ActorValueLayout>,
    pub(super) init_layouts: Vec<ActorValueLayout>,
    mail_name: String,
    /// Initial state in declaration order, then a second start hook when the
    /// actor declares both init(...) and on_start().
    defaults: Vec<Option<Expr>>,
    on_start: Option<(RawFunction, (bool, bool))>,
    /// The start hook is `init`, which a restart does not run again.
    init_once: bool,
    /// The host stores its state.
    durable: bool,
    /// Calls `self.send`.
    outputs: bool,
    /// Methods are ordinary functions, checked even when nothing calls them.
    methods: HashMap<usize, (bool, bool)>,
}
/// The actor's types written out by name. Class and enum numbers are private to
/// one compiled module, so this text is what tells a separately compiled
/// version of the actor that it has the same messages, arguments and state.
pub(crate) struct MailActorContract {
    pub messages: String,
    pub init: String,
    pub state: String,
}
/// One descriptor of the compiled general actor table. Hooks index `tasks`.
pub(crate) struct MailActorProgram {
    pub(crate) name: String,
    pub(crate) serial: bool,
    /// Runs on a carrier of its own.
    pub(crate) isolated: bool,
    /// Only a host may start it: it is durable or has outputs.
    pub(crate) hosted: bool,
    /// It implements a protocol, so only whoever started it talks to it.
    pub(crate) converses: bool,
    pub(crate) outputs: bool,
    pub(crate) messages: Vec<ActorValueLayout>,
    /// The layout of each answer, in an actor that takes requests.
    pub(crate) answers: Vec<ActorValueLayout>,
    pub(crate) init: Vec<ActorValueLayout>,
    /// "customer:String,number:int" for an operator who chooses a rollout's
    /// actors by an argument; any other type is `other`. Two versions that
    /// differ only in the names are compatible.
    pub(crate) arguments: String,
    pub(crate) state_kinds: Vec<u64>,
    pub(crate) contract: MailActorContract,
    pub(crate) start: usize,
    pub(crate) receive: usize,
    pub(crate) tear_down: Option<usize>,
    /// State fields and migration blocks, for a version compiled separately.
    pub(crate) fields: Vec<MailField>,
    pub(crate) migrations: Vec<MailMigration>,
}

impl MailActorSignature {
    fn arguments(&self) -> String {
        let each = self.init_names.iter().zip(&self.init_types);
        let each = each.map(|(name, ty)| match ty {
            Ty::Int => format!("{name}:int"),
            Ty::Text => format!("{name}:String"),
            _ => format!("{name}:other"),
        });
        each.collect::<Vec<_>>().join(",")
    }
    /// Position among all arrays of the actor of the one in `cell`.
    fn state_array(&self, cell: usize) -> usize {
        let before = &self.state_kinds[..cell];
        before.iter().filter(|kind| is_state_array(**kind)).count()
    }
}
impl MailActorProgram {
    pub(crate) fn state_arrays(&self) -> usize {
        let kinds = self.state_kinds.iter();
        kinds.filter(|kind| is_state_array(**kind)).count()
    }
}

impl RawActor {
    /// Its receives answer requests, and need what only a general actor has: a
    /// receive that waits, a carrier of its own, or state that moves to new code.
    fn answers_as_mail(&self) -> bool {
        self.receive.suspends
            || self.members.iter().any(|(member, _)| member.suspends)
            || self.isolated
            || !self.migrations.is_empty()
    }
    /// `ActorMail<String>` is also the older HTTP claim ticket, so a graph
    /// that uses HTTP keeps that meaning.
    pub(super) fn is_mail(&self, http_graph: bool) -> bool {
        let [message] = self.receive.params.as_slice() else {
            return false;
        };
        let [payload] = message.ty.args.as_slice() else {
            return false;
        };
        (self.contract.is_none() || self.answers_as_mail())
            && self.pipe_contract.is_none()
            && !self.unary
            && message.ty.name.as_slice() == ["ActorMail"]
            && payload.name.as_slice() != ["HttpRequest"]
            && !(http_graph && payload.name.as_slice() == ["String"])
    }
}

impl Parser {
    /// `s.count += n;` or `s.count = n;` on the open critical loan `s`.
    pub(super) fn guard_assignment(&mut self) -> Result<Option<Stmt>, String> {
        let token = |at: usize| self.tokens.get(at).map_or("", String::as_str);
        if self.guard_binding.as_deref() != Some(self.peek()) || token(self.at + 1) != "." {
            return Ok(None);
        }
        let operator = match token(self.at + 3) {
            "=" => None,
            op @ ("+" | "-" | "*" | "/") if token(self.at + 4) == "=" => Some(op.to_owned()),
            _ => return Ok(None),
        };
        let head = self.at;
        let binding = self.name()?;
        self.need(".")?;
        let field = self.name()?;
        let target = Expr::Member(Box::new(Expr::Name(binding)), field.clone());
        if operator.is_some() {
            self.at += 1;
        }
        self.need("=")?;
        let start = self.at;
        let value = self.expr(0, 0)?;
        self.names_field(head, &field, start, operator.is_some());
        self.need(";")?;
        let value = match operator {
            Some(op) => Expr::Binary(op, Box::new(target.clone()), Box::new(value)),
            None => value,
        };
        Ok(Some(Stmt::Set(target, value)))
    }
    /// `mtd (mut self: Owner) name(...)`, `(self: Owner)`, `(Owner self)` or
    /// `(Owner)`. The owner is a class or an actor of the same unit.
    pub(super) fn outside_method(&mut self, public: Visibility) -> Result<OutsideMethod, String> {
        self.need("(")?;
        let receiver_mut = self.eat("mut");
        let (owner, named) = if self.eat("self") {
            self.need(":")?;
            ((self.name()?, self.type_parameters()?), true)
        } else {
            let owner = (self.name()?, self.type_parameters()?);
            (owner, self.eat("self"))
        };
        let mode = match (receiver_mut, named) {
            (true, true) => ReceiverMode::Write,
            (true, false) => {
                return Err(error("a mutable receiver is written `mut self: Owner`"));
            }
            (false, true) => ReceiverMode::Read,
            // `(Owner)` says nothing about the receiver, so the body decides.
            (false, false) => ReceiverMode::Implicit,
        };
        self.need(")")?;
        let name = (self.name()?, self.type_parameters()?);
        let (params, _) = self.parameters(false)?;
        let receiver = Receiver {
            mode,
            ..Receiver::implicit()
        };
        self.method_tail(owner, public, receiver, name, params)
    }
    /// The result type, effects and body of a method declared outside its owner.
    pub(super) fn method_tail(
        &mut self,
        (owner, type_parameters): (String, Vec<generics::TypeParameter>),
        public: Visibility,
        receiver: Receiver,
        (name, own_parameters): (String, Vec<generics::TypeParameter>),
        params: Vec<Parameter>,
    ) -> Result<OutsideMethod, String> {
        let targets = self.targets.len();
        let entry = self.cover_outside(&owner, &name, params.len());
        if !self.eat(":") {
            self.need("->")?;
        }
        let result = self.ty(0)?;
        self.cover_signature(Some(&receiver), &params, Some(&result));
        // Without a clause the receiver decides: `mut self` may write.
        let effects = if self.peek() == "using" {
            Some(self.actor_effects()?)
        } else {
            None
        };
        if effects.is_some_and(|(_, write)| write) && receiver.mode != ReceiverMode::Write {
            return Err(error("E_STATE: `using state.write` requires `mut self`"));
        }
        self.need("{")?;
        let mut body = self.statements(&["}"], 0)?;
        self.need("}")?;
        self.cover_end();
        self.cover_type(None);
        body.splice(0..0, entry);
        if !(type_parameters.is_empty() && own_parameters.is_empty()) {
            self.cover_generic();
            self.no_targets_since(targets)?;
        }
        Ok(OutsideMethod {
            owner,
            type_parameters,
            public,
            effects,
            function: RawFunction {
                receiver,
                type_parameters: own_parameters,
                ..actor_function(name, false, params, result, body)
            },
        })
    }
    pub(super) fn actor_field(&mut self, attached: bool) -> Result<RawField, String> {
        let mutable = if self.eat("let") {
            true
        } else {
            self.need("val")?;
            false
        };
        let ty = self.ty(0)?;
        let name = self.name()?;
        // An attached state block may write `let int count: 0;`.
        let init = if self.eat("=") || (attached && self.eat(":")) {
            Some(self.expr(0, 0)?)
        } else {
            None
        };
        self.need(";")?;
        Ok(RawField {
            name,
            ty,
            public: Visibility::Private,
            mutable,
            writable_ref: false,
            init,
        })
    }
}
pub(super) fn actor_function(
    name: String,
    suspends: bool,
    params: Vec<Parameter>,
    result: TypeSyntax,
    body: Vec<Stmt>,
) -> RawFunction {
    RawFunction {
        name,
        type_parameter: None,
        type_parameters: Vec::new(),
        copy: false,
        lifetimes: Vec::new(),
        public: Visibility::Private,
        receiver: Receiver::implicit(),
        routine: false,
        suspends,
        static_method: false,
        params,
        result,
        body,
    }
}
pub(super) fn void_type() -> TypeSyntax {
    TypeSyntax {
        name: vec!["void".into()],
        args: vec![],
        lifetime: None,
    }
}
pub(super) fn add_actor_field(fields: &mut Vec<RawField>, field: RawField) -> Result<(), String> {
    if fields.len() == MAX_FIELDS || fields.iter().any(|known| known.name == field.name) {
        return Err(error("duplicate or excessive actor state field"));
    }
    fields.push(field);
    Ok(())
}
/// A method declared outside its owner. `effects` is an explicit
/// `using state...` clause, which only an actor can have.
pub(super) struct OutsideMethod {
    pub(super) owner: String,
    type_parameters: Vec<generics::TypeParameter>,
    public: Visibility,
    effects: Option<(bool, bool)>,
    function: RawFunction,
}
impl OutsideMethod {
    pub(super) fn add_to_actor(self, actor: &mut RawActor) -> Result<(), String> {
        if !self.type_parameters.is_empty() {
            return Err(error("E_GENERIC: actors have no type parameters"));
        }
        let effects = self
            .effects
            .unwrap_or((true, self.function.receiver.mode == ReceiverMode::Write));
        add_actor_member(&mut actor.members, self.function, effects)
    }
    pub(super) fn add_to_class(self, class: &mut RawClass) -> Result<(), String> {
        if self.effects.is_some() {
            return Err(error("E_STATE: a class method has no `using state` clause"));
        }
        if !generics::TypeParameter::repeats(&self.type_parameters, &class.type_parameters) {
            return Err(error(format!(
                "E_GENERIC: the receiver must repeat the type parameters of class {}",
                class.name
            )));
        }
        let mut method = self.function;
        if class
            .methods
            .iter()
            .any(|known| known.name == method.name && known.params.len() == method.params.len())
        {
            return Err(error(format!(
                "E_DUPLICATE: method {} of class {}",
                method.name, class.name
            )));
        }
        method.public = self.public;
        class.methods.push(method);
        Ok(())
    }
}
pub(super) fn add_actor_member(
    members: &mut Vec<(RawFunction, (bool, bool))>,
    member: RawFunction,
    effects: (bool, bool),
) -> Result<(), String> {
    if !member.type_parameters.is_empty() {
        return Err(error(
            "E_GENERIC: generic functions in an actor are not supported yet",
        ));
    }
    if members
        .iter()
        .any(|(known, _)| known.name == member.name && known.params.len() == member.params.len())
    {
        return Err(error("E_DUPLICATE: duplicate actor member"));
    }
    members.push((member, effects));
    Ok(())
}
/// Fields a hook assigns on every path: direct assignments at the top level
/// of a critical-write loan that itself runs unconditionally.
/// Marks `s.field = value` where it gives a state field its first value.
const FIRST_VALUE: &str = "$first";

/// Fields a start hook has set, on every path and on some path.
#[derive(Clone, Default)]
struct Assigned {
    all: HashSet<String>,
    any: HashSet<String>,
}
impl Assigned {
    fn join(self, other: Assigned) -> Assigned {
        Assigned {
            all: self.all.intersection(&other.all).cloned().collect(),
            any: self.any.union(&other.any).cloned().collect(),
        }
    }
}
/// Finds the assignments that initialize the state fields without a declared
/// value (`open`: name and whether it is `val`) and marks them.
struct FirstValues<'a> {
    open: &'a HashMap<String, bool>,
    exits: Vec<Assigned>,
    in_loop: bool,
}
impl FirstValues<'_> {
    fn hook(open: &HashMap<String, bool>, body: &mut [Stmt]) -> Result<Assigned, String> {
        FirstValues {
            open,
            exits: vec![],
            in_loop: false,
        }
        .callable(None, body, Assigned::default())
    }
    /// A hook or guard body: `return` leaves it with what is set by then.
    fn callable(
        &mut self,
        state: Option<&str>,
        body: &mut [Stmt],
        set: Assigned,
    ) -> Result<Assigned, String> {
        let outer = std::mem::take(&mut self.exits);
        let start = set.clone();
        let end = self.block(state, body, set)?;
        let exits = std::mem::replace(&mut self.exits, outer);
        Ok(exits
            .into_iter()
            .chain(end)
            .reduce(Assigned::join)
            .unwrap_or(start))
    }
    /// `None` when control does not reach the end of the block.
    fn block(
        &mut self,
        state: Option<&str>,
        body: &mut [Stmt],
        mut set: Assigned,
    ) -> Result<Option<Assigned>, String> {
        for statement in body {
            if let Some(state) = state {
                attempts::refuse_first_values(statement, state, self.open)?;
            }
            let ends: Vec<Option<Assigned>> = match statement {
                Stmt::Eval(Expr::StateGuard(true, binding, body, _))
                | Stmt::Let(_, _, Expr::StateGuard(true, binding, body, _), _) => {
                    set = self.callable(Some(binding), body, set)?;
                    continue;
                }
                Stmt::Set(place, _) => {
                    if let Expr::Member(receiver, name) = &*place
                        && let (Expr::Name(slot), Some(state)) = (receiver.as_ref(), state)
                        && slot == state
                        && let Some(fixed) = self.open.get(name)
                    {
                        let name = name.clone();
                        if *fixed && (self.in_loop || set.any.contains(&name)) {
                            return Err(error(format!("E_STATE: {name} is assigned twice")));
                        }
                        if set.all.insert(name.clone()) {
                            *place = Expr::Prefix(FIRST_VALUE.to_owned(), Box::new(place.clone()));
                        }
                        set.any.insert(name);
                    }
                    continue;
                }
                Stmt::Return(_) => {
                    self.exits.push(set);
                    return Ok(None);
                }
                Stmt::Panic(_) | Stmt::Throw(_) | Stmt::Break | Stmt::Continue => return Ok(None),
                Stmt::If(_, yes, no) => vec![
                    self.block(state, yes, set.clone())?,
                    self.block(state, no, set)?,
                ],
                Stmt::ActorMatch(_, arms) => arms
                    .iter_mut()
                    .map(|(_, _, body)| self.block(state, body, set.clone()))
                    .collect::<Result<_, _>>()?,
                Stmt::TryWriteMatch(_, arms) => arms
                    .iter_mut()
                    .map(|(_, _, body)| self.block(state, body, set.clone()))
                    .collect::<Result<_, _>>()?,
                Stmt::EnumMatch(_, arms) => arms
                    .iter_mut()
                    .map(|(_, body)| self.block(state, body, set.clone()))
                    .collect::<Result<_, _>>()?,
                Stmt::Try(body, _, caught) => {
                    let done = self.block(state, body, set.clone())?;
                    if let Some(done) = &done {
                        set.any.extend(done.any.iter().cloned());
                    }
                    vec![done, self.block(state, caught, set)?]
                }
                Stmt::For(_, _, _, body) | Stmt::ForEach(_, _, _, body) | Stmt::Loop(body) => {
                    let outer = std::mem::replace(&mut self.in_loop, true);
                    let done = self.block(state, body, set.clone())?;
                    self.in_loop = outer;
                    if let Some(done) = done {
                        set.any.extend(done.any);
                    }
                    continue;
                }
                _ => continue,
            };
            match ends.into_iter().flatten().reduce(Assigned::join) {
                Some(joined) => set = joined,
                None => return Ok(None),
            }
        }
        Ok(Some(set))
    }
}

impl Declarations {
    pub(super) fn is_mail_actor(&self, actor: usize) -> bool {
        self.mail_actors.contains(&actor)
    }
    /// The arrays a state field of type `ty` owns: one, or one per column.
    pub(super) fn state_arrays(&self, ty: Ty) -> Result<usize, String> {
        Ok(self.state_array_kinds(ty)?.len())
    }
    /// The runtime kind of each of them. The actor keeps them apart from the
    /// memory of its messages, so an element cannot refer to anything there.
    fn state_array_kinds(&self, ty: Ty) -> Result<Vec<u64>, String> {
        let elements: Vec<Ty> = match ty {
            Ty::Array(element) => vec![self.array_element(element)],
            Ty::Class(store) => match self.classes[store].rows {
                Some(class) => {
                    let fields = self.classes[class].fields.iter();
                    fields.map(|field| field.ty).collect()
                }
                None => return Ok(vec![]),
            },
            _ => return Ok(vec![]),
        };
        let kind = |ty: &Ty| match ty {
            Ty::Int | Ty::Double | Ty::Bool | Ty::Enum(_) | Ty::ActorRef(_) => Ok(STATE_ARRAY),
            Ty::Text => {
                self.text_in_state.set(true);
                Ok(STATE_TEXT_ARRAY)
            }
            _ => Err(error(
                "E_STATE: an array in actor state holds int, double, bool, String, plain enum values or actor references",
            )),
        };
        elements.iter().map(kind).collect()
    }
    /// Whether a value of this type names a running actor.
    fn holds_actor(&self, ty: Ty) -> bool {
        let (mut open, mut seen, mut objects) = (vec![ty], HashSet::new(), HashSet::new());
        while let Some(ty) = open.pop() {
            match ty {
                Ty::ActorRef(_) => return true,
                Ty::Option(id) => open.push(self.option_types.borrow()[id]),
                Ty::Array(id) => open.push(self.array_element(id)),
                Ty::Class(id) if objects.insert(id) => {
                    open.extend(self.classes[id].fields.iter().map(|field| field.ty));
                }
                _ if self.target_message(ty).is_some() => return true,
                Ty::Enum(id) | Ty::Data(id) if seen.insert(id) => open.extend(self.enum_fields(id)),
                _ => {}
            }
        }
        false
    }
    pub(super) fn mail(&self, actor: usize) -> Option<&MailActorSignature> {
        self.actors.get(actor)?.mail.as_ref()
    }
    /// Can an ownership graph show this actor's hooks and methods? State that owns
    /// objects or arrays is not in a graph.
    pub(super) fn records_actor(&self, actor: usize) -> bool {
        self.mail(actor).is_some()
            && !self.actors[actor]
                .fields
                .iter()
                .any(|field| field.ty.owner())
    }
    /// The cells of a state field that holds a value, not memory of its own.
    /// An `Option` is one cell that says whether there is a value, and the
    /// cells of that value, which are zero or "" when there is none. An object
    /// is the cells of its fields.
    pub(super) fn state_cells(&self, ty: Ty) -> Option<Vec<Ty>> {
        self.cells_within(ty, &mut vec![])
    }
    /// `open` has the classes around `ty`. A class inside itself has no end.
    fn cells_within(&self, ty: Ty, open: &mut Vec<usize>) -> Option<Vec<Ty>> {
        match ty {
            Ty::Int | Ty::Double | Ty::Bool | Ty::Text => Some(vec![ty]),
            Ty::ActorRef(target) if self.is_mail_actor(target) => Some(vec![ty]),
            Ty::Option(id) => {
                let payload = self.option_types.borrow()[id];
                if matches!(payload, Ty::Class(_)) {
                    return None;
                }
                let mut cells = vec![Ty::Bool];
                cells.extend(self.cells_within(payload, open)?);
                Some(cells)
            }
            Ty::Class(id) => {
                let class = &self.classes[id];
                if class.rows.is_some() || class.fields.is_empty() || open.contains(&id) {
                    return None;
                }
                open.push(id);
                let mut cells = vec![];
                for field in &class.fields {
                    cells.extend(self.cells_within(field.ty, open)?);
                }
                open.pop();
                Some(cells)
            }
            _ => self.enum_cells(ty).map(<[Ty]>::to_vec),
        }
    }
    /// Runtime kind of every cell of a state field.
    pub(super) fn state_kinds(&self, ty: Ty) -> Result<Vec<u64>, String> {
        let cells = self.state_cells(ty).ok_or_else(|| {
            error(
                "E_STATE: actor state fields are int, double, bool, String, enum, ActorRef, an Option of these, an object with such fields, Array or InvertedArray",
            )
        })?;
        let kind = |cell: &Ty| match cell {
            Ty::Bool => 2,
            Ty::Text => 3,
            _ => 1,
        };
        Ok(cells.iter().map(kind).collect())
    }
    pub(super) fn register_mail_actor(
        &mut self,
        unit: usize,
        name: String,
        actor: RawActor,
    ) -> Result<(), String> {
        let id = self.actors.len();
        if actor.durable && !actor.has_state {
            return Err(error(
                "E_STATE: a durable actor needs a state block: state { let int count = 0; }",
            ));
        }
        let mut receive = actor.receive;
        let message = receive.params.pop().expect("classified mail parameter");
        if receive.result.name.as_slice() != ["void"] {
            return Err(error("E_TYPE: actor receive returns void"));
        }
        let payload = self.resolve_sent(unit, &message.ty.args[0])?;
        let messages = self.union_members(payload);
        let answers = match &actor.contract {
            Some((request, reply)) => {
                if actor.durable || actor.outputs {
                    return Err(error(format!(
                        "E_ACTOR_PERSISTENCE_MODIFIER: the saved actor {name} cannot answer requests yet"
                    )));
                }
                if self.resolve_sent(unit, request)? != payload {
                    return Err(error("actor receive signature mismatch"));
                }
                let reply = self.resolve_sent(unit, reply)?;
                self.actor_protocols(payload, reply)?
            }
            None => vec![],
        };
        if messages.iter().any(|ty| {
            !matches!(
                ty,
                Ty::Int
                    | Ty::Double
                    | Ty::Bool
                    | Ty::Text
                    | Ty::Class(_)
                    | Ty::Enum(_)
                    | Ty::Data(_)
            )
        }) {
            return Err(error("E_TYPE: unsupported ActorMail payload"));
        }
        let layouts = |types: &[Ty]| {
            types
                .iter()
                .map(|ty| self.actor_value_layout(*ty))
                .collect::<Result<Vec<_>, _>>()
        };
        let message_layouts = layouts(&messages)?;
        let init_once = actor.init_written;
        if let Some((init, _)) = actor.init.as_ref().filter(|_| init_once)
            && init.suspends
        {
            return Err(error("E_STATE: init cannot suspend"));
        }
        let (mut first, mut on_start) = match (actor.init, actor.on_start) {
            (Some(init), started) => (init, started),
            (None, Some(started)) => (started, None),
            (None, None) => (
                (
                    actor_function(String::new(), false, vec![], void_type(), vec![]),
                    (false, false),
                ),
                None,
            ),
        };
        let init_types = first
            .0
            .params
            .iter()
            .map(|param| self.resolve_sent(unit, &param.ty))
            .collect::<Result<Vec<_>, _>>()?;
        let init_layouts = layouts(&init_types)?;
        let init_names = first.0.params.iter().map(|param| param.name.clone());
        let init_names = init_names.collect();
        let mut open: HashMap<String, bool> = actor
            .fields
            .iter()
            .filter(|field| field.init.is_none())
            .map(|field| (field.name.clone(), !field.mutable))
            .collect();
        let mut assigned = FirstValues::hook(&open, &mut first.0.body)?;
        if init_once {
            if let Some(name) = assigned.any.difference(&assigned.all).next() {
                return Err(error(format!(
                    "E_INIT: init must set {name} on every path or on none"
                )));
            }
            open.retain(|name, _| !assigned.all.contains(name));
        }
        if let Some((second, _)) = &mut on_start {
            if !second.params.is_empty() || second.result.name.as_slice() != ["void"] {
                return Err(error("actor on_start must be void without parameters"));
            }
            let started = FirstValues::hook(&open, &mut second.body)?;
            assigned.all.extend(started.all);
        }
        let hooks: Vec<_> = std::iter::once(&first.0)
            .chain(on_start.as_ref().map(|(hook, _)| hook))
            .collect();
        let (replaced, named) = migration::start_may_assign(&hooks, &actor.members);
        let (mut fields, mut defaults) = (vec![], vec![]);
        let (mut state_kinds, mut slots, mut literals) = (vec![], vec![], vec![]);
        for field in actor.fields {
            let ty = self.resolve_sent(unit, &field.ty)?;
            if actor.durable && self.holds_actor(ty) {
                return Err(error(format!(
                    "E_NON_PERSISTABLE_STATE: an ActorRef cannot be stored, because the actor it names may be gone: {}",
                    field.name
                )));
            }
            slots.push(StateSlot {
                name: field.name.clone(),
                ty,
                cell: state_kinds.len(),
            });
            let mut kinds = self.state_array_kinds(ty)?;
            let array = !kinds.is_empty();
            if !array {
                kinds = self.state_kinds(ty)?;
            }
            state_kinds.extend(kinds);
            let kept = field
                .init
                .as_ref()
                .filter(|_| !replaced.contains(&field.name));
            literals.push(if array {
                // No elements, unless a start hook may add some.
                kept.filter(|value| migration::no_elements(value) && !named.contains(&field.name))
                    .map(|_| MailDefault::Empty)
            } else {
                kept.and_then(migration::literal)
            });
            if self.target_message(ty).is_some() && (field.mutable || field.init.is_some()) {
                return Err(error(
                    "E_STATE: an ActorTargets field is `val` and set by init",
                ));
            }
            if field.init.is_none() && !assigned.all.contains(&field.name) {
                return Err(error(format!(
                    "E_INIT: actor state {} has no initial value and the start hook does not always assign it",
                    field.name
                )));
            }
            fields.push(ActorStateField {
                name: field.name,
                ty,
                // An immutable field without a value is written once, by the start hook.
                mutable: field.mutable,
                initial: Value::Int(0),
                has_initial: field.init.is_some(),
            });
            defaults.push(field.init);
        }
        let mut register = |mut function: RawFunction, name: String| -> Result<usize, String> {
            let index = self.functions.len();
            function.name = name;
            self.register_function(unit, None, function)?;
            let signature = &mut self.functions[index];
            if signature.result != Ty::Void {
                return Err(error("E_TYPE: actor hooks return void"));
            }
            signature.actor = Some(id);
            Ok(index)
        };
        let mut start = first.0;
        start.suspends |= on_start.as_ref().is_some_and(|(hook, _)| hook.suspends);
        let init = register(start, format!("$actor_init_{id}"))?;
        let function = register(receive, format!("$actor_{id}"))?;
        let (retire, retire_effects) = match actor.retire {
            Some((hook, _)) if !hook.params.is_empty() => {
                return Err(error("actor tear_down signature"));
            }
            Some((hook, effects)) => (
                Some(register(hook, format!("$actor_retire_{id}"))?),
                effects,
            ),
            None => (None, (false, false)),
        };
        let mut methods = HashMap::new();
        for (method, effects) in &actor.members {
            let index = self.functions.len();
            let mut method = method.clone();
            method.name = method_name(id, &method.name);
            self.register_function(unit, None, method)?;
            self.functions[index].actor = Some(id);
            methods.insert(index, *effects);
        }
        let migrations = self.register_migrations(unit, id, &slots, actor.migrations)?;
        self.actors.push(ActorSignature {
            name,
            generic: None,
            pipe: None,
            mail: Some(MailActorSignature {
                mailbox_capacity: actor.mailbox_capacity,
                messages,
                answers,
                init_types,
                init_names,
                state_kinds,
                slots,
                literals,
                migrations,
                message_layouts,
                init_layouts,
                mail_name: message.name,
                defaults,
                on_start,
                init_once,
                durable: actor.durable,
                outputs: actor.outputs,
                methods,
            }),
            isolated: actor.isolated,
            serial: actor.serial,
            unary: false,
            converses: actor.converses,
            function,
            fields,
            init: Some(init),
            starts_again: true,
            retire,
            retire_effects,
            receive_effects: actor.receive_effects,
            init_effects: first.1,
            members: actor.members,
        });
        Ok(())
    }
}

fn method_name(actor: usize, name: &str) -> String {
    format!("$actor_member_{actor}_{name}")
}
impl Declarations {
    /// Declared state effects when `function` is a general actor's method.
    pub(super) fn mail_method_effects(&self, function: usize) -> Option<(bool, bool)> {
        let mail = self.mail(self.functions[function].actor?)?;
        mail.methods.get(&function).copied()
    }
}
/// Mail goes to an actor in one way only, whether or not it answers.
pub(super) const NO_REQUEST: &str =
    "E_TYPE: actors have no request or ask; write await actor.send(message)";
impl Checker<'_> {
    /// The function behind `name(...)` or `self.name(...)` in a general actor.
    pub(super) fn mail_method_callee(
        &self,
        callee: &Expr,
        arity: usize,
    ) -> Result<Option<Expr>, String> {
        let name = match callee {
            Expr::Name(name) => name,
            Expr::Member(receiver, name) if matches!(receiver.as_ref(), Expr::Name(alias) if alias == "self") => {
                name
            }
            _ => return Ok(None),
        };
        let Some(mail) = self.mail_actor() else {
            return Ok(None);
        };
        let target = method_name(self.signature.actor.expect("mail actor"), name);
        if !mail.methods.keys().any(|index| {
            let method = &self.declarations.functions[*index];
            method.name == target && method.params.len() == arity
        }) {
            return Ok(None);
        }
        if self.state_guard.is_some() {
            return Err(error("E_STATE: actor method inside a critical state loan"));
        }
        Ok(Some(Expr::Name(target)))
    }
    /// `self.send(value)`: an output for the host that runs the actor, which
    /// stores it together with the state. An actor may have its own `send`.
    pub(super) fn mail_output(
        &mut self,
        scope: &mut Scope,
        callee: &Expr,
        args: &[Expr],
    ) -> Result<Option<TypedValue>, String> {
        let Expr::Member(receiver, name) = callee else {
            return Ok(None);
        };
        if name != "send" || !matches!(receiver.as_ref(), Expr::Name(alias) if alias == "self") {
            return Ok(None);
        }
        if !self.mail_actor().is_some_and(|mail| mail.outputs) {
            return Ok(None);
        }
        if self.state_guard.is_some() {
            return Err(error("E_STATE: self.send inside a critical state loan"));
        }
        if self.mail_hook() {
            return Err(error(
                "E_STATE: self.send belongs to receive; a lifecycle hook has no output",
            ));
        }
        let [value] = args else {
            return Err(error("E_TYPE: self.send takes one value"));
        };
        let value = self.expression(scope, value)?;
        let (ty, kind) = match value.ty {
            ty @ Ty::Int => (ty, 1),
            ty @ Ty::Bool => (ty, 2),
            ty @ Ty::Text => (ty, 3),
            _ => {
                return Err(error(
                    "E_TYPE: self.send supports int, bool and String in this version",
                ));
            }
        };
        let value = value.expect(ty, false)?;
        Ok(Some(self.cli_value(
            Ty::Void,
            CliOp::MailOutput(kind),
            vec![value],
        )))
    }
    /// Whether this is the body of init, on_start, tear_down or a migration.
    fn mail_hook(&self) -> bool {
        ["$actor_init_", "$actor_retire_", "$actor_migrate_"]
            .iter()
            .any(|hook| self.signature.name.starts_with(hook))
    }
    /// Spec chapter 22: a durable actor never falls back to memory, and an
    /// output always has somebody who takes it.
    pub(super) fn spawned_without_host(&self, id: usize) -> Result<(), String> {
        let name = &self.declarations.actors[id].name;
        match self.declarations.mail(id) {
            Some(mail) if mail.durable => Err(error(format!(
                "E_PERSISTENCE_IO: spawn has no storage for the durable actor {name}; the host runs it, one actor per key"
            ))),
            Some(mail) if mail.outputs => Err(error(format!(
                "E_ACTOR: nothing would take the output of self.send in {name}: only a host can run this actor, as a saved actor"
            ))),
            _ => Ok(()),
        }
    }
    pub(super) fn mail_actor(&self) -> Option<&MailActorSignature> {
        let actor = self.signature.actor?;
        self.declarations.mail(actor)
    }
    /// Lowers one hook to a task. Its captures are the runtime's delivery:
    /// payload, sequence and message ordinal for a receive, or init arguments.
    pub(super) fn mail_callback(&mut self, scope: &mut Scope) -> Result<TaskSignature, String> {
        let actor = self.signature.actor.expect("mail actor hook");
        let declared = &self.declarations.actors[actor];
        let mail = declared.mail.as_ref().expect("mail actor hook");
        let start = self.signature.name.starts_with("$actor_init_");
        let outside = self.signature.params.iter().any(|formal| formal.ty.owner())
            || start && mail.on_start.is_some()
            || self.declarations.migration_of(self.signature).is_some();
        if let Some(audit) = self.audit.as_mut().filter(|_| outside) {
            audit.unsupported("actor hook outside bounded ownership observation");
        }
        if let Some(body) = self.migration_body()? {
            return self.mail_task(actor, vec![], body);
        }
        let mut captures = Vec::new();
        let mut code = Vec::new();
        let once = start && mail.init_once;
        self.uses_cli = true;
        self.uses_text = true;
        self.uses_arrays = true;
        if self.signature.name == format!("$actor_{actor}") {
            self.bind(
                scope,
                mail.mail_name.clone(),
                Ty::MailToken,
                Access::Copy,
                BindingFlavor::Read,
                None,
            )?;
            self.local_types[0] = match mail.messages.as_slice() {
                [message] => *message,
                _ => Ty::Int,
            };
            if let Some(audit) = &mut self.audit {
                match mail.messages.as_slice() {
                    [message] => audit.message(0, *message),
                    _ => audit.unsupported("mail of several types outside ownership observation"),
                }
            }
            self.local_types.extend([Ty::Int, Ty::Int]);
            self.locals += 2;
            captures.extend((0..3).map(|index| (index, self.local_types[index])));
        } else if start {
            captures.extend(mail.init_types.iter().copied().enumerate());
            for (index, (initial, field)) in mail.defaults.iter().zip(&declared.fields).enumerate()
            {
                if let Some(initial) = initial {
                    let value = self
                        .expression_expected(&mut Scope::new(), initial, Some(field.ty))
                        .map(|value| self.share_copy_sum(value))?
                        .expect(field.ty, field.ty.owner())?;
                    let write = self.mail_state_write(actor, index, field.ty, value)?;
                    code.push(Instruction::Eval(write));
                }
            }
        }
        let mut body = self.signature.body.as_slice();
        let on_start = if start { mail.on_start.as_ref() } else { None };
        if on_start.is_some()
            && let [first @ .., Stmt::Return(None)] = body
        {
            body = first;
        }
        // A restart keeps its stored state: it skips the defaults and `init`.
        let suspends = self.member_suspends;
        if once {
            self.in_init = true;
            self.member_suspends = Some(false);
        } else if start {
            code = self.unless_restarted(code);
        }
        let (statements, mut returned) = self
            .statements(scope, body)
            .map_err(|failure| format!("{failure} in callable {}", self.signature.name))?;
        self.in_init = false;
        self.member_suspends = suspends;
        code.extend(statements);
        if once {
            if on_start.is_none() && !returned {
                code.push(Instruction::Return(None));
                if let Some(audit) = &mut self.audit {
                    audit.return_scope(scope);
                }
            }
            let first = self.unless_restarted(code);
            code = first;
            returned = false;
        }
        self.require_consumed_try_writes(scope, 0)?;
        if let Some((hook, effects)) = on_start {
            if returned || contains_return(body) {
                return Err(error("actor init before on_start cannot return early"));
            }
            self.member_effects = Some(*effects);
            let mut hook_scope = Scope::new();
            let (statements, ended) = self
                .statements(&mut hook_scope, &hook.body)
                .map_err(|failure| format!("{failure} in actor on_start"))?;
            self.member_effects = None;
            code.extend(statements);
            self.require_consumed_try_writes(&hook_scope, 0)?;
            returned = ended;
        }
        if !returned {
            code.push(Instruction::Return(None));
            if let Some(audit) = self.audit.as_mut().filter(|_| !once) {
                audit.return_scope(scope);
            }
        }
        self.mail_task(actor, captures, code)
    }
    fn mail_task(
        &self,
        actor: usize,
        captures: Vec<(usize, Ty)>,
        body: Vec<Instruction>,
    ) -> Result<TaskSignature, String> {
        Ok(TaskSignature {
            function: Function {
                routine: false,
                suspends: true,
                spawns_tasks: false,
                gives_task: false,
                actor: Some(actor),
                result: Ty::Void,
                parameters: 0,
                locals: self.locals,
                local_types: self.local_types.clone(),
                body,
            },
            captures,
            handed: 0,
            layout: Some(self.declarations.actor_value_layout(Ty::Void)?),
        })
    }
    fn unless_restarted(&mut self, code: Vec<Instruction>) -> Vec<Instruction> {
        if code.is_empty() {
            return code;
        }
        let restarted = self.cli_value(Ty::Bool, CliOp::MailRestarted, vec![]).value;
        vec![Instruction::If(restarted, vec![], code)]
    }
    /// `mail.value` and `mail.sequence`; the token itself is not a value.
    /// A receive owns its message, so `take! mail.value` moves it out.
    pub(super) fn mail_member(
        &mut self,
        scope: &mut Scope,
        receiver: &Expr,
        name: &str,
        take: bool,
    ) -> Result<Option<TypedValue>, String> {
        let Expr::Name(local) = receiver else {
            return Ok(None);
        };
        let Some(binding) = scope.get(local).filter(|b| b.ty == Ty::MailToken) else {
            return Ok(None);
        };
        let moved = binding.moved_fields.contains(&0);
        let mail = self.mail_actor().expect("mail token outside its actor");
        match name {
            "value" => {
                let ty = match mail.messages.as_slice() {
                    [message] => *message,
                    members => self.union_type(members),
                };
                if let Some(audit) = &mut self.audit {
                    if take {
                        audit.take_message();
                    } else {
                        audit.read_message();
                    }
                }
                if moved {
                    return Err(error("use after move: mail.value was taken"));
                }
                if take {
                    if !ty.owner() || matches!(ty, Ty::Union(_)) {
                        return Err(error("take! mail.value requires one message class"));
                    }
                    if self.capture_limit.is_some() {
                        return Err(error("a task cannot take the mail of its receive"));
                    }
                    if self.temporary_loans.contains(&0) || scope.values().any(|b| b.borrows(0)) {
                        return Err(error(
                            "E_BORROW: take requires an owner without any active loans",
                        ));
                    }
                    let binding = scope.get_mut(local).expect("checked mail");
                    binding.moved_fields.insert(0);
                    self.record_exceptional_ownership(scope);
                    return Ok(Some(TypedValue::owned(ty, Value::Local(0))));
                }
                let mut value = TypedValue::borrowed(ty, Value::Local(0));
                if ty.owner() {
                    self.temporary_loans.insert(0);
                    value.root = Some(0);
                    value.place = Some(0);
                }
                Ok(Some(value))
            }
            "sequence" => Ok(Some(TypedValue::plain(Ty::Int, Value::Local(1)))),
            _ => Err(error("ActorMail exposes value and sequence")),
        }
    }
    fn union_type(&self, members: &[Ty]) -> Ty {
        let types = self.declarations.union_types.borrow();
        Ty::Union(
            types
                .iter()
                .position(|known| known == members)
                .expect("resolved mail union"),
        )
    }
    pub(super) fn mail_match(
        &mut self,
        scope: &mut Scope,
        target: &Expr,
        arms: &[(TypeSyntax, String, Vec<Stmt>)],
    ) -> Result<(Vec<Instruction>, bool), String> {
        let receiver = self.expression(scope, target)?;
        let Ty::Union(union) = receiver.ty else {
            return Err(error("E_TYPE: type match requires union mail"));
        };
        let members = self.declarations.union_types.borrow()[union].clone();
        if arms.len() != members.len() {
            return Err(error("nonexhaustive actor message match"));
        }
        let mut lowered = Vec::new();
        let mut seen = HashSet::new();
        let mut ordinals = Vec::new();
        for (ty, name, body) in arms {
            let ty = self.declarations.resolve_type(self.signature.unit, ty)?;
            let ordinal = members
                .iter()
                .position(|member| *member == ty)
                .ok_or_else(|| error("unknown actor message arm"))?;
            if !seen.insert(ordinal) {
                return Err(error("duplicate actor message arm"));
            }
            ordinals.push(ordinal);
            lowered.push((
                Value::Binary(
                    Binary::Eq,
                    Box::new(Value::Local(2)),
                    Box::new(Value::Int(ordinal as i64)),
                ),
                vec![(ty, name.as_str(), Value::Local(0))],
                body.as_slice(),
            ));
        }
        // In an arm it is known which message a reply answers.
        self.message_arms = ordinals;
        let matched = self.exclusive_arms(scope, vec![], lowered, false, None);
        self.reply_protocol = None;
        matched
    }
    /// `do match result over on Ok(v) -> {...} on Err(e) -> {...} end`.
    /// A named result is lent to its arms, and `match take! result` gives it to
    /// them. One with a payload that has to be used, such as a thread handle, is
    /// still taken by its name alone.
    pub(super) fn result_match(
        &mut self,
        scope: &mut Scope,
        target: &Expr,
        arms: &[(i64, Option<String>, Vec<Stmt>)],
    ) -> Result<(Vec<Instruction>, bool), String> {
        let receipt = match target {
            Expr::Name(name)
                if !scope.get(name).is_some_and(|binding| {
                    binding.access == Access::Read
                        || matches!(binding.ty, Ty::Owning(_))
                        || self.declarations.copy_sum(binding.ty)
                        || self.declarations.enum_owns(binding.ty)
                }) =>
            {
                self.consume(scope, name)?
            }
            _ => self.match_subject(scope, target)?,
        };
        if matches!(receipt.ty, Ty::Enum(_) | Ty::Data(_) | Ty::Owning(_))
            || self.declarations.copy_sum(receipt.ty)
        {
            return self.outcome_enum(scope, receipt, arms);
        }
        let [(first, _, _), (second, _, _)] = arms else {
            return Err(error("result match requires one Ok arm and one Err arm"));
        };
        let lender = self.match_lender(&receipt);
        if !matches!(receipt.ty, Ty::Result(_))
            || (receipt.access != Access::Own && lender.is_none())
            || first == second
        {
            return Err(error("result match requires an owned Result"));
        }
        let schema = Declarations::sum_schema(receipt.ty).expect("Result schema");
        let local = self.bind(
            &mut scope.clone(),
            format!("$result{}", self.locals),
            receipt.ty,
            receipt.access,
            BindingFlavor::Read,
            lender,
        )?;
        let mut lowered = Vec::new();
        for (tag, name, body) in arms {
            let tag = i64::from(*tag == RESULT_OK);
            lowered.push((
                Value::SumTest(schema, tag, Box::new(Value::Local(local))),
                vec![(
                    self.declarations.sum_payload(receipt.ty, tag == 1)?,
                    name.as_deref().unwrap_or("_"),
                    Value::SumUnwrap(schema, tag, Box::new(Value::Local(local))),
                )],
                body.as_slice(),
            ));
        }
        self.exclusive_arms(
            scope,
            vec![Instruction::Let(local, receipt.value)],
            lowered,
            lender.is_none(),
            lender,
        )
    }
    /// Lowers arms of which exactly one runs, joining ownership after them.
    /// `owned` says that nothing else can reach the matched value, so an arm
    /// may throw or return an error it binds.
    #[allow(clippy::type_complexity)]
    pub(super) fn exclusive_arms(
        &mut self,
        scope: &mut Scope,
        mut code: Vec<Instruction>,
        arms: Vec<(Value, Vec<(Ty, &str, Value)>, &[Stmt])>,
        owned: bool,
        lender: Option<usize>,
    ) -> Result<(Vec<Instruction>, bool), String> {
        let mut chain = vec![];
        let mut all_return = true;
        let mut continuing: Option<Scope> = None;
        let reply_before = self.claimed_http;
        let mut continuing_reply = false;
        let mut ends = Vec::new();
        let count = arms.len();
        let (mut left, mut audit_ends) = (count, Vec::new());
        let messages = std::mem::take(&mut self.message_arms);
        if let Some(audit) = &mut self.audit {
            audit.statement_end();
        }
        for (condition, bindings, body) in arms.into_iter().rev() {
            self.claimed_http = reply_before;
            left -= 1;
            if let Some(message) = messages.get(left) {
                self.reply_protocol = Some(*message);
            }
            // One of the arms runs, so the last one needs no branch of its own.
            // A failure after it would count as an effect of this code.
            let other = self.audit.as_mut().filter(|_| left > 0).map(|audit| {
                let (arm, other) = audit.split();
                audit.enter(arm);
                other
            });
            if let Some(audit) = &mut self.audit
                && bindings.iter().any(|(ty, _, _)| ty.owner())
            {
                audit.unsupported("match on an owned part outside bounded ownership observation");
            }
            let mut arm_scope = scope.clone();
            let mut selected = Vec::new();
            let payload = self.locals;
            for (ty, name, value) in bindings {
                if name == "_"
                    && let Some(unused) = self.declarations.must_use(ty)
                {
                    return Err(error(unused));
                }
                if name == "_" || ty == Ty::Void {
                    continue;
                }
                let index = self.bind(
                    &mut arm_scope,
                    name.to_owned(),
                    ty,
                    if owned && matches!(ty, Ty::Error | Ty::ErrorClass(_)) {
                        Access::Own
                    } else {
                        self.payload_access(ty, lender, owned)
                    },
                    BindingFlavor::Read,
                    lender.filter(|_| self.lends(ty)),
                )?;
                selected.push(Instruction::Let(index, value));
            }
            let taken = self.state_taken.clone();
            let (body, returned) = self.arm(&mut arm_scope, body)?;
            if !returned && self.state_taken != taken {
                return Err(error(
                    "critical state take must agree on every continuing branch",
                ));
            }
            self.state_taken = taken;
            if let Some(audit) = &mut self.audit {
                audit_ends.push(audit.leave_branch(&arm_scope, scope));
                if let Some(other) = other {
                    audit.enter(other);
                }
            }
            selected.extend(body);
            all_return &= returned;
            if !returned {
                self.require_consumed_try_writes(&arm_scope, payload)?;
                continuing_reply |= self.claimed_http;
                if let Some(previous) = &continuing {
                    self.check_request_join(scope, previous, &arm_scope)?;
                }
                ends.push(arm_scope.clone());
                continuing = Some(arm_scope);
            }
            chain = match left + 1 == count {
                true => selected,
                false => vec![Instruction::If(condition, selected, chain)],
            };
        }
        self.claimed_http = continuing_reply;
        if let Some(audit) = &mut self.audit {
            audit.join_all(&audit_ends);
        }
        Self::join_arms(scope, ends.into_iter());
        code.extend(chain);
        Ok((code, all_return))
    }
    /// The actor timer counts milliseconds, so a finer duration rounds up.
    pub(super) fn mail_sleep(&mut self, nanoseconds: i64) -> TypedValue {
        self.uses_nio = true;
        self.cli_value(
            Ty::NioFuture(NioOp::Sleep),
            CliOp::Nio(NioOp::Sleep),
            vec![Value::Int((nanoseconds + 999_999) / 1_000_000)],
        )
    }
    pub(super) fn mail_state_read(&mut self, index: usize, ty: Ty) -> Result<TypedValue, String> {
        let actor = self.signature.actor.expect("mail actor state");
        let first = self.declarations.mail(actor).expect("mail actor").slots[index].cell;
        self.read_cells(first, ty)
    }
    pub(super) fn read_cells(&mut self, first: usize, ty: Ty) -> Result<TypedValue, String> {
        if let Ty::Data(id) = ty {
            self.uses_cli = true;
            let count = self.declarations.enum_cells(ty).map_or(0, <[Ty]>::len);
            let cells = (0..count)
                .map(|at| Value::Cli(CliOp::MailStateGet(first + at), vec![]))
                .collect();
            let value = Value::Product(Declarations::enum_schema(id), cells);
            return Ok(TypedValue::plain(ty, value));
        }
        if let Ty::Option(_) = ty {
            let payload = self.declarations.sum_payload(ty, true).expect("Option");
            let schema = Declarations::sum_schema(ty).expect("Option schema");
            let present = self.cli_value(Ty::Bool, CliOp::MailStateGet(first), vec![]);
            let some = Box::new(self.read_cells(first + 1, payload)?.value);
            // Every read makes a value of its own. Reading state is an effect,
            // so this is a statement and not a value conditional.
            let made = self.chosen_local(ty)?;
            let code = Instruction::If(
                present.value,
                vec![Instruction::Let(made, Value::Sum(schema, 1, Some(some)))],
                vec![Instruction::Let(made, Value::Sum(schema, 0, None))],
            );
            let value = Value::Block(vec![code], Box::new(Value::Local(made)));
            return Ok(TypedValue::owned(ty, value));
        }
        if let Ty::Class(class) = ty {
            let (mut at, mut values) = (first, vec![]);
            for field in self.field_types(class) {
                values.push(self.read_cells(at, field)?.value);
                at += self.declarations.state_cells(field).expect("cells").len();
            }
            let value = Value::New(class, self.mutable_mask(class), values);
            return Ok(TypedValue::owned(ty, value));
        }
        Ok(self.cli_value(ty, CliOp::MailStateGet(first), vec![]))
    }
    fn field_types(&self, class: usize) -> Vec<Ty> {
        let fields = self.declarations.classes[class].fields.iter();
        fields.map(|field| field.ty).collect()
    }
    /// The local that stands for an array or an object of the state in a loan.
    /// The loan binds it first (`bind_state_owners`).
    fn state_local(&mut self, index: usize, ty: Ty, write: bool) -> Result<usize, String> {
        if let Some((local, writes)) = self.state_owners.get_mut(&index) {
            *writes |= write;
            return Ok(*local);
        }
        let local = self.hidden_local(ty)?;
        self.state_owners.insert(index, (local, write));
        Ok(local)
    }
    /// An array or object field inside a loan. Every read in the loan names one
    /// local.
    pub(super) fn mail_state_owner(
        &mut self,
        scope: &Scope,
        index: usize,
        ty: Ty,
        mutable: bool,
    ) -> Result<TypedValue, String> {
        let write = self.state_guard.as_ref().is_some_and(|(_, write)| *write);
        let local = self.state_local(index, ty, mutable && write)?;
        let root = MAX_LOCALS + index;
        if self.lent_for_writing(root, None)
            || scope
                .values()
                .any(|other| other.borrows(root) && other.access == Access::Write)
        {
            return Err(error("E_BORROW: read conflicts with exclusive object loan"));
        }
        self.temporary_loans.insert(root);
        Ok(TypedValue {
            ty,
            access: Access::Read,
            value: Value::Local(local),
            root: Some(root),
            place: Some(root),
            writable: mutable && write,
            temporary: false,
        })
    }
    /// The statements before a loan, which name the arrays and objects that it
    /// uses, and those after it. An array is the actor's own, and a loan that may
    /// write also makes the runtime keep what a failed turn returns to. An object
    /// is a copy for the time of the loan, which then goes back into its cells.
    pub(super) fn bind_state_owners(
        &mut self,
    ) -> Result<(Vec<Instruction>, Vec<Instruction>), String> {
        let (mut before, mut after) = (vec![], vec![]);
        let Some(actor) = self.signature.actor else {
            return Ok((before, after));
        };
        for (index, (local, write)) in std::mem::take(&mut self.state_owners) {
            let mail = self.declarations.mail(actor).expect("mail actor");
            let cell = mail.slots[index].cell;
            let ty = self.declarations.actors[actor].fields[index].ty;
            let value = if let (Ty::Class(class), Some(_)) = (ty, self.declarations.state_cells(ty))
            {
                if write {
                    after.extend(self.write_object(cell, class, &Value::Local(local))?);
                }
                self.read_cells(cell, ty)?.value
            } else {
                let first = mail.state_array(cell);
                let count = self.declarations.state_arrays(ty).expect("state array");
                let mut arrays = (0..count).map(|at| {
                    let touch = if write && at == 0 { count } else { 0 };
                    Value::Cli(CliOp::MailStateArray(first + at, touch), vec![])
                });
                match ty {
                    Ty::Class(store) => {
                        Value::New(store, self.mutable_mask(store), arrays.collect())
                    }
                    _ => arrays.next().expect("one array"),
                }
            };
            before.push(Instruction::Let(local, value));
        }
        Ok((before, after))
    }
    /// Closes a loan: `after` runs however the loan ends, because an error can
    /// leave it and be caught outside, where the state keeps what was written. A
    /// panic does not come here; it undoes the whole step.
    pub(super) fn close_state_loan(
        &mut self,
        mut body: Vec<Instruction>,
        after: Vec<Instruction>,
        ty: Ty,
        output: Value,
    ) -> Result<(Vec<Instruction>, Value), String> {
        if after.is_empty() {
            return Ok((body, output));
        }
        let output = if ty == Ty::Void {
            body.push(Instruction::Eval(output));
            Value::Int(0)
        } else {
            let made = self.chosen_local(ty)?;
            body.push(Instruction::Let(made, output));
            Value::Local(made)
        };
        let (ended, left) = (self.hidden_local(Ty::Int)?, self.hidden_local(Ty::Int)?);
        self.uses_cleanup = true;
        let code = Instruction::Protect(body, ended, left, after, false);
        Ok((vec![code], output))
    }
    /// The place of an assignment, and whether it is the first value of a
    /// state field.
    pub(super) fn first_value(target: &Expr) -> (&Expr, bool) {
        match target {
            Expr::Prefix(op, place) if op == FIRST_VALUE => (place, true),
            place => (place, false),
        }
    }
    /// `on_start` gives a field its first value once per actor: a restarted
    /// actor keeps the stored one. A restart skips `init` altogether.
    pub(super) fn keep_after_restart(&mut self, write: Vec<Instruction>) -> Vec<Instruction> {
        if self.in_init {
            write
        } else {
            self.unless_restarted(write)
        }
    }
    pub(super) fn mail_state_write(
        &mut self,
        actor: usize,
        index: usize,
        ty: Ty,
        value: Value,
    ) -> Result<Value, String> {
        self.uses_cli = true;
        let arrays = self.declarations.state_arrays(ty)?;
        if arrays != 0 {
            let mail = self.declarations.mail(actor).expect("mail actor");
            let first = mail.state_array(mail.slots[index].cell);
            let assign = |at, array| {
                Instruction::Eval(Value::Cli(CliOp::MailStateAssign(first + at), vec![array]))
            };
            let local = self.hidden_local(ty)?;
            let mut code = vec![Instruction::Let(local, value)];
            code.extend((0..arrays).map(|at| {
                let whole = Value::Local(local);
                assign(
                    at,
                    match ty {
                        Ty::Class(store) => Value::Field(store, at, Box::new(whole)),
                        _ => whole,
                    },
                )
            }));
            return Ok(Value::Block(code, Box::new(Value::Int(0))));
        }
        if matches!(ty, Ty::Class(_)) && self.state_guard.is_some() {
            let local = self.state_local(index, ty, true)?;
            let code = vec![Instruction::Set(local, value)];
            return Ok(Value::Block(code, Box::new(Value::Int(0))));
        }
        let first = self.declarations.mail(actor).expect("mail actor").slots[index].cell;
        self.write_cells(first, ty, value)
    }
    /// Copies the fields of the object at `place` into its cells.
    fn write_object(
        &mut self,
        first: usize,
        class: usize,
        place: &Value,
    ) -> Result<Vec<Instruction>, String> {
        let (mut cell, mut code) = (first, vec![]);
        for (at, ty) in self.field_types(class).into_iter().enumerate() {
            let value = Value::Field(class, at, Box::new(place.clone()));
            match ty {
                Ty::Class(inner) => code.extend(self.write_object(cell, inner, &value)?),
                Ty::Option(_) => code.push(self.write_option(cell, ty, &value)?),
                _ => code.push(Instruction::Eval(self.write_cells(cell, ty, value)?)),
            }
            cell += self.declarations.state_cells(ty).expect("cells").len();
        }
        Ok(code)
    }
    /// A new object with the values of one in the actor's state, which can leave
    /// the loan. `None` for anything else. `copy!` is shallow, so an object that
    /// has another one inside needs `copy!!`.
    pub(super) fn copied_state(
        &mut self,
        source: TypedValue,
        deep: bool,
    ) -> Result<Option<TypedValue>, String> {
        let (ty, Some(root)) = (source.ty, source.root) else {
            return Ok(None);
        };
        let Ty::Class(class) = ty else {
            return Ok(None);
        };
        let inner = |ty: &Ty| matches!(ty, Ty::Class(_));
        if root < MAX_LOCALS
            || self.declarations.state_cells(ty).is_none()
            || !deep && self.field_types(class).iter().any(inner)
        {
            return Ok(None);
        }
        let local = self.hidden_local(ty)?;
        let copy = self.copied(ty, Value::Local(local))?;
        let code = vec![Instruction::Let(local, source.value)];
        let value = Value::Block(code, Box::new(copy));
        Ok(Some(TypedValue::owned(ty, value)))
    }
    fn copied(&mut self, ty: Ty, place: Value) -> Result<Value, String> {
        match ty {
            Ty::Class(class) => {
                let fields = self.field_types(class).into_iter().enumerate();
                let fields = fields
                    .map(|(at, ty)| {
                        self.copied(ty, Value::Field(class, at, Box::new(place.clone())))
                    })
                    .collect::<Result<_, _>>()?;
                Ok(Value::New(class, self.mutable_mask(class), fields))
            }
            Ty::Option(_) => {
                let payload = self.declarations.sum_payload(ty, true)?;
                let schema = Declarations::sum_schema(ty).expect("Option schema");
                let some = Value::SumUnwrap(schema, 1, Box::new(place.clone()));
                let some = Value::Sum(schema, 1, Some(Box::new(self.copied(payload, some)?)));
                let made = self.chosen_local(ty)?;
                let code = Instruction::If(
                    Value::SumTest(schema, 1, Box::new(place)),
                    vec![Instruction::Let(made, some)],
                    vec![Instruction::Let(made, Value::Sum(schema, 0, None))],
                );
                Ok(Value::Block(vec![code], Box::new(Value::Local(made))))
            }
            _ => Ok(place),
        }
    }
    /// Copies the `Option` at `place` into its cells. `place` is only looked
    /// at, so an `Option` inside it keeps its one owner.
    fn write_option(&mut self, first: usize, ty: Ty, place: &Value) -> Result<Instruction, String> {
        let set = |at: usize, value| {
            Instruction::Eval(Value::Cli(CliOp::MailStateSet(first + at), vec![value]))
        };
        let payload = self.declarations.sum_payload(ty, true)?;
        let schema = Declarations::sum_schema(ty).expect("Option schema");
        let inner = Value::SumUnwrap(schema, 1, Box::new(place.clone()));
        let some = match payload {
            Ty::Option(_) => self.write_option(first + 1, payload, &inner)?,
            _ => Instruction::Eval(self.write_cells(first + 1, payload, inner)?),
        };
        // Nothing of the old value stays behind, such as its text.
        let cells = self.declarations.state_cells(ty).expect("Option cells");
        self.uses_text |= cells.contains(&Ty::Text);
        let none = cells.iter().enumerate().map(|(at, cell)| match cell {
            Ty::Text => set(at, Value::Text(String::new())),
            _ => set(at, Value::Int(0)),
        });
        Ok(Instruction::If(
            Value::SumTest(schema, 1, Box::new(place.clone())),
            vec![set(0, Value::Int(1)), some],
            none.collect(),
        ))
    }
    pub(super) fn write_cells(
        &mut self,
        first: usize,
        ty: Ty,
        value: Value,
    ) -> Result<Value, String> {
        self.uses_cli = true;
        let set = |at: usize, value| Value::Cli(CliOp::MailStateSet(first + at), vec![value]);
        if let Ty::Class(class) = ty {
            let local = self.hidden_local(ty)?;
            let mut code = vec![Instruction::Let(local, value)];
            code.extend(self.write_object(first, class, &Value::Local(local))?);
            return Ok(Value::Block(code, Box::new(Value::Int(0))));
        }
        if let Ty::Option(_) = ty {
            let local = self.hidden_local(ty)?;
            let write = self.write_option(first, ty, &Value::Local(local))?;
            let code = vec![Instruction::Let(local, value), write];
            return Ok(Value::Block(code, Box::new(Value::Int(0))));
        }
        if !matches!(ty, Ty::Data(_)) {
            return Ok(set(0, value));
        }
        let (local, cells) = self.enum_projection(ty)?;
        let mut writes: Vec<Value> = cells
            .into_iter()
            .enumerate()
            .map(|(at, v)| set(at, v))
            .collect();
        let last = writes.pop().expect("enum cell");
        let mut code = vec![Instruction::Let(local, value)];
        code.extend(writes.into_iter().map(Instruction::Eval));
        Ok(Value::Block(code, Box::new(last)))
    }
    pub(super) fn mail_spawn(
        &mut self,
        scope: &mut Scope,
        id: usize,
        args: &[Expr],
        capacity: Option<i64>,
        selection: SupervisorSelection,
    ) -> Result<TypedValue, String> {
        if self.state_guard.is_some() {
            return Err(error("E_STATE: spawn inside a critical state loan"));
        }
        self.spawned_without_host(id)?;
        if capacity.is_some() {
            return Err(error(
                "mailbox resource policy not supported on general actors",
            ));
        }
        let operands = self.mail_init_operands(scope, id, args)?;
        let ordinal = self.declarations.mail_index(id);
        Ok(self.cli_value(
            Ty::ActorRef(id),
            CliOp::MailSpawn(
                ordinal,
                selection,
                self.site,
                self.declarations.mail(id).unwrap().mailbox_capacity,
            ),
            operands,
        ))
    }
    /// The arguments of `init`, evaluated in order.
    pub(super) fn mail_init_operands(
        &mut self,
        scope: &mut Scope,
        id: usize,
        args: &[Expr],
    ) -> Result<Vec<Value>, String> {
        let types = self.declarations.mail_init_types(id)?;
        if args.len() != types.len() {
            return Err(error("E_TYPE: actor init arity"));
        }
        // Values cross heaps through the array accessors of the caller.
        self.uses_arrays = true;
        let mut operands = Vec::new();
        for (arg, ty) in args.iter().zip(types) {
            self.check_kept_targets(ty, arg)?;
            operands.push(
                self.expression_expected(scope, arg, Some(ty))
                    .map(|value| self.share_copy_sum(value))?
                    .expect(ty, ty.owner())?,
            );
        }
        Ok(operands)
    }
    fn answers(&self, actor: usize) -> bool {
        let mail = self.declarations.mail(actor);
        mail.is_some_and(|mail| !mail.answers.is_empty())
    }
    /// `actor.send(message)` or `actor.send(message, timeout_ms = ms)` to an actor that answers.
    fn mail_request(
        &mut self,
        scope: &mut Scope,
        actor: usize,
        receiver: Value,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        if self.in_init {
            return Err(error("E_STATE: init cannot send"));
        }
        let (message, limit) = match args {
            [message] => (message, None),
            [message, Expr::NamedArg(label, limit)] if label == "timeout_ms" => {
                (message, Some(limit))
            }
            _ => {
                return Err(error("expected message and optional timeout_ms on send"));
            }
        };
        let message = self.expression(scope, message)?;
        let answers = &self.declarations.mail(actor).expect("mail actor").answers;
        let (ordinal, reply) = answers
            .iter()
            .enumerate()
            .find(|(_, answer)| Ty::Class(answer.message) == message.ty)
            .map(|(ordinal, answer)| (ordinal, answer.reply))
            .ok_or_else(|| error("message outside actor receives contract"))?;
        let ty = message.ty;
        let mut operands = vec![receiver, message.expect(ty, true)?];
        if let Some(limit) = limit {
            operands.push(self.expression(scope, limit)?.expect(Ty::Int, false)?);
        }
        self.uses_arrays = true;
        let Ty::Result(result) = self.declarations.result_type(reply, Ty::RequestError) else {
            unreachable!()
        };
        let request = CliOp::MailRequest(self.declarations.mail_index(actor), ordinal, self.site);
        Ok(self.cli_value(Ty::RequestFutureV2(result), request, operands))
    }
    /// `mail.respond_with(answer)` in a receive that answers requests.
    pub(super) fn mail_reply(
        &mut self,
        scope: &mut Scope,
        callee: &Expr,
        args: &[Expr],
    ) -> Result<Option<TypedValue>, String> {
        let Expr::Member(receiver, name) = callee else {
            return Ok(None);
        };
        let Expr::Name(local) = receiver.as_ref() else {
            return Ok(None);
        };
        if !matches!(name.as_str(), "respond_with" | "reply")
            || !scope.get(local).is_some_and(|b| b.ty == Ty::MailToken)
        {
            return Ok(None);
        }
        let actor = self.signature.actor.expect("mail token outside its actor");
        if !self.answers(actor) {
            return Err(error("only a receive that answers requests has a reply"));
        }
        if self.capture_limit.is_some() {
            return Err(error("a task cannot answer for its receive"));
        }
        if self.claimed_http {
            return Err(error("duplicate or wrong-mode explicit reply"));
        }
        let [reply] = args else {
            return Err(error("respond_with arity"));
        };
        let answers = &self.declarations.mail(actor).expect("mail actor").answers;
        let ordinal = self
            .reply_protocol
            .or_else(|| (answers.len() == 1).then_some(0))
            .ok_or_else(|| error("union mail reply requires narrowed protocol"))?;
        let expected = answers[ordinal].reply;
        let reply = self
            .expression_expected(scope, reply, Some(expected))?
            .expect(expected, expected.owner())?;
        self.claimed_http = true;
        self.uses_arrays = true;
        let result = self.declarations.result_type(Ty::Void, Ty::ReplyError);
        let schema = Declarations::sum_schema(result).expect("Result schema");
        let index = self.declarations.mail_index(actor);
        let answer = CliOp::MailReply(index, ordinal, schema);
        Ok(Some(self.cli_value(result, answer, vec![reply])))
    }
    pub(super) fn mail_method(
        &mut self,
        scope: &mut Scope,
        actor: usize,
        receiver: Value,
        name: &str,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        if self.state_guard.is_some() {
            return Err(error(
                "E_STATE: actor operation inside a critical state loan",
            ));
        }
        match (name, args) {
            ("send" | "try_send" | "try_send_result", [message]) if !self.answers(actor) => {
                if self.in_init {
                    return Err(error("E_STATE: init cannot send"));
                }
                self.uses_arrays = true;
                let messages = self
                    .declarations
                    .mail(actor)
                    .expect("mail actor")
                    .messages
                    .clone();
                let (ordinal, value) = if let [ty] = messages.as_slice() {
                    (0, self.expression_expected(scope, message, Some(*ty))?)
                } else {
                    let value = self.expression(scope, message)?;
                    let ordinal = messages
                        .iter()
                        .position(|ty| *ty == value.ty)
                        .ok_or_else(|| error("E_TYPE: message outside the actor's mail type"))?;
                    (ordinal, value)
                };
                let ty = messages[ordinal];
                let value = value
                    .expect(ty, ty.owner())
                    .map_err(|failure| format!("{failure} (E_TYPE: actor message)"))?;
                let result = self.declarations.result_type(Ty::SendAck, Ty::SendError);
                let schema = Declarations::sum_schema(result).expect("Result schema");
                Ok(self.cli_value(
                    result,
                    CliOp::MailSend(
                        self.declarations.mail_index(actor),
                        ordinal,
                        schema,
                        self.site,
                    ),
                    vec![receiver, value],
                ))
            }
            ("send", args) if self.answers(actor) => {
                self.mail_request(scope, actor, receiver, args)
            }
            ("try_send" | "try_send_result", _) if self.answers(actor) => Err(error(
                "E_TYPE: this actor answers every message, so use await actor.send(message)",
            )),
            ("request" | "ask", _) => Err(error(NO_REQUEST)),
            ("get_done", []) => Ok(TypedValue::owned(Ty::DoneFuture, receiver)),
            ("get_ready", []) => Ok(TypedValue::owned(Ty::SpawnFuture(actor), receiver)),
            ("send" | "try_send" | "try_send_result" | "get_done" | "get_ready", _) => {
                Err(error("E_TYPE: ActorRef method arity"))
            }
            _ => Err(error(
                "E_PRIVATE: ActorRef exposes send, get_ready and get_done only",
            )),
        }
    }
}
impl Declarations {
    /// Position in the compiled table of general actors.
    pub(super) fn mail_index(&self, id: usize) -> usize {
        (0..id).filter(|actor| self.is_mail_actor(*actor)).count()
    }
    /// Position of `message` in an actor's mail type.
    pub(super) fn mail_ordinal(&self, actor: usize, message: Ty) -> Option<usize> {
        self.mail(actor)?
            .messages
            .iter()
            .position(|ty| *ty == message)
    }
    fn mail_init_types(&self, id: usize) -> Result<Vec<Ty>, String> {
        Ok(self
            .mail(id)
            .ok_or_else(|| error("actor spawn contract"))?
            .init_types
            .clone())
    }
    fn mail_contract(
        &self,
        actor: &ActorSignature,
        mail: &MailActorSignature,
    ) -> MailActorContract {
        let list = |types: &[Ty]| {
            let types: Vec<_> = types.iter().map(|ty| self.contract_type(*ty)).collect();
            types.join(",")
        };
        let fields = actor.fields.iter().map(|field| {
            let binding = if field.mutable { "let" } else { "val" };
            format!("{binding} {}:{};", field.name, self.contract_type(field.ty))
        });
        let mut messages = list(&mail.messages);
        if !mail.answers.is_empty() {
            let replies: Vec<_> = mail.answers.iter().map(|answer| answer.reply).collect();
            messages += &format!("=>{}", list(&replies));
        }
        MailActorContract {
            messages,
            init: list(&mail.init_types),
            state: fields.collect(),
        }
    }
    /// A type by its full name and shape. Types here already have a transfer
    /// layout or are state fields, so they are finite.
    pub(super) fn contract_type(&self, ty: Ty) -> String {
        let named = |names: &HashMap<(usize, String), usize>, id: usize| {
            // Other files of the namespace have entries for the same number.
            let found = names
                .iter()
                .filter(|((unit, name), value)| {
                    **value == id && self.units[*unit].declares_type(name)
                })
                .min();
            found.map_or_else(String::new, |(key, _)| self.contract_name(key))
        };
        match ty {
            Ty::Int => "int".into(),
            Ty::Double => "double".into(),
            Ty::Bool => "bool".into(),
            Ty::Text => "String".into(),
            Ty::Bytes => "bytes".into(),
            Ty::Void => "void".into(),
            Ty::Array(id) => format!("[{}]", self.contract_type(self.array_element(id))),
            Ty::Option(id) => {
                let value = self.option_types.borrow()[id];
                format!("Option<{}>", self.contract_type(value))
            }
            Ty::Result(id) => {
                let (ok, err) = self.result_types.borrow()[id];
                format!(
                    "Result<{},{}>",
                    self.contract_type(ok),
                    self.contract_type(err)
                )
            }
            Ty::Channel(id) => {
                let value = self.channel_types.borrow()[id];
                format!("Channel<{}>", self.contract_type(value))
            }
            Ty::ActorRef(id) => format!("ActorRef<{}>", self.actors[id].name),
            Ty::Class(id) => {
                let fields = self.classes[id].fields.iter().map(|field| {
                    let binding = if field.mutable { "let" } else { "val" };
                    format!("{binding} {}:{};", field.name, self.contract_type(field.ty))
                });
                let fields: String = fields.collect();
                format!("class {}{{{fields}}}", named(&self.class_names, id))
            }
            Ty::Enum(id) | Ty::Data(id) => {
                let name = match self.target_message(ty) {
                    Some(message) => format!("ActorTargets<{}>", self.contract_type(message)),
                    None => named(&self.enum_names, id),
                };
                format!("enum {name}{{{}}}", self.enum_contract(id))
            }
            // Not a message, argument or state type. The text says so, and the
            // runtime refuses to upgrade an actor whose contract holds it.
            _ => "?".into(),
        }
    }
    /// The name of a declared type. A copy of a generic one is spelled with its
    /// type arguments. Its own name holds the places of files in the program,
    /// which an import can move.
    fn contract_name(&self, key: &(usize, String)) -> String {
        let Some(((unit, name), arguments)) = self.templates.origins.get(key) else {
            return self.unit_name(key.0) + &key.1;
        };
        let arguments: Vec<_> = arguments
            .iter()
            .map(|ty| self.contract_syntax(ty))
            .collect();
        format!("{}{name}<{}>", self.unit_name(*unit), arguments.join(", "))
    }
    fn contract_syntax(&self, ty: &TypeSyntax) -> String {
        let name = match ty.name.as_slice() {
            [marker, unit, name] if marker == generics::UNIT => {
                let unit = unit.parse().expect("the unit of a resolved type");
                return self.contract_name(&(unit, name.clone()));
            }
            name => name.join("."),
        };
        if ty.args.is_empty() {
            return name;
        }
        let args: Vec<_> = ty.args.iter().map(|ty| self.contract_syntax(ty)).collect();
        format!("{name}<{}>", args.join(", "))
    }
    fn unit_name(&self, unit: usize) -> String {
        let unit = &self.units[unit];
        let mut name = String::new();
        for part in [
            unit.namespace.as_deref(),
            unit.module.as_ref().map(|(module, _)| module.as_str()),
        ]
        .into_iter()
        .flatten()
        {
            name += part;
            name.push('.');
        }
        name
    }
    pub(super) fn mail_programs(&self, tasks: &HashMap<usize, usize>) -> Vec<MailActorProgram> {
        self.actors
            .iter()
            .filter_map(|actor| {
                let mail = actor.mail.as_ref()?;
                Some(MailActorProgram {
                    name: actor.name.clone(),
                    serial: actor.serial,
                    isolated: actor.isolated,
                    hosted: mail.durable || mail.outputs,
                    converses: actor.converses,
                    outputs: mail.outputs,
                    messages: mail.message_layouts.clone(),
                    answers: mail
                        .answers
                        .iter()
                        .map(|answer| answer.reply_layout.clone())
                        .collect(),
                    init: mail.init_layouts.clone(),
                    arguments: mail.arguments(),
                    state_kinds: mail.state_kinds.clone(),
                    contract: self.mail_contract(actor, mail),
                    start: tasks[&actor.init.expect("start hook")],
                    receive: tasks[&actor.function],
                    tear_down: actor.retire.map(|hook| tasks[&hook]),
                    fields: mail
                        .slots
                        .iter()
                        .zip(&mail.literals)
                        .map(|(slot, literal)| self.mail_field(slot, literal.clone()))
                        .collect(),
                    migrations: self.mail_migrations(&mail.migrations, tasks),
                })
            })
            .collect()
    }
}
pub(crate) const SEND_ERROR_SCHEMA: i64 = (1 << 25) + 9;
pub(super) const RESULT_OK: i64 = 11;
pub(super) const RESULT_ERR: i64 = 12;

pub(super) fn contains_return(body: &[Stmt]) -> bool {
    body.iter().any(|statement| match statement {
        Stmt::Return(_) => true,
        Stmt::For(_, _, _, body)
        | Stmt::ForEach(_, _, _, body)
        | Stmt::Loop(body)
        | Stmt::TaskScope(body) => contains_return(body),
        Stmt::If(_, yes, no) | Stmt::Try(yes, _, no) => contains_return(yes) || contains_return(no),
        Stmt::Protect(body, cleanup) => contains_return(body) || contains_return(&cleanup.body),
        Stmt::ActorMatch(_, arms) => arms.iter().any(|(_, _, body)| contains_return(body)),
        Stmt::TryWriteMatch(_, arms) => arms.iter().any(|(_, _, body)| contains_return(body)),
        Stmt::EnumMatch(_, arms) => arms.iter().any(|(_, body)| contains_return(body)),
        _ => false,
    })
}
pub(super) fn one_persistence_modifier() -> String {
    error("E_ACTOR_PERSISTENCE_MODIFIER: an actor has at most one of `persistent` and `durable`")
}
impl Parser {
    /// `durable`, or a refusal of `persistent`, which needs hooks of its own.
    pub(super) fn durable_modifier(&mut self) -> Result<bool, String> {
        let durable = self.eat("durable");
        if !durable && !self.eat("persistent") {
            return Ok(false);
        }
        if matches!(self.peek(), "durable" | "persistent") {
            return Err(one_persistence_modifier());
        }
        if !durable {
            return Err(error(
                "persistent actors, with their own load_state and save_state, are not supported yet; the runtime stores the state of a `durable actor`",
            ));
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::super::parse;

    // A changed column must change the text: it is all that keeps an upgrade
    // from reading the arrays of the old code as something else.
    #[test]
    fn arguments_are_described_apart_from_the_contract() {
        let described = |start: &str| {
            let source = format!(
                "define enum Tier {{ Basic, Gold }}
                 define actor Cart as
                   state {{ let int total = 0; }}
                   {start}: void using state.write {{ return; }}
                   receive(ActorMail<int> mail): void using state.write {{
                     self.handle_state(critical-write |s| -> {{ s.total = mail.value; }});
                   }}
                 end
                 pub fnc main(): int {{ val c = spawn Cart(\"a\", Tier.Basic, 1); c.send(1); return 0; }}"
            );
            let mut program = parse(&source, &[]).unwrap();
            let actor = program.mail_actors.remove(0);
            (actor.arguments, actor.contract.init)
        };
        let (first, contract) = described("init(String customer, Tier tier, int number)");
        assert_eq!(first, "customer:String,tier:other,number:int");
        let (renamed, same) = described("init(String buyer, Tier tier, int count)");
        assert_eq!(renamed, "buyer:String,tier:other,count:int");
        assert_eq!(contract, same);
    }
    #[test]
    fn the_contract_names_every_state_array() {
        let source = "define enum Colour { Red, Blue }
             define inverted class Item as
               pub let int n; pub let Colour colour;
               pub constructor(int n) { self.n = n; self.colour = Colour.Red; }
             end
             define actor Shelf as
               state {
                 let Array<bool> flags = new Array<bool>();
                 let InvertedArray<Item> items = new InvertedArray<Item>();
               }
               receive(ActorMail<int> mail): void using state.write {
                 self.handle_state(critical-write |s| -> { s.items.push(new Item(mail.value)); });
               }
             end
             pub fnc main(): int { val s = spawn Shelf(); s.send(1); return 0; }";
        let program = parse(source, &[]).unwrap();
        assert_eq!(
            program.mail_actors[0].contract.state,
            "let flags:[bool];let items:class $InvertedArray.Item{val $n:[int];\
             val $colour:[enum Colour{Red{},Blue{}}];};"
        );
    }
}
