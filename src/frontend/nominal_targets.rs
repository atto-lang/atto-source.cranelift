//! Fixed target lists and reserved actors: `ActorTargets<T>`, its builder,
//! `DeliveryReport` and `ActorSlot<A>`.
//!
//! A target list is an immutable record holding one string of
//! `actor:message,` entries, where `message` is the position of `T` in that
//! actor's mail type. It is stored, sent and freed exactly like an enum with a
//! string field, so every actor owns its own copy. A report holds one
//! character per target.
use super::enums::Enum;
use super::*;

/// Whether this names a value that `hoist_early` gave its own step.
pub(super) fn is_step(expr: &Expr) -> bool {
    matches!(expr, Expr::Name(name) if name.starts_with("$early"))
}

/// `Some(x)`, `Ok(x)` and `Err(x)` run nothing of their own.
fn wraps(expr: &Expr) -> bool {
    matches!(expr, Expr::Call(callee, _)
        if matches!(callee.as_ref(), Expr::Name(name) if matches!(name.as_str(), "Some" | "Ok" | "Err")))
}

/// The type of the named object that this argument or receiver lends.
fn lent_name(scope: &Scope, expr: &Expr) -> Option<Ty> {
    match expr {
        Expr::Name(name) => scope
            .get(name)
            .map(|binding| binding.ty)
            .filter(|ty| ty.owner()),
        Expr::NamedArg(_, value) => lent_name(scope, value),
        Expr::Prefix(op, value) if matches!(op.as_str(), "borrow!" | "borrow! mut" | "mut") => {
            lent_name(scope, value)
        }
        _ => None,
    }
}

/// Whether evaluating this waits, apart from the bodies of functions in it.
fn waits(expr: &mut Expr) -> bool {
    let (mut found, mut depth) = (false, 0usize);
    let visited = generics::walk_expr(expr, &mut |node| {
        match node {
            generics::Node::Open => depth += 1,
            generics::Node::Close => depth -= 1,
            generics::Node::Expr(Expr::Prefix(op, _)) if depth == 0 => {
                found |= matches!(op.as_str(), "await" | FINISH | "readch");
            }
            _ => {}
        }
        Ok(())
    });
    visited.is_ok() && found
}

/// What `hoist_early` knows about the parts of a statement before this one.
#[derive(Default)]
struct Steps {
    /// Something has its own step now.
    moved: bool,
    /// Something before this part had an effect, or read what can change.
    effects: bool,
    /// An object with a name is lent to the call that this is an argument of.
    lent: bool,
    /// Inside an operator that has to see a wait itself.
    held: bool,
    /// At the expression of the statement, which may wait as it is.
    whole: bool,
}

pub(super) const MAX_TARGETS: i64 = 256;
const ERRORS: [&str; 3] = ["DuplicateTarget", "InvalidTarget", "ResourceLimit"];
/// Must match the characters written by ores_source_mail_broadcast.
const STATUSES: [&str; 5] = ["Admitted", "Full", "Closed", "Terminated", "Denied"];

/// The types behind this page, registered only in programs that name them.
#[derive(Default)]
pub(super) struct TargetTypes {
    /// Message type, list record and builder class.
    lists: Vec<(Ty, usize, usize)>,
    errors: Option<usize>,
    statuses: usize,
    report: usize,
}

impl Parser {
    /// `ActorTargets<T>` or `ActorSlot<A>` before a member call.
    pub(super) fn target_type_name(&self) -> bool {
        matches!(self.peek(), "ActorTargets" | "ActorSlot")
            && self.tokens.get(self.at + 1).is_some_and(|v| v == "<")
    }
}

fn builder_class(index: usize) -> RawClass {
    let field = |name: &str, ty: &str, mutable| RawField {
        name: name.into(),
        ty: TypeSyntax {
            name: vec![ty.into()],
            args: vec![],
            lifetime: None,
        },
        public: Visibility::Private,
        mutable,
        writable_ref: false,
        init: None,
    };
    RawClass {
        name: format!("$ActorTargetsBuilder{index}"),
        type_parameters: vec![],
        copy: false,
        public: Visibility::Public,
        value_type: false,
        inverted: false,
        fields: vec![
            field("$entries", "String", true),
            field("$limit", "int", false),
        ],
        methods: vec![],
        constructor: None,
        implements: vec![],
        extends: None,
    }
}
/// One builder class for each written `ActorTargets<T>`; equal types share
/// the first.
pub(super) fn add_builder_classes(units: &mut [RawUnit]) {
    let count: usize = units.iter().map(|unit| unit.targets.len()).sum();
    if let Some(first) = units.first_mut() {
        first.classes.extend((0..count).map(builder_class));
    }
}

