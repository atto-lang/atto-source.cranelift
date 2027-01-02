//! Locals, references and value flows of one source, for the index.
//!
//! The parser notes where a name is declared, read and set, and which tokens a
//! value is made of. The checker adds the type of each local, which is often not
//! written. What is not known is a gap of the function, never a guess.
//! Positions and relations are those of atto-source.rs.
use super::coverage::Plan;
use super::*;

/// Tokens from the first up to the second.
pub(crate) type Range = (usize, usize);

pub(crate) struct Local {
    pub(crate) function: String,
    pub(crate) name: String,
    /// How many locals of this name the function declares before.
    pub(crate) ordinal: usize,
    /// Parameters and `self` are listed with the signature of the function.
    pub(crate) declared: bool,
    mail: bool,
    /// The statement that declares it, as an index of the sites.
    site: Option<usize>,
    pub(crate) ty: Option<String>,
    /// What the checker says about the type.
    found: Option<Found>,
    module: Option<String>,
    pub(crate) mutable: bool,
    pub(crate) line: usize,
    pub(crate) column: usize,
}

/// The type of a local, as the checker knows it.
#[derive(Clone, PartialEq)]
pub(crate) struct Found {
    ty: String,
    /// A plain name of it is a copy.
    copies: bool,
    /// It is declared in the same file and module as the function.
    here: bool,
}
/// The types of the locals, by statement and name.
pub(super) type LocalTypes = BTreeMap<(u32, String), Option<Found>>;

#[derive(Clone, PartialEq)]
pub(crate) enum Place {
    /// An index of the locals.
    Local(usize),
    /// `Owner.field`, used through `self` or the state of the actor.
    Own(String),
    /// A field of the object in a local.
    Through(usize, String),
    /// What the function returns.
    Result,
}

pub(crate) struct Use {
    pub(crate) function: String,
    pub(crate) place: Place,
    pub(crate) write: bool,
    token: usize,
    pub(crate) line: usize,
    pub(crate) column: usize,
    pub(crate) guard: Option<usize>,
}

/// `to` gets the value of some tokens.
pub(crate) struct Flow {
    pub(crate) function: String,
    pub(crate) to: Place,
    pub(crate) from: Range,
    /// How a value that is only a name is passed on.
    how: How,
    pub(crate) line: usize,
    pub(crate) column: usize,
    pub(crate) guard: Option<usize>,
}
#[derive(Clone, Copy, PartialEq)]
enum How {
    Move,
    Copy,
    Lend,
    /// Part of the value, such as an element.
    Part,
}

#[derive(Clone)]
enum Bound {
    Local(usize),
    /// `s` in `handle_state(critical-read |s| -> ...)`.
    State,
}

