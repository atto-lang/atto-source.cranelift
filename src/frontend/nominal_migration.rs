//! `upgrade from (...)` and `downgrade to (...)` blocks of a general actor
//! (atto-spec proposals/actor-upgrade-from-syntax-v1.md, chapter 27 section 3.3).
//!
//! A block builds one version's state from another's. It becomes a hidden hook
//! in which a state read reaches the running version's cells and a state write
//! the cells of the version being built. The hook writes every cell, so the
//! runtime can throw the new cells away and keep the old ones if it fails.
//!
//! An array is carried whole. Writing its cell means: the array in this cell of
//! the running version goes here. One that is not written has no elements.
use super::generics::Node;
use super::*;

/// One block as written.
#[derive(Clone)]
pub(super) struct RawMigration {
    reverse: bool,
    /// Every state field of the other version.
    header: Vec<Parameter>,
    from: String,
    to: String,
    steps: Vec<RawStep>,
}
#[derive(Clone)]
enum RawStep {
    Drop(String),
    Set(String, Expr),
}
impl RawMigration {
    pub(super) fn walk(
        &mut self,
        visit: &mut dyn FnMut(Node<'_>) -> Result<(), String>,
    ) -> Result<(), String> {
        generics::walk_parameters(&mut self.header, visit)?;
        for step in &mut self.steps {
            if let RawStep::Set(_, value) = step {
                generics::walk_expr(value, visit)?;
            }
        }
        Ok(())
    }
    fn title(&self) -> &'static str {
        if self.reverse {
            "downgrade to"
        } else {
            "upgrade from"
        }
    }
}

/// A state field and its first runtime cell.
#[derive(Clone)]
pub(super) struct StateSlot {
    pub(super) name: String,
    pub(super) ty: Ty,
    pub(super) cell: usize,
}
/// The first binder of a block, and the fields read through it so far. Old state
/// cannot change while the block runs, so each field is one immutable local.
pub(super) struct OldState {
    binder: String,
    fields: HashMap<String, OldField>,
}
#[derive(Clone, Copy)]
enum OldField {
    Local(Ty, usize),
    /// An `Option`, by its first cell. The cells of the old version do not
    /// change, so each read makes the value again and it has one owner.
    Cells(Ty, usize),
}
/// What a field without a source starts from: a literal that no start hook
/// replaces, because an upgrade does not run them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum MailDefault {
    Word(i64),
    Text(String),
    /// An array without elements.
    Empty,
}
/// A block matched to its types. `function` is the hidden hook.
pub(super) struct Migration {
    raw: RawMigration,
    header: Vec<StateSlot>,
    function: usize,
}
/// One field as another image can compare it: `name:type`.
pub(crate) struct MailField {
    pub(crate) text: String,
    pub(crate) cells: usize,
    pub(crate) default: Option<MailDefault>,
}
pub(crate) struct MailMigration {
    pub(crate) reverse: bool,
    /// The other version's fields, in the order the hook reads or writes them.
    pub(crate) fields: Vec<MailField>,
    /// Index into `tasks`.
    pub(crate) task: usize,
}

const IMPURE: &str = "E_UPGRADE_MIGRATE_IMPURE: a migration block may only use constants, \
     operators, enum values, Integer arithmetic and the fields it is given, not calls or the new state";