impl Declarations {
    pub(super) fn register_targets(&mut self) -> Result<(), String> {
        let written: Vec<(usize, TypeSyntax)> = self
            .units
            .iter()
            .enumerate()
            .flat_map(|(unit, raw)| raw.targets.iter().map(move |ty| (unit, ty.clone())))
            .collect();
        if written.is_empty() {
            return Ok(());
        }
        let mut add = |declared| {
            self.enums.push(declared);
            self.enums.len() - 1
        };
        self.targets.errors = Some(add(Enum::plain(&ERRORS)));
        self.targets.statuses = add(Enum::plain(&STATUSES));
        self.targets.report = add(Enum::text_record());
        for (index, (unit, syntax)) in written.into_iter().enumerate() {
            let message = self.resolve_sent(unit, &syntax)?;
            let copyable = matches!(message, Ty::Int | Ty::Double | Ty::Bool)
                || self
                    .enum_cells(message)
                    .is_some_and(|cells| !cells.contains(&Ty::Text));
            if !copyable {
                return Err(error(
                    "E_TYPE: ActorTargets messages are int, double, bool or an enum of those",
                ));
            }
            if self.targets.lists.iter().any(|(ty, _, _)| *ty == message) {
                continue;
            }
            let class = self.class_names[&(0, format!("$ActorTargetsBuilder{index}"))];
            let list = self.enums.len();
            self.enums.push(Enum::text_record());
            self.targets.lists.push((message, list, class));
        }
        Ok(())
    }
    pub(super) fn target_enum(&self, name: &str) -> Option<Ty> {
        let errors = self.targets.errors?;
        match name {
            "TargetsError" => Some(Ty::Enum(errors)),
            "DeliveryStatus" => Some(Ty::Enum(self.targets.statuses)),
            "DeliveryReport" => Some(Ty::Data(self.targets.report)),
            _ => None,
        }
    }
    /// The type written `name<args>` when it belongs to this page.
    pub(super) fn target_type(&self, unit: usize, ty: &TypeSyntax) -> Result<Option<Ty>, String> {
        let [name] = ty.name.as_slice() else {
            return Ok(None);
        };
        if !matches!(
            name.as_str(),
            "ActorTargets" | "ActorTargetsBuilder" | "ActorSlot"
        ) {
            return Ok(None);
        }
        let [argument] = ty.args.as_slice() else {
            return Err(error(format!("{name} requires one type")));
        };
        if name == "ActorSlot" {
            let actor = self.actor_index(unit, argument)?;
            if !self.is_mail_actor(actor) {
                return Err(error("E_TYPE: ActorSlot requires a general actor"));
            }
            return Ok(Some(Ty::Slot(actor)));
        }
        let message = self.resolve_sent(unit, argument)?;
        let (_, list, class) = self
            .targets
            .lists
            .iter()
            .find(|(ty, _, _)| *ty == message)
            .ok_or_else(|| error("E_TYPE: unsupported ActorTargets message"))?;
        Ok(Some(if name == "ActorTargets" {
            Ty::Data(*list)
        } else {
            Ty::Class(*class)
        }))
    }
    /// The message type of a target list.
    pub(super) fn target_message(&self, ty: Ty) -> Option<Ty> {
        let Ty::Data(id) = ty else { return None };
        self.targets
            .lists
            .iter()
            .find(|(_, list, _)| *list == id)
            .map(|(message, _, _)| *message)
    }
    fn target_builder(&self, ty: Ty) -> Option<(Ty, Ty)> {
        let Ty::Class(id) = ty else { return None };
        self.targets
            .lists
            .iter()
            .find(|(_, _, class)| *class == id)
            .map(|(message, list, _)| (*message, Ty::Data(*list)))
    }
    pub(super) fn is_report(&self, ty: Ty) -> bool {
        self.targets.errors.is_some() && ty == Ty::Data(self.targets.report)
    }
}

fn text(value: &str) -> Value {
    Value::Text(value.into())
}
fn concat(left: Value, right: Value) -> Value {
    Value::Binary(Binary::Concat, Box::new(left), Box::new(right))
}