#[derive(Default)]
pub(crate) struct Names {
    pub(crate) locals: Vec<Local>,
    pub(crate) uses: Vec<Use>,
    pub(crate) flows: Vec<Flow>,
    /// What a function has that is not listed.
    pub(crate) missing: Vec<(String, &'static str)>,
    /// The declared fields, as `Owner.field`.
    pub(crate) fields: HashSet<String>,
    scope: Vec<(String, Bound)>,
    /// Around the current token, how many state accesses have a `return` of
    /// their own.
    inner: usize,
    /// The value of the last such `return`.
    answer: Option<Range>,
    /// Statements in a state access. Only its `return` goes into the value
    /// around it.
    inside: Vec<Range>,
    /// What is read, in the order of the tokens. Filled by `resolve`.
    read: Vec<usize>,
}

/// What to put back when the parser reads the same tokens again.
pub(super) struct NamesMark([usize; 7]);

impl Names {
    pub(super) fn mark(&self) -> NamesMark {
        NamesMark([
            self.locals.len(),
            self.uses.len(),
            self.flows.len(),
            self.missing.len(),
            self.scope.len(),
            self.inner,
            self.inside.len(),
        ])
    }
    pub(super) fn rewind(&mut self, NamesMark(mark): &NamesMark) {
        self.locals.truncate(mark[0]);
        self.uses.truncate(mark[1]);
        self.flows.truncate(mark[2]);
        self.missing.truncate(mark[3]);
        self.scope.truncate(mark[4]);
        self.inner = mark[5];
        self.inside.truncate(mark[6]);
    }
    pub(super) fn leave(&mut self) {
        self.scope.clear();
    }
    fn bound(&self, name: &str) -> Option<Bound> {
        let mut scope = self.scope.iter().rev();
        scope
            .find(|(known, _)| known == name)
            .map(|(_, to)| to.clone())
    }
    /// The locals that the tokens read, each once and in order.
    pub(crate) fn reads(&self, tokens: Range) -> Vec<usize> {
        let mut found = Vec::new();
        for place in self.read_in(tokens) {
            if let Place::Local(local) = place
                && !found.contains(local)
            {
                found.push(*local);
            }
        }
        found
    }
    /// The fields that the tokens read through `self`.
    pub(crate) fn own_fields(&self, tokens: Range) -> Vec<&str> {
        let mut found = Vec::new();
        for place in self.read_in(tokens) {
            if let Place::Own(field) = place
                && !found.contains(&field.as_str())
            {
                found.push(field);
            }
        }
        found
    }
    fn read_in(&self, (from, to): Range) -> impl Iterator<Item = &Place> {
        let first = (self.read).partition_point(|&one| self.uses[one].token < from);
        let read = self.read[first..].iter().map(|&one| &self.uses[one]);
        let inside = self.inside.iter();
        let inside: Vec<_> = inside
            .filter(|(first, last)| from <= *first && *last <= to)
            .collect();
        read.take_while(move |one| one.token < to)
            .filter(move |one| {
                let within = |range: &&Range| range.0 <= one.token && one.token < range.1;
                !inside.iter().any(within)
            })
            .map(|one| &one.place)
    }
    /// Whether a part of a value takes part in it. A state block in it does not:
    /// only what it returns does.
    pub(crate) fn counts(&self, (from, to): Range, part: Range) -> bool {
        let mut inside = self.inside.iter();
        part.1 <= to
            && !inside.any(|(first, last)| {
                from <= *first && *last <= to && *first <= part.0 && part.1 <= *last
            })
    }
    /// The local that these tokens name and do nothing else with.
    pub(crate) fn only(&self, (from, to): Range) -> Option<usize> {
        match self.read_in((from, to)).next()? {
            Place::Local(local) if to == from + 1 => Some(*local),
            _ => None,
        }
    }
    /// How the value of a flow that is not a call comes from a local.
    pub(crate) fn relation(&self, flow: &Flow) -> &'static str {
        let named = self.only(flow.from);
        let copies = named.and_then(|local| Some(self.locals[local].found.as_ref()?.copies));
        match (copies, flow.how) {
            (None, _) | (_, How::Part) => "DERIVED_FROM",
            (Some(true), _) | (_, How::Copy) => "COPIED_FROM",
            (_, How::Lend) => "BORROWED_FROM",
            (_, How::Move) => "MOVED_FROM",
        }
    }
    /// The key of a field, if the source declares it.
    pub(crate) fn field(&self, place: &Place) -> Option<String> {
        match place {
            Place::Own(field) => Some(field.clone()),
            Place::Through(local, field) => {
                let local = &self.locals[*local];
                let found = local.found.as_ref().filter(|found| found.here)?;
                let field = qualified(&local.module, &found.ty, field);
                self.fields.contains(&field).then_some(field)
            }
            _ => None,
        }
    }
    /// Adds the types that the checker found. Those of parameters are known.
    pub(super) fn resolve(&mut self, found: &LocalTypes) {
        for local in &mut self.locals {
            local.found = local.site.and_then(|site| {
                let key = (u32::try_from(site).ok()?, local.name.clone());
                found.get(&key)?.clone()
            });
            let ty = local.found.as_ref().map(|found| found.ty.clone());
            local.ty = local.ty.take().or(ty);
        }
        self.read = (0..self.uses.len())
            .filter(|&one| !self.uses[one].write)
            .collect();
        self.read.sort_by_key(|&one| self.uses[one].token);
        let untyped = self.locals.iter().filter(|local| local.ty.is_none());
        let untyped = untyped.map(|local| (local.function.clone(), UNTYPED));
        self.missing.extend(untyped);
        let fields = self.uses.iter().filter(|one| {
            matches!(one.place, Place::Through(..)) && self.field(&one.place).is_none()
        });
        let fields: Vec<_> = fields.map(|one| (one.function.clone(), FIELDS)).collect();
        self.missing.extend(fields);
    }
}
const UNTYPED: &str = "locals-of-unnamed-types-not-exported";
const FIELDS: &str = "fields-of-other-objects-not-exported";
const WRITES: &str = "writes-into-objects-not-exported";
const CONSTANTS: &str = "constants-and-function-names-not-exported";
const ARMS: &str = "ternary arms are not guard-indexed";

/// `Owner.field`, named as the functions of the owner are.
fn qualified(module: &Option<String>, owner: &str, field: &str) -> String {
    match module {
        Some(module) => format!("{module}.{owner}.{field}"),
        None => format!("{owner}.{field}"),
    }
}