impl Parser {
    pub(super) fn at_migration(&self) -> bool {
        let word = |offset| self.tokens.get(self.at + offset).map_or("", String::as_str);
        matches!(
            (word(0), word(1)),
            ("upgrade", "from") | ("downgrade", "to")
        )
    }
    /// `upgrade from (int total, String name) as |old, s| -> { ... }`
    pub(super) fn migration(&mut self) -> Result<RawMigration, String> {
        let reverse = self.peek() == "downgrade";
        self.at += 2;
        let mut block = RawMigration {
            reverse,
            header: Vec::new(),
            from: String::new(),
            to: String::new(),
            steps: Vec::new(),
        };
        let title = block.title();
        self.need("(")?;
        while !self.eat(")") {
            let (ty, name) = self.typed_name()?;
            if block.header.iter().any(|field| field.name == name) {
                return Err(error(format!("{title}: duplicate field '{name}'")));
            }
            block.header.push(Parameter {
                name,
                ty,
                loan: Loan::Default,
                rebind: false,
                take: false,
            });
            if block.header.len() > MAX_FIELDS {
                return Err(error(format!("{title}: too many fields")));
            }
            if !self.eat(",") && self.peek() != ")" {
                return Err(error(format!("{title}: fields are separated by commas")));
            }
        }
        self.need("as")?;
        self.need("|")?;
        block.from = self.name()?;
        self.need(",")?;
        block.to = self.name()?;
        self.need("|")?;
        self.need("->")?;
        self.need("{")?;
        while !self.eat("}") {
            let step = if self.eat("drop") {
                self.need("!")?;
                if !self.eat(&block.from) {
                    return Err(error(format!(
                        "{title}: drop! takes a field of '{}'",
                        block.from
                    )));
                }
                self.need(".")?;
                RawStep::Drop(self.name()?)
            } else if self.eat(&block.to) {
                self.need(".")?;
                let name = self.name()?;
                self.need("=")?;
                RawStep::Set(name, self.expr(0, 0)?)
            } else {
                return Err(error(format!(
                    "E_UPGRADE_MIGRATE_IMPURE: a migration block may only assign fields of '{}' and drop! fields of '{}'",
                    block.to, block.from
                )));
            };
            self.need(";")?;
            block.steps.push(step);
        }
        Ok(block)
    }
}

/// Fields that a start hook may assign on some path, itself or through the
/// actor's methods, and those that it names at all. The literal of the first is
/// not what a fresh actor ends up with; an array may have elements if it is named.
pub(super) fn start_may_assign(
    hooks: &[&RawFunction],
    members: &[(RawFunction, (bool, bool))],
) -> (HashSet<String>, HashSet<String>) {
    let mut fields = HashSet::new();
    let mut named = HashSet::new();
    let mut called = HashSet::new();
    let mut bodies: Vec<Vec<Stmt>> = hooks.iter().map(|hook| hook.body.clone()).collect();
    while let Some(mut body) = bodies.pop() {
        let mut names = Vec::new();
        generics::walk_body(&mut body, &mut |node| {
            match node {
                Node::Place(Expr::Member(_, name)) => {
                    fields.insert(name.clone());
                    named.insert(name.clone());
                }
                Node::Expr(Expr::Member(_, name)) => {
                    named.insert(name.clone());
                }
                Node::Expr(Expr::Call(callee, _)) => match callee.as_ref() {
                    Expr::Name(name) | Expr::Member(_, name) => names.push(name.clone()),
                    _ => {}
                },
                _ => {}
            }
            Ok(())
        })
        .expect("the visitor does not fail");
        for name in names {
            if called.insert(name.clone()) {
                bodies.extend(
                    members
                        .iter()
                        .filter(|(member, _)| member.name == name)
                        .map(|(member, _)| member.body.clone()),
                );
            }
        }
    }
    (fields, named)
}
/// `new Array<T>()`, `new InvertedArray<T>()` or `[]`.
pub(super) fn no_elements(value: &Expr) -> bool {
    matches!(value, Expr::New(_, parts) | Expr::List(parts) if parts.is_empty())
}
pub(super) fn literal(value: &Expr) -> Option<MailDefault> {
    match value {
        Expr::Int(value) => Some(MailDefault::Word(*value)),
        Expr::Double(bits) => Some(MailDefault::Word(*bits)),
        Expr::Bool(value) => Some(MailDefault::Word(i64::from(*value))),
        Expr::Text(value) => Some(MailDefault::Text(value.clone())),
        Expr::Prefix(op, value) if op == "-" => match value.as_ref() {
            Expr::Int(value) => value.checked_neg().map(MailDefault::Word),
            Expr::Double(bits) => Some(MailDefault::Word(*bits ^ i64::MIN)),
            _ => None,
        },
        _ => None,
    }
}