impl Checker<'_> {
    /// `actor:message,` for one target.
    fn target_entry(
        &mut self,
        scope: &mut Scope,
        message: Ty,
        target: &Expr,
    ) -> Result<Value, String> {
        let target = self.expression(scope, target)?;
        let Ty::ActorRef(actor) = target.ty else {
            return Err(error("E_TYPE: a target is an ActorRef"));
        };
        let ordinal = self
            .declarations
            .mail_ordinal(actor, message)
            .ok_or_else(|| error("E_TYPE: this actor does not receive the list's message"))?;
        self.uses_text = true;
        Ok(concat(
            Value::ToText(Ty::Int, Box::new(target.value)),
            text(&format!(":{ordinal},")),
        ))
    }
    /// Checks the collected entries: `Result<ActorTargets<T>, TargetsError>`.
    fn target_list(
        &mut self,
        list: Ty,
        entries: Value,
        limit: Value,
    ) -> Result<TypedValue, String> {
        let Ty::Data(id) = list else {
            return Err(error("target list record"));
        };
        let failure = self
            .declarations
            .target_enum("TargetsError")
            .expect("registered");
        let result = self.declarations.result_type(list, failure);
        let schema = Declarations::sum_schema(result).expect("Result schema");
        let local = self.hidden_local(Ty::Text)?;
        let code = self.hidden_local(Ty::Int)?;
        let check = self
            .cli_value(
                Ty::Int,
                CliOp::MailTargets,
                vec![Value::Local(local), limit],
            )
            .value;
        let accepted = Value::Product(
            Declarations::enum_schema(id),
            vec![Value::Int(0), Value::Local(local)],
        );
        let choose = Value::Choose(
            Box::new(Value::Binary(
                Binary::Eq,
                Box::new(Value::Local(code)),
                Box::new(Value::Int(0)),
            )),
            Box::new(Value::Sum(schema, 1, Some(Box::new(accepted)))),
            Box::new(Value::Sum(
                schema,
                0,
                Some(Box::new(Value::Binary(
                    Binary::Sub,
                    Box::new(Value::Local(code)),
                    Box::new(Value::Int(1)),
                ))),
            )),
        );
        self.uses_text = true;
        Ok(TypedValue::owned(
            result,
            Value::Block(
                vec![
                    Instruction::Let(local, entries),
                    Instruction::Let(code, check),
                ],
                Box::new(choose),
            ),
        ))
    }
    /// Every call on the types of this page; `None` for any other call.
    pub(super) fn target_call(
        &mut self,
        scope: &mut Scope,
        callee: &Expr,
        args: &[Expr],
    ) -> Result<Option<TypedValue>, String> {
        let Expr::Member(receiver, name) = callee else {
            return Ok(None);
        };
        match receiver.as_ref() {
            Expr::Type(ty) => {
                if self.state_guard.is_some() {
                    return Err(error(
                        "E_STATE: actor operation inside a critical state loan",
                    ));
                }
                let declared = self
                    .declarations
                    .target_type(self.signature.unit, ty)?
                    .ok_or_else(|| error("unknown generic type"))?;
                self.target_factory(scope, declared, name, args).map(Some)
            }
            // `self.targets.broadcast(x)`
            Expr::Member(owner, field) if matches!(owner.as_ref(), Expr::Name(own) if own == "self" && !scope.contains_key(own)) => {
                self.broadcast(scope, field, name, args)
            }
            Expr::Name(local) => {
                let Some(binding) = scope.get(local) else {
                    return Ok(None);
                };
                let (index, ty) = (binding.index, binding.ty);
                if let Some((message, list)) = self.declarations.target_builder(ty) {
                    if binding.moved {
                        return Err(error(format!("use after move: {local}")));
                    }
                    let Ty::Class(class) = ty else { unreachable!() };
                    let entries = || Value::TextField(class, 0, Box::new(Value::Local(index)));
                    return match (name.as_str(), args) {
                        ("add", [target]) => {
                            let entry = self.target_entry(scope, message, target)?;
                            let added = self.hidden_local(Ty::Text)?;
                            let store = Instruction::SetField(
                                class,
                                0,
                                Ty::Text,
                                Value::Local(index),
                                concat(entries(), Value::Local(added)),
                                false,
                            );
                            Ok(Some(TypedValue::plain(
                                Ty::Void,
                                Value::Block(
                                    vec![Instruction::Let(added, entry), store],
                                    Box::new(Value::Int(0)),
                                ),
                            )))
                        }
                        ("build", []) => {
                            let limit = Value::Field(class, 1, Box::new(Value::Local(index)));
                            self.target_list(list, entries(), limit).map(Some)
                        }
                        _ => Err(error("an ActorTargets builder has add(ref) and build()")),
                    };
                }
                if let Ty::Slot(actor) = ty {
                    return self.slot_call(scope, local, actor, name, args).map(Some);
                }
                if self.declarations.is_report(ty) {
                    let ("status_at", [at]) = (name.as_str(), args) else {
                        return Err(error(
                            "a DeliveryReport has count, admitted_count and status_at(index)",
                        ));
                    };
                    let at = self.expression(scope, at)?.expect(Ty::Int, false)?;
                    let status = self
                        .declarations
                        .target_enum("DeliveryStatus")
                        .expect("registered");
                    let read = self.report_read(status, Value::Local(index), 0, at)?;
                    return Ok(Some(read));
                }
                if self.declarations.target_message(ty).is_some() {
                    return Err(error(
                        "E_TYPE: broadcast is called on an actor's own `val` field",
                    ));
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }
    /// `take! targets`: a list is a plain copy, so only its name ends.
    pub(super) fn take_targets(
        &mut self,
        scope: &mut Scope,
        name: &str,
    ) -> Result<Option<TypedValue>, String> {
        let binding = Self::local(scope, name)?;
        let (index, ty) = (binding.index, binding.ty);
        if self.declarations.target_message(ty).is_none() {
            return Ok(None);
        }
        let hook = self.signature.name.starts_with("$actor_init_");
        if index < self.signature.params.len() && !hook
            || self.capture_limit.is_some_and(|limit| index < limit)
        {
            return Err(error(
                "E_BORROW: take! requires a list this callable made; use copy!",
            ));
        }
        scope.get_mut(name).expect("checked binding").moved = true;
        self.record_exceptional_ownership(scope);
        Ok(Some(TypedValue::plain(ty, Value::Local(index))))
    }
    /// A new actor keeps the list, so a named one is passed with `copy!` or
    /// `take!`. A list made in the argument needs no marker.
    pub(super) fn check_kept_targets(&self, ty: Ty, arg: &Expr) -> Result<(), String> {
        if self.declarations.target_message(ty).is_none() {
            return Ok(());
        }
        match arg {
            // The unwrapped value of a postfix `?`.
            Expr::Name(name) if name.starts_with("$early") => Ok(()),
            Expr::Name(_) | Expr::Member(..) => Err(error(
                "E_BORROW: a new actor keeps this list; pass it with copy! or take!",
            )),
            Expr::Choose(_, yes, no) => {
                self.check_kept_targets(ty, yes)?;
                self.check_kept_targets(ty, no)
            }
            _ => Ok(()),
        }
    }
    fn target_factory(
        &mut self,
        scope: &mut Scope,
        declared: Ty,
        name: &str,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        if let Ty::Slot(actor) = declared {
            if name != "reserve" || !args.is_empty() {
                return Err(error("ActorSlot<A> has reserve()"));
            }
            self.spawned_without_host(actor)?;
            self.only_started(actor)?;
            let ordinal = self.declarations.mail_index(actor);
            let slot = self
                .cli_value(declared, CliOp::MailReserve(ordinal), vec![])
                .value;
            return Ok(TypedValue::owned(declared, slot));
        }
        let message = self
            .declarations
            .target_message(declared)
            .ok_or_else(|| error("ActorTargets<T> has of(...) and builder(limit)"))?;
        match name {
            "of" => {
                // Entries are joined left to right, so refs are read in order.
                let mut entries = text("");
                for (at, target) in args.iter().enumerate() {
                    let entry = self.target_entry(scope, message, target)?;
                    entries = if at == 0 {
                        entry
                    } else {
                        concat(entries, entry)
                    };
                }
                self.target_list(declared, entries, Value::Int(MAX_TARGETS))
            }
            "builder" => {
                let [limit] = args else {
                    return Err(error("ActorTargets.builder takes one limit"));
                };
                let limit = self.expression(scope, limit)?.expect(Ty::Int, false)?;
                let class = self
                    .declarations
                    .targets
                    .lists
                    .iter()
                    .find(|(ty, _, _)| *ty == message)
                    .expect("registered list")
                    .2;
                self.uses_text = true;
                Ok(TypedValue::owned(
                    Ty::Class(class),
                    Value::New(class, 1, vec![text(""), limit]),
                ))
            }
            _ => Err(error("ActorTargets<T> has of(...) and builder(limit)")),
        }
    }
    fn broadcast(
        &mut self,
        scope: &mut Scope,
        field: &str,
        name: &str,
        args: &[Expr],
    ) -> Result<Option<TypedValue>, String> {
        let Some(actor) = self.signature.actor.filter(|_| self.mail_actor().is_some()) else {
            return Ok(None);
        };
        let Some((index, declared)) = self.declarations.actors[actor]
            .fields
            .iter()
            .enumerate()
            .find(|(_, known)| known.name == field)
        else {
            return Ok(None);
        };
        let Some(message) = self.declarations.target_message(declared.ty) else {
            return Ok(None);
        };
        let ty = declared.ty;
        let ("broadcast", [payload]) = (name, args) else {
            return Err(error("E_SEALED: ActorTargets has only broadcast(message)"));
        };
        if self.state_guard.is_some() {
            return Err(error("E_STATE: broadcast inside a critical state loan"));
        }
        if self.in_init {
            return Err(error("E_STATE: init cannot send"));
        }
        if !self.state_effects().0 {
            return Err(error("E_STATE: broadcast requires `using state.read`"));
        }
        self.uses_arrays = true;
        self.uses_text = true;
        let payload = self
            .expression_expected(scope, payload, Some(message))?
            .expect(message, false)
            .map_err(|failure| format!("{failure} (E_TYPE: actor message)"))?;
        // The payload is evaluated once, before the first admission.
        let once = self.hidden_local(message)?;
        let count = self.declarations.enum_cells(ty).map_or(0, <[Ty]>::len);
        let targets = self.mail_state_read(index, ty)?.value;
        let list = self.hidden_local(ty)?;
        let entries = enums::cell_of(ty, count, Value::Local(list), 1);
        let sent = self
            .cli_value(
                Ty::Text,
                CliOp::MailBroadcast(self.site),
                vec![entries, Value::Local(once)],
            )
            .value;
        let report = self.declarations.targets.report;
        Ok(Some(TypedValue::plain(
            Ty::Data(report),
            Value::Block(
                vec![
                    Instruction::Let(once, payload),
                    Instruction::Let(list, targets),
                ],
                Box::new(Value::Product(
                    Declarations::enum_schema(report),
                    vec![Value::Int(0), sent],
                )),
            ),
        )))
    }
    /// `what` is 0 for one status, 1 for count and 2 for admitted_count.
    pub(super) fn report_read(
        &mut self,
        ty: Ty,
        report: Value,
        what: i64,
        at: Value,
    ) -> Result<TypedValue, String> {
        let id = Ty::Data(self.declarations.targets.report);
        let statuses = enums::cell_of(id, 2, report, 1);
        Ok(self.cli_value(ty, CliOp::MailReport, vec![statuses, Value::Int(what), at]))
    }
    fn slot_call(
        &mut self,
        scope: &mut Scope,
        local: &str,
        actor: usize,
        name: &str,
        args: &[Expr],
    ) -> Result<TypedValue, String> {
        match (name, args) {
            ("actor_ref", []) => {
                let binding = &scope[local];
                if binding.moved {
                    return Err(error(format!("use after move: {local}")));
                }
                Ok(TypedValue::plain(
                    Ty::ActorRef(actor),
                    Value::Local(binding.index),
                ))
            }
            ("spawn", args) => {
                let operands = self.mail_init_operands(scope, actor, args)?;
                let slot = self.consume(scope, local)?.value;
                let mut values = vec![slot];
                values.extend(operands);
                Ok(self.cli_value(Ty::Void, CliOp::MailStart(self.site), values))
            }
            _ => Err(error("ActorSlot has actor_ref() and spawn(...)")),
        }
    }
    /// Ends reserved actors that leave scope unspawned. The runtime ignores a
    /// slot that was spawned.
    pub(super) fn drop_slots(&mut self, scope: &Scope, from: usize, code: &mut Vec<Instruction>) {
        let mut slots: Vec<usize> = scope
            .values()
            .filter(|binding| matches!(binding.ty, Ty::Slot(_)) && binding.index >= from)
            .map(|binding| binding.index)
            .collect();
        slots.sort_unstable_by(|a, b| b.cmp(a));
        for slot in slots {
            let drop = self.cli_value(Ty::Void, CliOp::MailSlotDrop, vec![Value::Local(slot)]);
            code.push(Instruction::Eval(drop.value));
        }
    }
    /// Postfix `?`: the code that returns early, then the success value.
    pub(super) fn early_return(
        &mut self,
        scope: &mut Scope,
        operand: &Expr,
    ) -> Result<(Vec<Instruction>, TypedValue), String> {
        if self.in_cleanup {
            return Err(error("E_CLEANUP_CONTROL: a cleanup cannot return"));
        }
        let operand = self.expression(scope, operand)?;
        let failure = |ty| -> Result<Option<Ty>, String> {
            Ok(match ty {
                Ty::Option(_) => None,
                Ty::Result(_) => Some(self.declarations.sum_payload(ty, false)?),
                _ => return Err(error("E_TYPE: postfix ? requires a Result or Option")),
            })
        };
        if operand.access != Access::Own {
            return Err(error("E_TYPE: postfix ? requires an owned value"));
        }
        let result = self.signature.result;
        let error_ty = failure(operand.ty)?;
        if self.state_guard.is_some()
            || !matches!(result, Ty::Option(_) | Ty::Result(_))
            || failure(result)? != error_ty
        {
            return Err(error(
                "E_TYPE: postfix ? requires a callable that returns the same error type",
            ));
        }
        self.require_consumed_try_writes(scope, 0)?;
        let schema = Declarations::sum_schema(operand.ty).expect("sum schema");
        let returned = Declarations::sum_schema(result).expect("sum schema");
        let local = self.bind(
            &mut Scope::new(),
            format!("$try{}", self.locals),
            operand.ty,
            Access::Own,
            BindingFlavor::Read,
            None,
        )?;
        let mut leave = Vec::new();
        let rejected =
            error_ty.map(|_| Box::new(Value::SumUnwrap(schema, 0, Box::new(Value::Local(local)))));
        let value = self.hidden_sum(result, Value::Sum(returned, 0, rejected))?;
        leave.push(value.0);
        self.drop_slots(scope, 0, &mut leave);
        leave.push(Instruction::Return(Some(Value::Local(value.1))));
        let payload = self.declarations.sum_payload(operand.ty, true)?;
        let code = vec![
            Instruction::Let(local, operand.value),
            Instruction::If(
                Value::SumTest(schema, 0, Box::new(Value::Local(local))),
                leave,
                vec![],
            ),
        ];
        let value = Value::SumUnwrap(schema, 1, Box::new(Value::Local(local)));
        if payload == Ty::Text {
            self.uses_text = true;
        }
        Ok((
            code,
            if payload.owner() {
                TypedValue::owned(payload, value)
            } else {
                TypedValue::plain(payload, value)
            },
        ))
    }
    /// `sum.expect(message)`: the success value, or a panic. A panic has no
    /// text of its own yet, so the message goes to stderr first, followed by
    /// `: ` and the error of a Result if that has a text form.
    pub(super) fn expect_success(
        &mut self,
        scope: &mut Scope,
        sum: TypedValue,
        message: &Expr,
    ) -> Result<TypedValue, String> {
        let schema = Declarations::sum_schema(sum.ty).expect("sum schema");
        let local = self.bind(
            &mut Scope::new(),
            format!("$expect{}", self.locals),
            sum.ty,
            sum.access,
            BindingFlavor::Read,
            sum.root,
        )?;
        let message = self.expression(scope, message)?.expect(Ty::Text, false)?;
        let text = self.bind(
            &mut Scope::new(),
            format!("$expect{}", self.locals),
            Ty::Text,
            Access::Copy,
            BindingFlavor::Read,
            None,
        )?;
        self.uses_stdout = true;
        self.uses_text = true;
        let mut line = Value::Local(text);
        if matches!(sum.ty, Ty::Result(_)) {
            let failure = Value::SumUnwrap(schema, 0, Box::new(Value::Local(local)));
            let ty = self.declarations.sum_payload(sum.ty, false)?;
            self.uses_double_text |= ty == Ty::Double;
            let reason = match ty {
                Ty::Text => Some(failure),
                Ty::Int | Ty::Double | Ty::Bool => Some(Value::ToText(ty, Box::new(failure))),
                _ => {
                    let schema = match ty {
                        Ty::Error => Some(ERROR_SCHEMA),
                        Ty::ErrorClass(class) if self.declarations.extends_error(class) => {
                            Some(ERROR_SCHEMA)
                        }
                        Ty::IoError => Some(IO_ERROR_SCHEMA),
                        Ty::DbError => Some(DB_ERROR_SCHEMA),
                        Ty::SendError => Some(SEND_ERROR_SCHEMA),
                        _ => None,
                    };
                    schema.map(|schema| Value::Field((schema - 1) as usize, 1, Box::new(failure)))
                }
            };
            if let Some(reason) = reason {
                let join = |a, b| Value::Binary(Binary::Concat, Box::new(a), Box::new(b));
                line = join(join(line, Value::Text(": ".into())), reason);
            }
        }
        let failed = Value::Product(ERROR_SCHEMA, vec![Value::Int(0), Value::Local(text)]);
        let code = vec![
            Instruction::Let(local, sum.value),
            Instruction::Let(text, message),
            Instruction::If(
                Value::SumTest(schema, 0, Box::new(Value::Local(local))),
                vec![
                    Instruction::Eval(Value::Print(Ty::Text, true, true, Box::new(line))),
                    Instruction::Panic(failed),
                ],
                vec![],
            ),
        ];
        let payload = self.declarations.sum_payload(sum.ty, true)?;
        let value = Value::SumUnwrap(schema, 1, Box::new(Value::Local(local)));
        let value = Value::Block(code, Box::new(value));
        Ok(if !payload.owner() {
            TypedValue::plain(payload, value)
        } else if sum.access == Access::Own {
            TypedValue::owned(payload, value)
        } else {
            let mut result = TypedValue::borrowed(payload, value);
            result.root = sum.root;
            result.place = sum.place;
            result
        })
    }
    /// Moves each `value?`, and each wait inside a larger expression, that the
    /// statement always evaluates into its own step before the statement.
    pub(super) fn early_statement(
        &mut self,
        scope: &mut Scope,
        statement: &Stmt,
        code: &mut Vec<Instruction>,
    ) -> Result<Option<Stmt>, String> {
        if let Some(steps) = self.sort_statement(scope, statement)? {
            return Ok(Some(steps));
        }
        let mut statement = statement.clone();
        let ran = self.try_statement(scope, &mut statement, code)?;
        let (Stmt::Let(_, _, value, _)
        | Stmt::TupleLet(_, value, _)
        | Stmt::Set(_, value)
        | Stmt::InitField(_, value)
        | Stmt::Eval(value)
        | Stmt::Give(value)
        | Stmt::Return(Some(value))
        | Stmt::Panic(value)
        | Stmt::Throw(value)
        | Stmt::Raise(value)
        | Stmt::If(value, _, _)
        | Stmt::EnumMatch(value, _)
        | Stmt::TryWriteMatch(value, _)) = &mut statement
        else {
            return Ok(None);
        };
        self.await_workers(scope, value)?;
        let mut steps = Steps {
            whole: true,
            moved: ran,
            ..Steps::default()
        };
        self.hoist_early(scope, value, code, &mut steps)?;
        Ok(steps.moved.then_some(statement))
    }
    fn hoist_early(
        &mut self,
        scope: &mut Scope,
        expr: &mut Expr,
        code: &mut Vec<Instruction>,
        steps: &mut Steps,
    ) -> Result<(), String> {
        // The statement itself may wait, and so may the operand of its `?`.
        let whole = std::mem::take(&mut steps.whole);
        let passes = matches!(
            expr,
            Expr::Call(..) | Expr::New(..) | Expr::Spawn(..) | Expr::Variant(..)
        );
        let mut children: Vec<&mut Expr> = match expr {
            Expr::Early(operand) => {
                if steps.effects {
                    return Err(error("bind the result of this postfix ? to a local first"));
                }
                steps.whole = true;
                self.hoist_early(scope, operand, code, steps)?;
                (steps.moved, steps.effects) = (true, false);
                let (before, value) = self.early_return(scope, operand)?;
                // The failure leaves the callable here.
                self.require_consumed_try_writes(scope, 0)?;
                code.extend(before);
                if value.ty == Ty::Void {
                    *expr = Expr::Int(0);
                    return Ok(());
                }
                *expr = self.named_step(scope, value, code)?;
                return Ok(());
            }
            // Nothing that was computed before a wait may live only in a
            // register, so a wait comes first, when nothing else did.
            Expr::Prefix(op, operand)
                if matches!(op.as_str(), "await" | FINISH | "readch") && !whole && !steps.held =>
            {
                let first = !steps.effects && !steps.lent;
                self.hoist_early(scope, operand, code, steps)?;
                steps.effects = true;
                if first {
                    let value = self.expression(scope, expr)?;
                    if value.ty != Ty::Void && value.access != Access::Read {
                        *expr = self.named_step(scope, value, code)?;
                        (steps.moved, steps.effects) = (true, false);
                    }
                }
                return Ok(());
            }
            Expr::Member(receiver, _) => {
                steps.effects |=
                    matches!(receiver.as_ref(), Expr::Name(name) if scope.contains_key(name));
                vec![receiver]
            }
            Expr::Call(callee, args) => {
                // A loan cannot cross a wait, so an object whose method is
                // called cannot be lent before an argument waits.
                steps.lent |= matches!(
                    callee.as_ref(),
                    Expr::Member(receiver, _) if matches!(
                        lent_name(scope, receiver),
                        Some(Ty::Class(_) | Ty::Interface(_))
                    )
                ) && args.iter_mut().any(waits);
                let mut children = Vec::new();
                // `builder.build()?` reads its receiver when it is called.
                match callee.as_mut() {
                    Expr::Member(receiver, _) if !matches!(receiver.as_ref(), Expr::Name(_)) => {
                        children.push(receiver.as_mut());
                    }
                    _ => {}
                }
                children.extend(args);
                children
            }
            Expr::Prefix(op, operand)
                if !matches!(
                    op.as_str(),
                    "await" | FINISH | "readch" | "take!" | "copy!" | "!" | "not" | "-"
                ) =>
            {
                // `trap! await f()` has to see the failure of the wait.
                let held = std::mem::replace(&mut steps.held, true);
                self.hoist_early(scope, operand, code, steps)?;
                steps.held = held;
                return Ok(());
            }
            Expr::Prefix(_, operand) | Expr::NamedArg(_, operand) => vec![operand],
            Expr::Index(left, right) => vec![left, right],
            Expr::Binary(op, left, right)
                if !matches!(op.as_str(), "&&" | "and" | "||" | "or" | "|>" | "pipe") =>
            {
                vec![left, right]
            }
            // Only the left side always runs.
            Expr::Binary(op, left, _) if matches!(op.as_str(), "&&" | "and" | "||" | "or") => {
                if waits(left) {
                    self.hoist_early(scope, left, code, steps)?;
                    steps.effects = true;
                }
                return Ok(());
            }
            Expr::Try(_) => {
                steps.effects = true;
                return Ok(());
            }
            // Only the condition always runs.
            Expr::Choose(test, _, _) => vec![test],
            Expr::Match(_, subject, _) => vec![subject],
            Expr::New(_, args) | Expr::Spawn(_, args, _, _) | Expr::List(args) => {
                args.iter_mut().collect()
            }
            Expr::Variant(_, fields) => fields.iter_mut().map(|(_, value)| value).collect(),
            _ => return Ok(()),
        };
        let last_wait = children.iter_mut().rposition(|child| waits(child));
        for (position, child) in children.into_iter().enumerate() {
            self.hoist_early(scope, child, code, steps)?;
            if last_wait.is_none_or(|last| position >= last) || steps.held {
                continue;
            }
            steps.lent |= passes && lent_name(scope, child).is_some();
            if steps.effects && !steps.lent {
                steps.effects = !self.settle(scope, child, code, steps)?;
            }
        }
        steps.effects |= matches!(expr, Expr::New(..) | Expr::Spawn(..) | Expr::Index(..))
            || matches!(expr, Expr::Call(..)) && !wraps(expr)
            || matches!(expr, Expr::Prefix(op, _) if op == "await" || op == FINISH || op == "take!");
        Ok(())
    }
    /// Gives what comes before a wait its own step, so that it still runs first.
    /// A loan cannot be kept across the wait: then the answer is false.
    fn settle(
        &mut self,
        scope: &mut Scope,
        expr: &mut Expr,
        code: &mut Vec<Instruction>,
        steps: &mut Steps,
    ) -> Result<bool, String> {
        if let Expr::NamedArg(_, value) = expr {
            return self.settle(scope, value, code, steps);
        }
        if wraps(expr)
            && let Expr::Call(_, args) = expr
        {
            // `Ok(f())` gets its type from where it is used, `f()` has its own.
            let mut settled = true;
            for value in args {
                settled &= self.settle(scope, value, code, steps)?;
            }
            return Ok(settled);
        }
        let value = self.expression(scope, expr)?;
        if value.ty == Ty::Void || value.ty.owner() && value.access != Access::Own {
            return Ok(false);
        }
        *expr = self.named_step(scope, value, code)?;
        steps.moved = true;
        Ok(true)
    }
    /// Keeps a value in a local of its own, and names it for the statement.
    fn named_step(
        &mut self,
        scope: &mut Scope,
        value: TypedValue,
        code: &mut Vec<Instruction>,
    ) -> Result<Expr, String> {
        let name = format!("$early{}", self.locals);
        let owner = value.ty.owner();
        let index = self.bind(
            scope,
            name.clone(),
            value.ty,
            if owner { Access::Own } else { Access::Copy },
            BindingFlavor::MutableValue,
            None,
        )?;
        code.push(Instruction::Let(index, value.value));
        let name = Expr::Name(name);
        Ok(if owner {
            Expr::Prefix("take!".into(), Box::new(name))
        } else {
            name
        })
    }
    fn hidden_sum(&mut self, ty: Ty, value: Value) -> Result<(Instruction, usize), String> {
        let local = self.bind(
            &mut Scope::new(),
            format!("$leave{}", self.locals),
            ty,
            Access::Own,
            BindingFlavor::Read,
            None,
        )?;
        Ok((Instruction::Let(local, value), local))
    }
}

/// `main` may return `Result<int, E>` or `Result<void, E>`. `Ok(n)` is the
/// exit code; `Err` ends the process like an uncaught panic.
pub(super) fn wrap_result_main(root: &mut RawUnit) {
    let Some(main) = root
        .functions
        .iter_mut()
        .find(|function| function.name == "main" && function.params.is_empty())
    else {
        return;
    };
    if main.result.name.as_slice() != ["Result"] || main.public != Visibility::Public {
        return;
    }
    main.name = "$main".into();
    let void = main
        .result
        .args
        .first()
        .is_some_and(|ty| ty.name.as_slice() == ["void"]);
    let mut wrapper = main.clone();
    wrapper.name = "main".into();
    wrapper.result = TypeSyntax {
        name: vec!["int".into()],
        args: vec![],
        lifetime: None,
    };
    let call = Expr::Call(Box::new(Expr::Name("$main".into())), vec![]);
    let call = if main.suspends {
        Expr::Prefix("await".into(), Box::new(call))
    } else {
        call
    };
    let code = if void {
        Expr::Int(0)
    } else {
        Expr::Name("$code".into())
    };
    let message = TypeSyntax {
        name: vec!["Error".into()],
        args: vec![],
        lifetime: None,
    };
    wrapper.body = vec![
        Stmt::Let("$result".into(), None, call, BindingFlavor::Read),
        Stmt::TryWriteMatch(
            Expr::Name("$result".into()),
            vec![
                (
                    mail::RESULT_OK,
                    Some("$code".into()),
                    vec![Stmt::Return(Some(code))],
                ),
                (
                    mail::RESULT_ERR,
                    Some("_".into()),
                    vec![Stmt::Panic(Expr::New(
                        message,
                        vec![Expr::Text("main returned an error".into())],
                    ))],
                ),
            ],
        ),
    ];
    main.public = Visibility::Private;
    root.functions.push(wrapper);
}