impl Plan {
    fn noted(&mut self, what: &'static str) {
        let function = self.function.clone();
        self.names.missing.push((function, what));
    }
    fn place_of(&self, token: usize) -> (usize, usize) {
        self.positions.get(token).copied().unwrap_or((0, 0))
    }
    fn innermost(&self) -> Option<usize> {
        self.open.last().map(|&open| self.guards[open].number)
    }
    fn own_field(&self, field: &str) -> Option<String> {
        let (_, owner) = self.owner.as_ref()?;
        Some(qualified(&self.module, owner, field))
    }
    fn used(&mut self, place: Place, write: bool, token: usize, at: usize) {
        let (line, column) = self.place_of(at);
        let guard = self.innermost();
        self.names.uses.push(Use {
            function: self.function.clone(),
            place,
            write,
            token,
            line,
            column,
            guard,
        });
    }
    fn flows(&mut self, to: Place, at: usize, from: Range, how: How) {
        let (line, column) = self.place_of(at);
        let guard = self.innermost();
        self.names.flows.push(Flow {
            function: self.function.clone(),
            to,
            from,
            how,
            line,
            column,
            guard,
        });
    }
    fn declare(&mut self, name: &str, at: usize, mutable: bool) -> usize {
        let here = self.names.locals.iter().rev();
        let here = here.take_while(|one| one.function == self.function);
        let ordinal = here.filter(|one| one.name == name).count();
        let (line, column) = self.place_of(at);
        self.names.locals.push(Local {
            function: self.function.clone(),
            name: name.to_owned(),
            ordinal,
            declared: false,
            mail: false,
            site: self.current,
            ty: None,
            found: None,
            module: self.module.clone(),
            mutable,
            line,
            column,
        });
        let local = self.names.locals.len() - 1;
        self.names
            .scope
            .push((name.to_owned(), Bound::Local(local)));
        local
    }
    /// A function begins: its parameters are `params`, by name and type.
    pub(super) fn enter(
        &mut self,
        receiver: Option<&str>,
        params: &[(String, String)],
        mail: bool,
    ) {
        self.names.leave();
        self.names.inner = 0;
        if self.declarations || !self.files.is_empty() {
            return;
        }
        let owner = self.owner.as_ref().map(|(_, owner)| owner.clone());
        let receiver = receiver.map(|name| (name.to_owned(), owner.unwrap_or_default()));
        for (name, ty) in receiver.iter().chain(params) {
            let local = self.declare(name, 0, false);
            let entry = self.sites.len().checked_sub(1);
            let local = &mut self.names.locals[local];
            (local.declared, local.mail, local.site) = (true, mail, entry);
            local.ty = Some(ty.clone());
        }
    }
}

