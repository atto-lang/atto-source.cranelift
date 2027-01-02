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
    pub(crate) outputs: bool,
    pub(crate) messages: Vec<ActorValueLayout>,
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
    /// `ActorMail<String>` is also the older HTTP claim ticket, so a graph
    /// that uses HTTP keeps that meaning.
    pub(super) fn is_mail(&self, http_graph: bool) -> bool {
        let [message] = self.receive.params.as_slice() else {
            return false;
        };
        let [payload] = message.ty.args.as_slice() else {
            return false;
        };
        self.contract.is_none()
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
        self.cover_type(None);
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
        body.splice(0..0, entry);
        if !(type_parameters.is_empty() && own_parameters.is_empty()) {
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
            Ty::Int | Ty::Double | Ty::Bool | Ty::Enum(_) => Ok(STATE_ARRAY),
            Ty::Text => Ok(STATE_TEXT_ARRAY),
            _ => Err(error(
                "E_STATE: an array in actor state holds int, double, bool, String or plain enum values",
            )),
        };
        elements.iter().map(kind).collect()
    }
    /// Whether a value of this type names a running actor.
    fn holds_actor(&self, ty: Ty) -> bool {
        let (mut open, mut seen) = (vec![ty], HashSet::new());
        while let Some(ty) = open.pop() {
            match ty {
                Ty::ActorRef(_) => return true,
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
    /// Runtime kind of every cell of a state field.
    pub(super) fn state_kinds(&self, ty: Ty) -> Result<Vec<u64>, String> {
        if let Some(cells) = self.enum_cells(ty) {
            let kind = |cell: &Ty| if *cell == Ty::Text { 3 } else { 1 };
            return Ok(cells.iter().map(kind).collect());
        }
        Ok(vec![match ty {
            Ty::Int | Ty::Double => 1,
            Ty::ActorRef(target) if self.is_mail_actor(target) => 1,
            Ty::Bool => 2,
            Ty::Text => 3,
            _ => {
                return Err(error(
                    "E_STATE: actor state fields are int, double, bool, String, enum, ActorRef, Array or InvertedArray",
                ));
            }
        }])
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
        let replaced = migration::start_may_assign(&hooks, &actor.members);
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
            if actor.durable && kinds.contains(&STATE_TEXT_ARRAY) {
                return Err(error(format!(
                    "E_NON_PERSISTABLE_STATE: an array of String cannot be stored yet: {}",
                    field.name
                )));
            }
            if kinds.is_empty() {
                kinds = self.state_kinds(ty)?;
            }
            state_kinds.extend(kinds);
            let kept = field
                .init
                .as_ref()
                .filter(|_| !replaced.contains(&field.name));
            literals.push(kept.and_then(migration::literal));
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
            function,
            fields,
            init: Some(init),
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
impl Checker<'_> {
    /// The function behind `name(...)` or `self.name(...)` in a general actor.
    pub(super) fn mail_timer(&mut self, scope: &mut Scope, method: &str, args: &[Expr]) -> Result<TypedValue, String> {
        let id = self.signature.actor.ok_or_else(|| error("E_ACTOR_TIMER: no actor"))?;
        let actor = &self.declarations.actors[id];
        if !actor.serial || actor.isolated || self.state_guard.is_some()
            || self.signature.name != format!("$actor_{id}")
            || self.mail_actor().unwrap().messages.as_slice() != [Ty::Int]
        {
            return Err(error("E_ACTOR_TIMER: requires a serial int mail receive outside state guards"));
        }
        if matches!(method, "become" | "is_behavior") {
            let [mode] = args else { return Err(error("E_ACTOR_BEHAVIOR: expected one enum value")); };
            let mode = self.expression(scope, mode)?;
            let Ty::Enum(family) = mode.ty else {
                return Err(error("E_ACTOR_BEHAVIOR: expected a fieldless enum"));
            };
            if *self.behavior_enum.get_or_insert(family) != family {
                return Err(error("E_ACTOR_BEHAVIOR: use one fieldless enum per actor"));
            }
            let set = method == "become";
            return Ok(self.cli_value(if set { Ty::Void } else { Ty::Bool }, CliOp::MailBehavior(set), vec![mode.value]));
        }
        let mut key = Value::Int(0);
        let mut delay = Value::Int(0);
        let mut payload = Value::Int(0);
        let (mode, ty) = match (method, args) {
            // Fuse the directly subscribed sleep future into one mailbox wake.
            // Keep source evaluation order (duration, success mail, failure mail).
            ("pipe_to_self", [future, success, failure]) => {
                let Expr::Call(callee, params) = future else {
                    return Err(error("E_ACTOR_PIPE: expected process.sleep_async future"));
                };
                if scope.contains_key("process") || params.len() != 1
                    || !matches!(callee.as_ref(), Expr::Member(root, method)
                        if matches!(root.as_ref(), Expr::Name(name) if name == "process") && method == "sleep_async")
                {
                    return Err(error("E_ACTOR_PIPE: expected process.sleep_async future"));
                }
                key = self.expression(scope, &params[0])?.expect(Ty::Int, false)?;
                delay = self.expression(scope, success)?.expect(Ty::Int, false)?;
                payload = self.expression(scope, failure)?.expect(Ty::Int, false)?;
                (7, Ty::Int)
            }
            ("end", []) => (0, Ty::Void),
            ("cancel_timer", [target]) => {
                let target = self.expression(scope, target)?;
                let mode = match target.ty {
                    Ty::Int => 4,
                    Ty::Text => 5,
                    _ => return Err(error("E_ACTOR_TIMER: expected name or handle")),
                };
                key = target.value;
                (mode, Ty::Bool)
            }
            ("set_timer", [name, ms, message]) => {
                key = self.expression(scope, name)?.expect(Ty::Text, false)?;
                delay = self.expression(scope, ms)?.expect(Ty::Int, false)?;
                payload = self.expression(scope, message)?.expect(Ty::Int, false)?;
                (3, Ty::Int)
            }
            ("send_after" | "send_every" | "set_receive_timeout", [ms, message]) => {
                delay = self.expression(scope, ms)?.expect(Ty::Int, false)?;
                payload = self.expression(scope, message)?.expect(Ty::Int, false)?;
                (match method { "send_after" => 1, "send_every" => 2, _ => 6 }, Ty::Int)
            }
            _ => return Err(error("E_ACTOR_TIMER: incorrect arguments")),
        };
        Ok(self.cli_value(ty, CliOp::MailTimer(mode), vec![key, delay, payload]))
    }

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
                        .expression_expected(&mut Scope::new(), initial, Some(field.ty))?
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
                actor: Some(actor),
                result: Ty::Void,
                parameters: 0,
                locals: self.locals,
                local_types: self.local_types.clone(),
                body,
            },
            captures,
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
        for (ty, name, body) in arms {
            let ty = self.declarations.resolve_type(self.signature.unit, ty)?;
            let ordinal = members
                .iter()
                .position(|member| *member == ty)
                .ok_or_else(|| error("unknown actor message arm"))?;
            if !seen.insert(ordinal) {
                return Err(error("duplicate actor message arm"));
            }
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
        self.exclusive_arms(scope, vec![], lowered, false, None)
    }
    /// `do match result over on Ok(v) -> {...} on Err(e) -> {...} end`.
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
        self.uses_text = true;
        let mut chain = vec![Instruction::Panic(Value::Text("invalid match tag".into()))];
        let mut all_return = true;
        let mut continuing: Option<Scope> = None;
        let mut ends = Vec::new();
        let (mut left, mut audit_ends) = (arms.len(), Vec::new());
        if let Some(audit) = &mut self.audit {
            audit.statement_end();
        }
        for (condition, bindings, body) in arms.into_iter().rev() {
            left -= 1;
            // One of the arms runs, so the last one needs no branch of its own.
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
                if let Some(previous) = &continuing {
                    self.check_request_join(scope, previous, &arm_scope)?;
                }
                ends.push(arm_scope.clone());
                continuing = Some(arm_scope);
            }
            chain = vec![Instruction::If(condition, selected, chain)];
        }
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
    pub(super) fn mail_state_read(&mut self, index: usize, ty: Ty) -> TypedValue {
        let actor = self.signature.actor.expect("mail actor state");
        let first = self.declarations.mail(actor).expect("mail actor").slots[index].cell;
        self.read_cells(first, ty)
    }
    pub(super) fn read_cells(&mut self, first: usize, ty: Ty) -> TypedValue {
        if let Ty::Data(id) = ty {
            self.uses_cli = true;
            let count = self.declarations.enum_cells(ty).map_or(0, <[Ty]>::len);
            let cells = (0..count)
                .map(|at| Value::Cli(CliOp::MailStateGet(first + at), vec![]))
                .collect();
            return TypedValue::plain(ty, Value::Product(Declarations::enum_schema(id), cells));
        }
        self.cli_value(ty, CliOp::MailStateGet(first), vec![])
    }
    /// An array field inside a loan. Every read in the loan names one local,
    /// which the loan binds first (`bind_state_arrays`).
    pub(super) fn mail_state_array(
        &mut self,
        index: usize,
        ty: Ty,
        mutable: bool,
    ) -> Result<TypedValue, String> {
        let write = self.state_guard.as_ref().is_some_and(|(_, write)| *write);
        let local = match self.state_arrays.get(&index) {
            Some((local, _)) => *local,
            None => {
                let local = self.hidden_local(ty)?;
                self.state_arrays.insert(index, (local, mutable && write));
                local
            }
        };
        let root = MAX_LOCALS + index;
        self.temporary_loans.insert(root);
        Ok(TypedValue {
            ty,
            access: Access::Read,
            value: Value::Local(local),
            root: Some(root),
            place: Some(root),
            writable: mutable && write,
        })
    }
    /// Names the actor's own arrays. A loan that may write also makes the
    /// runtime keep what a failed turn returns to.
    pub(super) fn bind_state_arrays(&mut self) -> Vec<Instruction> {
        let Some(actor) = self.signature.actor else {
            return Vec::new();
        };
        std::mem::take(&mut self.state_arrays)
            .into_iter()
            .map(|(index, (local, write))| {
                let mail = self.declarations.mail(actor).expect("mail actor");
                let first = mail.state_array(mail.slots[index].cell);
                let ty = self.declarations.actors[actor].fields[index].ty;
                let count = self.declarations.state_arrays(ty).expect("state array");
                let mut arrays = (0..count).map(|at| {
                    let touch = if write && at == 0 { count } else { 0 };
                    Value::Cli(CliOp::MailStateArray(first + at, touch), vec![])
                });
                let value = match ty {
                    Ty::Class(store) => {
                        Value::New(store, self.mutable_mask(store), arrays.collect())
                    }
                    _ => arrays.next().expect("one array"),
                };
                Instruction::Let(local, value)
            })
            .collect()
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
        let first = self.declarations.mail(actor).expect("mail actor").slots[index].cell;
        self.write_cells(first, ty, value)
    }
    pub(super) fn write_cells(
        &mut self,
        first: usize,
        ty: Ty,
        value: Value,
    ) -> Result<Value, String> {
        self.uses_cli = true;
        let set = |at: usize, value| Value::Cli(CliOp::MailStateSet(first + at), vec![value]);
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
            CliOp::MailSpawn(ordinal, selection, self.site, self.declarations.mail(id).unwrap().mailbox_capacity),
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
                self.expression_expected(scope, arg, Some(ty))?
                    .expect(ty, ty.owner())?,
            );
        }
        Ok(operands)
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
            ("send" | "try_send" | "try_send_result", [message]) => {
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
            ("register_name" | "unregister_name" | "lookup_name", [key]) => {
                if self.in_init || self.declarations.actors[actor].isolated {
                    return Err(error("E_ACTOR_DIRECTORY: trusted local actor required"));
                }
                let key = self.expression(scope, key)?.expect(Ty::Text, false)?;
                let (mode, result, schema) = if name == "lookup_name" {
                    self.uses_arrays = true;
                    let result = self.declarations.result_type(Ty::ActorRef(actor), Ty::SendError);
                    (2, result, Declarations::sum_schema(result).expect("directory result"))
                } else {
                    (u8::from(name == "unregister_name"), Ty::Bool, 0)
                };
                Ok(self.cli_value(result, CliOp::MailDirectory(mode, schema), vec![receiver, key]))
            }
            ("watch" | "logical_id" | "incarnation", []) => {
                let (mode, ty) = match name {
                    "watch" => (0, Ty::ActorWatch),
                    "logical_id" => (1, Ty::Int),
                    _ => (2, Ty::Int),
                };
                Ok(self.cli_value(ty, CliOp::MailObserve(mode), vec![receiver]))
            }
            ("watch" | "logical_id" | "incarnation", _) => Err(error("E_ACTOR_WATCH: expected no arguments")),
            ("get_done", []) => Ok(TypedValue::owned(Ty::DoneFuture, receiver)),
            ("get_ready", []) => Ok(TypedValue::owned(Ty::SpawnFuture(actor), receiver)),
            ("send" | "try_send" | "try_send_result" | "get_done" | "get_ready", _) => Err(error("E_TYPE: ActorRef method arity")),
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
        MailActorContract {
            messages: list(&mail.messages),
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
                    outputs: mail.outputs,
                    messages: mail.message_layouts.clone(),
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

impl Parser {
    /// A declaration creates typed hidden bindings at the beginning of main.
    /// Arguments go through the normal actor startup checker and READY path.
    pub(super) fn supervisor_start(&mut self) -> Result<(String, Vec<Stmt>), String> {
        let root = self.name()?;
        self.need("as")?;
        self.need("policy")?;
        if !self.eat("{") { return Err(error("E_SUPERVISOR: expected policy braces")); }
        let mut strategy = None;
        let mut limit = None;
        let mut window = None;
        while !self.eat("}") {
            let key = self.name()?;
            self.need(":")?;
            match key.as_str() {
                "strategy" if strategy.is_none() => {
                    self.need("#")?;
                    strategy = Some(match self.name()?.as_str() {
                        "one_for_one" => 0,
                        "one_for_all" => 1,
                        "rest_for_one" => 2,
                        _ => return Err(error("E_SUPERVISOR: unknown strategy")),
                    });
                }
                "max_restarts" if limit.is_none() => limit = Some(self.policy_number(0, 4096)?),
                "within_ms" if window.is_none() => window = Some(self.policy_number(1, 9_223_372_036_854)?),
                _ => return Err(error("E_SUPERVISOR: duplicate or unknown policy field")),
            }
            if !self.eat(",") { self.need("}")?; break; }
        }
        let (Some(strategy), Some(limit), Some(window)) = (strategy, limit, window) else {
            return Err(error("E_SUPERVISOR: incomplete policy"));
        };
        for token in ["async", "on_start", "(", ")"] { self.need(token)?; }
        if !self.eat("->") { self.need(":")?; }
        self.need("void")?;
        self.need("{")?;
        let mut names = HashSet::new();
        let mut start = Vec::new();
        while !self.eat("}") {
            for token in ["await", "self", ".", "spawn_actor", "("] { self.need(token)?; }
            let child = self.ty(0)?;
            if child.name.len() != 1 || !child.args.is_empty() || child.name[0] == root
                || names.len() >= 256 || !names.insert(child.name[0].clone()) {
                return Err(error("E_SUPERVISOR_CHILD: duplicate or invalid child"));
            }
            let name = format!("$supervised${root}${}", child.name[0]);
            let args = self.arguments(0)?;
            if args.len() > 64 || !args.iter().all(|a| matches!(a, Expr::Int(_) | Expr::Bool(_) | Expr::Text(_))
                || matches!(a, Expr::Prefix(sign, value) if sign == "-" && matches!(value.as_ref(), Expr::Int(_)))) {
                return Err(error("E_SUPERVISOR_CHILD: expected scalar startup literals"));
            }
            for token in [",", "restart", ":", "#"] { self.need(token)?; }
            let (allowed, permanent) = match self.name()?.as_str() {
                "temporary" => (-1, 0), // A zero transient budget still escalates.
                "transient" => (limit, 0),
                "permanent" => (limit, 1),
                _ => return Err(error("E_SUPERVISOR_CHILD: unsupported restart mode")),
            };
            self.need(")")?;
            self.need(";")?;
            let spawn = Expr::Spawn(child, args, None, SupervisorSelection::InheritedLegacy);
            let ready = Expr::Prefix("await".into(), Box::new(spawn));
            // Native continuation lowering requires an await at a statement boundary.
            let slot = format!("$ready${root}${}", start.len());
            start.push(Stmt::Let(slot.clone(), None, ready, BindingFlavor::Read));
            let bound = Expr::Call(Box::new(Expr::Name("$supervise".into())),
                vec![Expr::Name(slot), Expr::Int(allowed), Expr::Int(window), Expr::Int(strategy), Expr::Int(permanent)]);
            start.push(Stmt::Let(name, None, bound, BindingFlavor::Read));
        }
        self.need("end")?;
        if start.is_empty() { return Err(error("E_SUPERVISOR_CHILD: empty supervisor")); }
        Ok((root, start))
    }

    fn policy_number(&mut self, low: i64, high: i64) -> Result<i64, String> {
        let number = self.peek().parse::<i64>().ok().filter(|n| (low..=high).contains(n))
            .ok_or_else(|| error("E_SUPERVISOR: invalid policy bound"))?;
        self.at += 1;
        Ok(number)
    }
}