impl Declarations {
    /// Registers one hidden hook for each block, after the actor's own fields.
    pub(super) fn register_migrations(
        &mut self,
        unit: usize,
        actor: usize,
        own: &[StateSlot],
        blocks: Vec<RawMigration>,
    ) -> Result<Vec<Migration>, String> {
        let same = |left: &[StateSlot], right: &[StateSlot]| {
            left.len() == right.len()
                && left.iter().all(|field| {
                    right
                        .iter()
                        .any(|other| other.name == field.name && other.ty == field.ty)
                })
        };
        let mut migrations: Vec<Migration> = Vec::new();
        for raw in blocks {
            let title = raw.title();
            let (mut header, mut cell) = (Vec::new(), 0);
            for field in &raw.header {
                let ty = self.resolve_type(unit, &field.ty)?;
                let name = field.name.clone();
                header.push(StateSlot { name, ty, cell });
                cell += match self.state_arrays(ty)? {
                    0 => self.state_kinds(ty)?.len(),
                    arrays => arrays,
                };
            }
            if same(&header, own) {
                return Err(error(format!(
                    "{title}: these are the actor's own fields, so there is nothing to migrate"
                )));
            }
            if migrations
                .iter()
                .any(|known| known.raw.reverse == raw.reverse && same(&known.header, &header))
            {
                return Err(error(format!("{title}: two blocks name the same fields")));
            }
            let taken = |name: &String| {
                name == "self"
                    || name == "Integer"
                    || self.enum_names.contains_key(&(unit, name.clone()))
                    || self.units[unit].imports.contains_key(name)
                    || header.iter().chain(own).any(|field| field.name == *name)
            };
            if raw.from == raw.to || taken(&raw.from) || taken(&raw.to) {
                return Err(error(format!(
                    "{title}: the two binders need names of their own"
                )));
            }
            let function = self.functions.len();
            let name = format!("$actor_migrate_{actor}_{}", migrations.len());
            let hook = mail::actor_function(name, false, vec![], mail::void_type(), vec![]);
            self.register_function(unit, None, hook)?;
            self.functions[function].actor = Some(actor);
            migrations.push(Migration {
                raw,
                header,
                function,
            });
        }
        Ok(migrations)
    }
    pub(super) fn mail_migrations(
        &self,
        migrations: &[Migration],
        tasks: &HashMap<usize, usize>,
    ) -> Vec<MailMigration> {
        migrations
            .iter()
            .map(|block| MailMigration {
                reverse: block.raw.reverse,
                fields: block
                    .header
                    .iter()
                    .map(|slot| self.mail_field(slot, None))
                    .collect(),
                task: tasks[&block.function],
            })
            .collect()
    }
    pub(super) fn mail_field(&self, slot: &StateSlot, default: Option<MailDefault>) -> MailField {
        MailField {
            text: format!("{}:{}", slot.name, self.contract_type(slot.ty)),
            cells: match self.state_arrays(slot.ty) {
                Ok(arrays @ 1..) => arrays,
                _ => self.state_cells(slot.ty).map_or(1, |cells| cells.len()),
            },
            default,
        }
    }
}