impl Parser {
    /// The plan, while the statements of a function are read.
    fn naming(&mut self) -> Option<&mut Plan> {
        let plan = self.cover_all();
        plan.filter(|plan| plan.current.is_some())
    }
    /// The parentheses around the whole of some tokens say nothing.
    fn bare(&self, (mut from, mut to): Range) -> Range {
        while self.peek_at(from) == "(" {
            let mut depth = 0usize;
            let close = (from..to).find(|&at| {
                match self.peek_at(at) {
                    "(" => depth += 1,
                    ")" => depth -= 1,
                    _ => {}
                }
                depth == 0
            });
            let comma = self.tuple_at(from, to);
            if close != Some(to - 1) || comma {
                break;
            }
            (from, to) = (from + 1, to - 1);
        }
        (from, to)
    }
    fn tuple_at(&self, from: usize, to: usize) -> bool {
        let mut depth = 0usize;
        (from..to).any(|at| {
            match self.peek_at(at) {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                _ => {}
            }
            depth == 1 && self.peek_at(at) == ","
        })
    }
    /// The value in some tokens, without the operator that hands it on.
    fn handed(&self, tokens: Range, plain: How) -> (Range, How) {
        let (from, to) = self.bare(tokens);
        let (skip, how) = match self.peek_at(from) {
            "take!" => (1, How::Move),
            "copy!" | "copy!!" => (1, How::Copy),
            "borrow!" if self.peek_at(from + 1) == "mut" => (2, How::Lend),
            "borrow!" => (1, How::Lend),
            _ => (0, plain),
        };
        let inner = self.bare((from + skip, to));
        // `take! p.field` is a part of `p`.
        let name = skip == 0 || inner.1 == inner.0 + 1;
        if name {
            (inner, how)
        } else {
            ((from, to), plain)
        }
    }
    /// A class or struct declares a field.
    pub(super) fn names_declares(&mut self, owner: &str, field: &str) {
        if let Some(plan) = self.cover.as_mut() {
            let field = qualified(&plan.module, owner, field);
            plan.names.fields.insert(field);
        }
    }
    /// A name was read as an operand.
    pub(super) fn names_read(&mut self) {
        let token = self.at - 1;
        let (name, next) = (self.peek_at(token).to_owned(), self.peek().to_owned());
        let Some(plan) = self.naming() else {
            return;
        };
        match plan.names.bound(&name) {
            _ if name == "self" && next == "." => {}
            Some(Bound::Local(local)) => plan.used(Place::Local(local), false, token, token),
            Some(Bound::State) => {}
            None if name == "None" || matches!(next.as_str(), "(" | "." | "{" | "<") => {}
            None => plan.noted(CONSTANTS),
        }
    }
    /// `.member` was read after `object`. `dot` is the token of the dot.
    pub(super) fn names_member(&mut self, object: &Expr, member: &str, dot: usize) {
        if self.peek() == "(" {
            return;
        }
        let Some(plan) = self.naming() else {
            return;
        };
        let Expr::Name(name) = object else {
            return plan.noted(FIELDS);
        };
        let place = match plan.names.bound(name) {
            _ if name == "self" => plan.own_field(member).map(Place::Own),
            Some(Bound::State) => plan.own_field(member).map(Place::Own),
            Some(Bound::Local(local)) if !plan.names.locals[local].mail => {
                Some(Place::Through(local, member.to_owned()))
            }
            _ => None,
        };
        if let Some(place) = place {
            plan.used(place, false, dot, dot);
        }
    }
    /// What was read as a field at this dot is the name of a method.
    pub(super) fn names_called(&mut self, dot: usize) {
        if let Some(plan) = self.naming()
            && (plan.names.uses.last())
                .is_some_and(|one| one.token == dot && !matches!(one.place, Place::Local(_)))
        {
            plan.names.uses.pop();
        }
    }
    /// `name = value`, `name++` and the same for a field. `head` starts the
    /// statement, `target` is what is set and `value` ends here.
    pub(super) fn names_set(&mut self, head: usize, target: Range, place: &Expr, step: bool) {
        let end = self.at;
        let value = if step { target } else { (target.1 + 1, end) };
        let (from, how) = self.handed(value, How::Lend);
        let how = if step { How::Part } else { how };
        let Some(plan) = self.naming() else {
            return;
        };
        // Reading the target noted it as read, which only `name++` does.
        let simple = match place {
            Expr::Name(_) => Some(target.0),
            Expr::Member(object, _) if matches!(**object, Expr::Name(_)) => Some(target.1 - 2),
            _ => None,
        };
        let noted = simple.and_then(|token| {
            let same = |one: &Use| one.token == token && !one.write;
            plan.names.uses.iter().rposition(same)
        });
        let Some(noted) = noted else {
            if simple.is_none() {
                plan.noted(WRITES);
            }
            return;
        };
        let place = plan.names.uses[noted].place.clone();
        if !step {
            plan.names.uses.remove(noted);
        }
        plan.used(place.clone(), true, target.0, head);
        plan.flows(place, head, from, how);
    }
    /// `self.field = value;` or, in an access to the state, `s.field = value;`.
    /// With an operator such as `+=` the field is read too.
    pub(super) fn names_field(&mut self, head: usize, field: &str, value: usize, operator: bool) {
        let (from, how) = self.handed((value, self.at), How::Move);
        let Some(plan) = self.naming() else {
            return;
        };
        let Some(field) = plan.own_field(field).map(Place::Own) else {
            return;
        };
        plan.used(field.clone(), true, head, head);
        if operator {
            plan.used(field.clone(), false, head + 1, head + 1);
            return plan.flows(field, head, (head, from.1), How::Part);
        }
        plan.flows(field, head, from, how);
    }
    /// Names that a statement declares, whose value ends here.
    pub(super) fn names_let(
        &mut self,
        head: usize,
        names: &[String],
        value: usize,
        flavor: BindingFlavor,
    ) {
        // `let a <- b` lends an object, where `let a = b` asks for an owner.
        let lends = self.peek_at(value - 1) == "<-";
        let plain = if lends { How::Lend } else { How::Move };
        let (from, how) = self.handed((value, self.at), plain);
        let how = if names.len() > 1 { How::Part } else { how };
        let Some(plan) = self.naming() else {
            return;
        };
        for name in names {
            let local = plan.declare(name, head, flavor.rebinds());
            plan.used(Place::Local(local), true, head, head);
            plan.flows(Place::Local(local), head, from, how);
        }
    }
    /// `for (val x of xs)`: `x` is part of the value from `value` up to here.
    pub(super) fn names_element(&mut self, name: &str, header: usize, value: usize) {
        let at = (header..value).find(|&at| self.peek_at(at) == name);
        let (at, end) = (at.unwrap_or(header), self.at);
        if let Some(plan) = self.naming() {
            let local = plan.declare(name, at, false);
            plan.used(Place::Local(local), true, at, at);
            plan.flows(Place::Local(local), at, (value, end), How::Part);
        }
    }
    /// The names of a match arm that starts at `at`: parts of the subject.
    pub(super) fn names_pattern<'a>(&mut self, at: usize, names: impl Iterator<Item = &'a str>) {
        let Some(plan) = self.naming() else {
            return;
        };
        let guard = plan.open.last().map(|&open| &plan.guards[open]);
        let subject = guard.filter(|guard| guard.form == "match");
        let subject = subject.map(|guard| guard.tokens);
        for name in names.filter(|name| *name != "_") {
            let local = plan.declare(name, at, false);
            if let Some(subject) = subject {
                plan.flows(Place::Local(local), at, subject, How::Part);
            }
        }
    }
    /// The function returns the value from `value` up to here.
    pub(super) fn names_return(&mut self, head: usize, value: usize) {
        let (from, how) = self.handed((value, self.at), How::Move);
        let whole = (value, self.at);
        if let Some(plan) = self.naming() {
            if plan.names.inner == 0 {
                plan.flows(Place::Result, head, from, how);
            } else {
                plan.names.answer = Some(whole);
            }
        }
    }
    /// `|state| ->` of an access to the actor's state.
    pub(super) fn names_state(&mut self, name: &str) {
        if let Some(plan) = self.naming() {
            plan.names.scope.push((name.to_owned(), Bound::State));
            plan.names.inner += 1;
            plan.names.answer = None;
        }
    }
    /// The access ends here. Its statements began at `block`, if it has any.
    pub(super) fn names_state_end(&mut self, scope: usize, block: Option<usize>) {
        self.names_end(scope);
        let end = self.at;
        if let Some(plan) = self.naming() {
            plan.names.inner = plan.names.inner.saturating_sub(1);
            if let Some(start) = block {
                let (from, to) = plan.names.answer.take().unwrap_or((end, end));
                plan.names.inside.extend([(start, from), (to, end)]);
            }
        }
    }
    /// The arms of `test ? a : b` have no guards.
    pub(super) fn names_choice(&mut self) {
        if let Some(plan) = self.naming() {
            plan.noted(ARMS);
        }
    }
    /// A block begins. Its names end with `names_end`.
    pub(super) fn names_begin(&self) -> usize {
        let plan = self.cover.as_ref();
        plan.map_or(0, |plan| plan.names.scope.len())
    }
    pub(super) fn names_end(&mut self, scope: usize) {
        if let Some(plan) = self.cover.as_mut() {
            plan.names.scope.truncate(scope);
        }
    }
}