impl Checker<'_> {
    /// The body of a hidden migration hook, or `None` for any other callable.
    pub(super) fn migration_body(&mut self) -> Result<Option<Vec<Instruction>>, String> {
        let Some((block, own, defaults)) = self.declarations.migration_of(self.signature) else {
            return Ok(None);
        };
        let raw = &block.raw;
        let (source, target) = if raw.reverse {
            (own, block.header.as_slice())
        } else {
            (block.header.as_slice(), own)
        };
        let title = raw.title();
        let failed = |code: &str, text: String| Err(error(format!("{code}: {title}: {text}")));
        let find = |slots: &[StateSlot], name: &str| {
            slots
                .iter()
                .position(|slot| slot.name == name)
                .ok_or_else(|| error(format!("{title}: unknown actor field '{name}'")))
        };
        self.migration_source = Some(OldState {
            binder: raw.from.clone(),
            fields: HashMap::new(),
        });
        let mut scope = Scope::new();
        let mut code = Vec::new();
        let mut written = vec![false; target.len()];
        let mut read = vec![false; source.len()];
        let mut dropped = vec![false; source.len()];
        for step in &raw.steps {
            match step {
                RawStep::Drop(name) => {
                    let at = find(source, name)?;
                    if std::mem::replace(&mut dropped[at], true) {
                        return Err(error(format!(
                            "{title}: field '{name}' is dropped twice, or after take!"
                        )));
                    }
                }
                RawStep::Set(name, value) => {
                    let at = find(target, name)?;
                    if std::mem::replace(&mut written[at], true) {
                        return failed(
                            "E_UPGRADE_STATE_DUPLICATED",
                            format!("field '{name}' is assigned twice"),
                        );
                    }
                    let arrays = self.declarations.state_arrays(target[at].ty)?;
                    if arrays != 0 {
                        let Some((name, taken)) = self.old_array(raw, &target[at], value)? else {
                            continue;
                        };
                        let from = find(source, name)?;
                        if source[from].ty != target[at].ty {
                            return failed(
                                "E_TYPE",
                                format!(
                                    "field '{name}' has another type than '{}'",
                                    target[at].name
                                ),
                            );
                        }
                        if dropped[from] {
                            return failed(
                                "E_UPGRADE_STATE_DUPLICATED",
                                format!("field '{name}' is read after drop! or take!"),
                            );
                        }
                        (read[from], dropped[from]) = (true, taken);
                        carry_arrays(&mut code, &source[from], &target[at], arrays);
                        continue;
                    }
                    for name in self.pure_reads(raw, value)? {
                        let at = find(source, &name)?;
                        if self.declarations.state_arrays(source[at].ty)? != 0 {
                            return Err(error(format!(
                                "E_UPGRADE_MIGRATE_IMPURE: {title}: field '{name}' is an array, and a block can only carry it whole: s.field = take! {}.{name};",
                                raw.from
                            )));
                        }
                        if dropped[at] {
                            return failed(
                                "E_UPGRADE_STATE_DUPLICATED",
                                format!("field '{name}' is read after drop!"),
                            );
                        }
                        if !std::mem::replace(&mut read[at], true) {
                            code.extend(self.read_old(&source[at])?);
                        }
                    }
                    let slot = &target[at];
                    let value = self
                        .expression_expected(&mut scope, value, Some(slot.ty))
                        .map_err(|failure| format!("{failure} in {title}, field '{name}'"))?
                        .expect(slot.ty, false)?;
                    code.push(Instruction::Eval(
                        self.write_cells(slot.cell, slot.ty, value)?,
                    ));
                }
            }
        }
        self.migration_source = None;
        for (at, slot) in target.iter().enumerate() {
            if written[at] {
                continue;
            }
            // A field keeps its value when both its name and its type agree.
            let carried = source
                .iter()
                .position(|other| other.name == slot.name && other.ty == slot.ty)
                .filter(|from| !dropped[*from]);
            if let Some(from) = carried {
                read[from] = true;
                let arrays = self.declarations.state_arrays(slot.ty)?;
                if arrays != 0 {
                    carry_arrays(&mut code, &source[from], slot, arrays);
                    continue;
                }
                let cells = self.declarations.state_cells(slot.ty);
                let cells = cells.map_or(1, |cells| cells.len());
                for cell in 0..cells {
                    let value = Value::Cli(CliOp::MailStateGet(source[from].cell + cell), vec![]);
                    let write = CliOp::MailStateSet(slot.cell + cell);
                    code.push(Instruction::Eval(Value::Cli(write, vec![value])));
                }
                continue;
            }
            let default = if raw.reverse {
                None
            } else {
                defaults[at].as_ref()
            };
            let value = match default {
                Some(MailDefault::Word(value)) => Value::Int(*value),
                Some(MailDefault::Text(value)) => Value::Text(value.clone()),
                Some(MailDefault::Empty) => continue,
                None => {
                    return failed(
                        "E_UPGRADE_FIELD_UNSOURCED",
                        format!("field '{}' is neither assigned nor carried", slot.name),
                    );
                }
            };
            code.push(Instruction::Eval(
                self.write_cells(slot.cell, slot.ty, value)?,
            ));
        }
        // Nothing disappears unless the source says so.
        for (at, slot) in source.iter().enumerate() {
            if !read[at] && !dropped[at] {
                let (name, from) = (&slot.name, &raw.from);
                return failed(
                    "E_UPGRADE_FIELD_UNDISPOSED",
                    format!(
                        "field '{name}' is neither read nor carried; use it or write 'drop! {from}.{name};'"
                    ),
                );
            }
        }
        code.push(Instruction::Return(None));
        self.uses_cli = true;
        self.uses_text = true;
        self.uses_arrays = true;
        Ok(Some(code))
    }

    /// The old array that an array field is given and whether it moves there, or
    /// `None` for a new array without elements.
    fn old_array<'v>(
        &self,
        raw: &RawMigration,
        slot: &StateSlot,
        value: &'v Expr,
    ) -> Result<Option<(&'v str, bool)>, String> {
        let old = |value: &'v Expr| match value {
            Expr::Member(receiver, name) => {
                matches!(receiver.as_ref(), Expr::Name(binder) if *binder == raw.from)
                    .then_some(name.as_str())
            }
            _ => None,
        };
        match value {
            Expr::Prefix(op, place) if matches!(op.as_str(), "take!" | "copy!") => old(place)
                .map(|name| Some((name, op == "take!")))
                .ok_or_else(|| IMPURE.into()),
            Expr::New(ty, _) if no_elements(value) => {
                if self.declarations.resolve_type(self.signature.unit, ty)? != slot.ty {
                    return Err(error(format!(
                        "E_TYPE: {}: field '{}' has another type than its new array",
                        raw.title(),
                        slot.name
                    )));
                }
                Ok(None)
            }
            Expr::List(_) if no_elements(value) => Ok(None),
            _ => Err(match old(value) {
                Some(name) => error(format!(
                    "E_UPGRADE_MIGRATE_IMPURE: {}: field '{name}' is an array: write take! {from}.{name} to move it, or copy! {from}.{name}",
                    raw.title(),
                    from = raw.from
                )),
                None => IMPURE.into(),
            }),
        }
    }

    fn read_old(&mut self, slot: &StateSlot) -> Result<Option<Instruction>, String> {
        let (field, code) = if let Ty::Option(_) | Ty::Class(_) = slot.ty {
            (OldField::Cells(slot.ty, slot.cell), None)
        } else {
            let local = self.hidden_local(slot.ty)?;
            let value = self.read_cells(slot.cell, slot.ty)?.value;
            let code = Instruction::Let(local, value);
            (OldField::Local(slot.ty, local), Some(code))
        };
        if let Some(old) = &mut self.migration_source {
            old.fields.insert(slot.name.clone(), field);
        }
        Ok(code)
    }
    /// `old.field` inside a block.
    pub(super) fn old_state(
        &mut self,
        receiver: &Expr,
        name: &str,
    ) -> Result<Option<TypedValue>, String> {
        let old = self.migration_source.as_ref();
        let old = old.filter(|old| matches!(receiver, Expr::Name(name) if *name == old.binder));
        let Some(field) = old.and_then(|old| old.fields.get(name).copied()) else {
            return Ok(None);
        };
        Ok(Some(match field {
            OldField::Cells(ty, cell) => self.read_cells(cell, ty)?,
            OldField::Local(ty, local) => TypedValue::plain(ty, Value::Local(local)),
        }))
    }

    /// The fields an expression reads. No call can be checked for effects
    /// here, so everything outside a short list of pure forms is refused.
    fn pure_reads(&self, block: &RawMigration, value: &Expr) -> Result<Vec<String>, String> {
        let mut reads = Vec::new();
        let mut work = vec![value];
        while let Some(value) = work.pop() {
            match value {
                Expr::Int(_) | Expr::Bool(_) | Expr::Text(_) => {}
                // Bound by a pattern below, or refused as unbound later.
                Expr::Name(name) if *name != block.from && *name != block.to && name != "self" => {}
                Expr::Member(receiver, name) => {
                    if matches!(receiver.as_ref(), Expr::Name(binder) if *binder == block.from) {
                        reads.push(name.clone());
                    } else if matches!(receiver.as_ref(), Expr::Member(..))
                        && !self.names_enum(receiver)?
                    {
                        // A field of an object in the old state.
                        work.push(receiver);
                    } else if !self.names_enum(receiver)? {
                        return Err(IMPURE.into());
                    }
                }
                Expr::Prefix(op, value)
                    if matches!(op.as_str(), "!" | "not" | "-" | "~" | "copy!" | "copy!!") =>
                {
                    work.push(value);
                }
                Expr::Binary(op, left, right) if !matches!(op.as_str(), "|>" | "pipe") => {
                    work.extend([left.as_ref(), right.as_ref()]);
                }
                Expr::Choose(test, yes, no) => {
                    work.extend([test.as_ref(), yes.as_ref(), no.as_ref()]);
                }
                Expr::Call(callee, arguments) => {
                    if matches!(callee.as_ref(), Expr::Name(name) if name == "Some") {
                        work.extend(arguments);
                        continue;
                    }
                    let Expr::Member(receiver, _) = callee.as_ref() else {
                        return Err(IMPURE.into());
                    };
                    if !self.builtin_integer(receiver) && !self.names_enum(receiver)? {
                        return Err(IMPURE.into());
                    }
                    work.extend(arguments);
                }
                Expr::Variant(callee, fields) => {
                    if !matches!(callee.as_ref(), Expr::Member(owner, _) if self.names_enum(owner)?)
                    {
                        return Err(IMPURE.into());
                    }
                    work.extend(fields.iter().map(|(_, value)| value));
                }
                Expr::Match(_, subject, arms) => {
                    work.push(subject);
                    for (pattern, value) in arms {
                        if pattern
                            .names()
                            .any(|name| *name == block.from || *name == block.to)
                        {
                            return Err(error("a pattern cannot rename a migration binder"));
                        }
                        work.extend(pattern.guard());
                        work.push(value);
                    }
                }
                _ => return Err(IMPURE.into()),
            }
        }
        Ok(reads)
    }
    fn names_enum(&self, owner: &Expr) -> Result<bool, String> {
        // `Poll.Ready` of a generic enum, before its type arguments are known. An
        // open call is never the owner of a member.
        if inference::open_site(owner).is_some() {
            return Ok(true);
        }
        Ok(self.enum_of(&Scope::new(), owner)?.is_some())
    }
}
/// The runtime reads the value as a cell of the running version.
fn carry_arrays(code: &mut Vec<Instruction>, from: &StateSlot, to: &StateSlot, arrays: usize) {
    code.extend((0..arrays).map(|at| {
        let old = i64::try_from(from.cell + at).expect("few state cells");
        Instruction::Eval(Value::Cli(
            CliOp::MailStateSet(to.cell + at),
            vec![Value::Int(old)],
        ))
    }));
}
/// A migration block with its actor's state slots and their literal defaults.
type MigrationOf<'a> = (&'a Migration, &'a [StateSlot], &'a [Option<MailDefault>]);
impl Declarations {
    pub(super) fn migration_of(&self, signature: &Signature) -> Option<MigrationOf<'_>> {
        if !signature.name.starts_with("$actor_migrate_") {
            return None;
        }
        let mail = self.mail(signature.actor?)?;
        mail.migrations
            .iter()
            .find(|block| self.functions[block.function].name == signature.name)
            .map(|block| (block, mail.slots.as_slice(), mail.literals.as_slice()))
    }
}

#[cfg(test)]
#[path = "nominal_migration_test.rs"]
mod tests;