impl Declarations {
    /// As `note_local`, for a parameter of the function with this body.
    pub(super) fn note_parameter(&self, unit: usize, body: &[Stmt], name: &str, ty: Ty) {
        if let Some(Stmt::Cover(entry)) = body.first() {
            self.note_local(unit, *entry, name, ty);
        }
    }
    /// The checker gave a local of the statement `site`, in `unit`, this type. A statement
    /// that is checked again and differs leaves the type unknown.
    pub(super) fn note_local(&self, unit: usize, site: u32, name: &str, ty: Ty) {
        if name.starts_with('$') {
            return;
        }
        let found = self.index_type(ty).map(|name| Found {
            ty: name,
            copies: !ty.owner() || self.copy_sum(ty),
            here: matches!(ty, Ty::Class(class) if self.classes[class].unit == unit),
        });
        let mut known = self.local_types.borrow_mut();
        let entry = known.entry((site, name.to_owned()));
        let kept = entry.or_insert_with(|| found.clone());
        if *kept != found {
            *kept = None;
        }
    }
    /// A type as the index names it. `None` if it has no written form.
    fn index_type(&self, ty: Ty) -> Option<String> {
        match ty {
            Ty::ActorRef(actor) => Some(format!("ActorRef<{}>", self.actors[actor].name)),
            _ => self.written(ty).map(|ty| coverage::type_name(&ty)),
        }
    }
}
