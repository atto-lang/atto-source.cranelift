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
    /// Where it is declared. Parameters of the function are at 0.
    token: usize,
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

/// A call that reaches no function of the sources: one of the language or of the
/// library that comes with the compiler.
#[derive(Clone, PartialEq)]
pub(crate) struct Builtin {
    pub(crate) name: String,
    /// It changes the object that it is called on.
    pub(crate) writes: bool,
    /// It is no call, but `new` of a class of this file that has no constructor:
    /// the field that each argument goes into. The message of an error is none.
    pub(crate) fields: Option<Vec<Option<String>>>,
}
/// The calls of each statement that are built-ins, by written name and number of
/// arguments. `None` if one of them is not, or is another one.
pub(super) type BuiltinCalls = BTreeMap<(u32, String), Option<Builtin>>;

/// The functions that are used as values, by statement and written name.
pub(super) type FunctionValues = BTreeMap<(u32, String), Option<usize>>;

/// A name that no local has: a constant, a function, a type or a module.
struct Free {
    function: String,
    site: Option<usize>,
    module: Option<String>,
    /// `name` or `owner.name`.
    written: String,
    token: usize,
    line: usize,
    column: usize,
    guard: Option<usize>,
}
/// A function that is not called where it is named, but used as a value.
pub(crate) struct FunctionValue {
    pub(crate) function: String,
    /// An index of the functions of the program.
    pub(crate) target: usize,
    pub(crate) line: usize,
    pub(crate) column: usize,
    pub(crate) guard: Option<usize>,
}

/// `name` or `owner.name`.
pub(super) fn written(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.clone()),
        Expr::Member(owner, name) => match owner.as_ref() {
            Expr::Name(owner) => Some(format!("{owner}.{name}")),
            _ => None,
        },
        _ => None,
    }
}

/// What the checker finds out about one call before the call ends.
#[derive(Default)]
pub(super) struct Calling {
    found: Option<Builtin>,
    /// The local that the receiver belongs to, and its place.
    receiver: (Option<usize>, Option<usize>),
}
impl Calling {
    /// The call gets the right to change `value`.
    pub(super) fn writes(&mut self, value: &TypedValue) {
        let receiver = self.receiver == (value.root, value.place);
        // Only what happens to the receiver is listed, not to an argument.
        self.found = self.found.take().filter(|_| receiver);
        if let Some(found) = &mut self.found {
            found.writes = true;
        }
    }
}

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
    /// The statement that it is in, as an index of the sites.
    site: Option<usize>,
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
    pub(crate) how: How,
    pub(crate) line: usize,
    pub(crate) column: usize,
    pub(crate) guard: Option<usize>,
}
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum How {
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
    /// What is read from an object without a name: the function, the statement
    /// and the member. Only the checker knows if it is a field.
    members: Vec<(String, Option<usize>, String)>,
    free: Vec<Free>,
    /// The constants that the source declares, with their module.
    constants: HashSet<String>,
    pub(crate) values: Vec<FunctionValue>,
    /// The declared fields, as `Owner.field`.
    pub(crate) fields: HashSet<String>,
    scope: Vec<(String, Bound)>,
    /// The state accesses, tasks and lambdas around the current token, each with
    /// the values that its own `return`s give.
    answers: Vec<Vec<Range>>,
    /// Statements in a state access or a task. Only what it returns goes into
    /// the value around it.
    inside: Vec<Range>,
    /// The lambdas. A lambda keeps the locals from outside that it reads, and
    /// nothing else in it is a part of its value.
    lambdas: Vec<Range>,
    /// What is read, in the order of the tokens. Filled by `resolve`.
    read: Vec<usize>,
}

/// What to put back when the parser reads the same tokens again.
pub(super) struct NamesMark([usize; 11]);

impl Names {
    pub(super) fn mark(&self) -> NamesMark {
        NamesMark([
            self.locals.len(),
            self.uses.len(),
            self.flows.len(),
            self.missing.len(),
            self.scope.len(),
            self.answers.len(),
            self.inside.len(),
            self.members.len(),
            self.free.len(),
            self.answers.last().map_or(0, Vec::len),
            self.lambdas.len(),
        ])
    }
    pub(super) fn rewind(&mut self, NamesMark(mark): &NamesMark) {
        self.locals.truncate(mark[0]);
        self.uses.truncate(mark[1]);
        self.flows.truncate(mark[2]);
        self.missing.truncate(mark[3]);
        self.scope.truncate(mark[4]);
        self.answers.truncate(mark[5]);
        if let Some(answers) = self.answers.last_mut() {
            answers.truncate(mark[9]);
        }
        self.inside.truncate(mark[6]);
        self.members.truncate(mark[7]);
        self.free.truncate(mark[8]);
        self.lambdas.truncate(mark[10]);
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
        let parts = |ranges: &[Range]| {
            let inner = |range: &&Range| from <= range.0 && range.1 <= to;
            ranges.iter().filter(inner).copied().collect::<Vec<_>>()
        };
        let (inside, lambdas) = (parts(&self.inside), parts(&self.lambdas));
        read.take_while(move |one| one.token < to)
            .filter(move |one| {
                let within = |range: &Range, token: usize| range.0 <= token && token < range.1;
                let kept = |range: &Range| match one.place {
                    Place::Local(local) => !within(range, self.locals[local].token),
                    _ => false,
                };
                let hidden = |range: &Range| within(range, one.token) && !kept(range);
                !inside.iter().any(|range| within(range, one.token)) && !lambdas.iter().any(hidden)
            })
            .map(|one| &one.place)
    }
    /// Whether a call in a value takes part in it. One in a state block or a
    /// task does not, unless it is returned there, and one in a lambda never does.
    pub(crate) fn counts(&self, (from, to): Range, part: Range) -> bool {
        let mut inside = self.inside.iter().chain(&self.lambdas);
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
    /// The local or field that these tokens name and do nothing else with.
    pub(crate) fn object(&self, tokens: Range) -> Option<&Place> {
        let last = self.read_in(tokens).last()?;
        let length = tokens.1 - tokens.0;
        let whole = match last {
            Place::Local(_) => length == 1,
            Place::Own(_) | Place::Through(..) => length == 3,
            Place::Result => false,
        };
        whole.then_some(last)
    }
    /// How the value of a flow that is not a call comes from a local.
    pub(crate) fn relation(&self, from: Range, how: How) -> &'static str {
        let named = self.only(from);
        let copies = named.and_then(|local| Some(self.locals[local].found.as_ref()?.copies));
        match (copies, how) {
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
                let field = qualified(&local.module, bare_type(&found.ty), field);
                self.fields.contains(&field).then_some(field)
            }
            _ => None,
        }
    }
    /// The fields that `new` of a class in `module` fills, if the source declares
    /// them all.
    pub(crate) fn filled(
        &self,
        module: &Option<String>,
        built: &Builtin,
    ) -> Option<Vec<Option<String>>> {
        let fields = built.fields.as_ref()?.iter().map(|field| {
            let Some(field) = field else {
                return Some(None);
            };
            let field = qualified(module, &built.name, field);
            self.fields.contains(&field).then_some(Some(field))
        });
        fields.collect()
    }
    /// What the names are that no local has.
    fn resolve_free(&mut self, program: &Program) {
        for free in std::mem::take(&mut self.free) {
            let constant = match &free.module {
                Some(module) => format!("{module}.{}", free.written),
                None => free.written.clone(),
            };
            let site = free.site.and_then(|site| u32::try_from(site).ok());
            let value = site.and_then(|site| {
                let values = &program.function_values;
                values.get(&(site, free.written.clone())).copied()
            });
            if self.constants.contains(&constant) {
                self.uses.push(Use {
                    function: free.function,
                    place: Place::Own(constant),
                    write: false,
                    token: free.token,
                    site: free.site,
                    line: free.line,
                    column: free.column,
                    guard: free.guard,
                });
            } else if let Some(Some(target)) = value {
                self.values.push(FunctionValue {
                    function: free.function,
                    target,
                    line: free.line,
                    column: free.column,
                    guard: free.guard,
                });
            } else if value.is_some()
                || !free.written.contains('.')
                || program.other_constants.contains(&free.written)
            {
                self.missing.push((free.function, CONSTANTS));
            }
        }
    }
    /// Adds the types that the checker found. Those of parameters are known.
    pub(super) fn resolve(&mut self, program: &Program) {
        self.resolve_free(program);
        let (found, builtins) = (&program.local_types, &program.builtin_calls);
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
        // The length of a String is a part of the String, and no field.
        let built_in = |site: Option<usize>, member: &str| {
            let site = site.and_then(|site| u32::try_from(site).ok());
            site.is_some_and(|site| {
                let noted = builtins.get(&(site, format!(".{member}")));
                noted.is_some_and(Option::is_some)
            })
        };
        let fields = self.uses.iter().filter(|one| match &one.place {
            Place::Through(_, member) => {
                self.field(&one.place).is_none() && !built_in(one.site, member)
            }
            _ => false,
        });
        let members = (self.members.iter()).filter(|(_, site, member)| !built_in(*site, member));
        let members = members.map(|(function, ..)| function);
        let fields = fields.map(|one| &one.function).chain(members);
        let fields: Vec<_> = fields.map(|one| (one.clone(), FIELDS)).collect();
        self.missing.extend(fields);
    }
}
const UNTYPED: &str = "locals-of-unnamed-types-not-exported";
const FIELDS: &str = "fields-of-other-objects-not-exported";
pub(crate) const WRITES: &str = "writes-into-objects-not-exported";
pub(crate) const CONSTANTS: &str = "constants-and-function-names-not-exported";
const ARMS: &str = "ternary arms are not guard-indexed";
const SELECTED: &str = "select arms are not guard-indexed";
const CAUGHT: &str = "sources-of-caught-errors-not-exported";
const LAMBDAS: &str = "parameters-and-results-of-lambdas-not-exported";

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
            site: self.current,
            line,
            column,
            guard,
        });
    }
    /// A name at `token` that no local has.
    fn free(&mut self, written: String, token: usize, at: usize) {
        let (line, column) = self.place_of(at);
        let guard = self.innermost();
        self.names.free.push(Free {
            function: self.function.clone(),
            site: self.current,
            module: self.module.clone(),
            written,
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
            token: at,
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
        self.names.answers.clear();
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
        plan.filter(|plan| plan.current.is_some() && plan.files.is_empty())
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
    pub(super) fn handed(&self, tokens: Range, plain: How) -> (Range, How) {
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
    /// The source declares a constant.
    pub(super) fn names_constant(&mut self, name: &str) {
        if let Some(plan) = self.cover.as_mut() {
            let name = match &plan.module {
                Some(module) => format!("{module}.{name}"),
                None => name.to_owned(),
            };
            plan.names.constants.insert(name);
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
            None => plan.free(name, token, token),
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
            let (function, site) = (plan.function.clone(), plan.current);
            let member = (function, site, member.to_owned());
            return plan.names.members.push(member);
        };
        let place = match plan.names.bound(name) {
            _ if name == "self" => plan.own_field(member).map(Place::Own),
            Some(Bound::State) => plan.own_field(member).map(Place::Own),
            Some(Bound::Local(local)) if !plan.names.locals[local].mail => {
                Some(Place::Through(local, member.to_owned()))
            }
            None => return plan.free(format!("{name}.{member}"), dot, dot - 1),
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
    /// `name`, which was just read, is what an arm of a `select` got from `source`.
    pub(super) fn names_selected(&mut self, name: &str, source: Range) {
        let at = self.at - 1;
        if let Some(plan) = self.naming() {
            let local = plan.declare(name, at, false);
            plan.flows(Place::Local(local), at, source, How::Part);
            plan.noted(SELECTED);
        }
    }
    /// `writech channel, value`: the channel begins at `start`, the value at
    /// `middle`, and ends here. The value becomes a part of the channel.
    pub(super) fn names_written(&mut self, start: usize, middle: usize) {
        let (channel, _) = self.handed((start, middle - 1), How::Lend);
        let end = self.at;
        let Some(plan) = self.naming() else {
            return;
        };
        let length = channel.1 - channel.0;
        let uses = plan.names.uses.iter().rev();
        let mut uses = uses.filter(|one| channel.0 <= one.token && one.token < channel.1);
        let place = uses.find_map(|one| {
            let whole = match one.place {
                Place::Local(_) => length == 1,
                Place::Own(_) | Place::Through(..) => length == 3,
                Place::Result => false,
            };
            (whole && !one.write).then(|| one.place.clone())
        });
        let Some(place) = place else {
            return plan.noted(WRITES);
        };
        plan.used(place.clone(), true, channel.0, channel.0);
        plan.flows(place, channel.0, (middle, end), How::Part);
    }
    /// `catch (e)`: what was thrown, by this function or by one that it calls.
    pub(super) fn names_caught(&mut self, at: usize, name: &str) {
        if let Some(plan) = self.naming() {
            plan.declare(name, at, false);
            plan.noted(CAUGHT);
        }
    }
    /// `|int x|` of a `defer`. Its value is written after the block.
    pub(super) fn names_captured(&mut self, at: usize, name: &str) -> Option<usize> {
        let plan = self.naming()?;
        let local = plan.declare(name, at, false);
        plan.used(Place::Local(local), true, at, at);
        Some(local)
    }
    /// The arguments that were just read are the values of these locals.
    pub(super) fn names_capture(&mut self, head: usize, locals: &[Option<usize>]) {
        let Some(plan) = self.cover.as_mut() else {
            return;
        };
        let values = std::mem::take(&mut plan.arguments);
        for (local, (value, _)) in locals.iter().zip(values) {
            let (from, how) = self.handed(value, How::Copy);
            if let (Some(local), Some(plan)) = (*local, self.naming()) {
                plan.flows(Place::Local(local), head, from, how);
            }
        }
    }
    /// The function returns the value from `value` up to here.
    pub(super) fn names_return(&mut self, head: usize, value: usize) {
        let (from, how) = self.handed((value, self.at), How::Move);
        let whole = (value, self.at);
        if let Some(plan) = self.naming() {
            match plan.names.answers.last_mut() {
                Some(answers) => answers.push(whole),
                None => plan.flows(Place::Result, head, from, how),
            }
        }
    }
    /// `|state| ->` of an access to the actor's state.
    pub(super) fn names_state(&mut self, name: &str) {
        if let Some(plan) = self.naming() {
            plan.names.scope.push((name.to_owned(), Bound::State));
            plan.names.answers.push(Vec::new());
        }
    }
    /// The access ends here. Its statements began at `block`, if it has any.
    pub(super) fn names_state_end(&mut self, scope: usize, block: Option<usize>) {
        self.names_end(scope);
        let end = self.at;
        if let Some(plan) = self.naming() {
            let answers = plan.names.answers.pop().unwrap_or_default();
            if let Some(mut start) = block {
                for (from, to) in answers {
                    plan.names.inside.push((start, from));
                    start = to;
                }
                plan.names.inside.push((start, end));
            }
        }
    }
    /// The body of a `task<T> { ... }` begins. What it returns is the result of
    /// the task, and not of the function around it.
    pub(super) fn names_task(&mut self) {
        if let Some(plan) = self.naming() {
            plan.names.answers.push(Vec::new());
        }
    }
    /// A lambda begins. Who calls it, and with what, is not listed.
    pub(super) fn names_lambda(&mut self) {
        if let Some(plan) = self.naming() {
            plan.names.answers.push(Vec::new());
            plan.noted(LAMBDAS);
        }
    }
    /// A parameter of the lambda was read from `start` up to here.
    pub(super) fn names_parameter(&mut self, start: usize, name: &str) {
        let at = (start..self.at).find(|&at| self.peek_at(at) == name);
        let at = at.unwrap_or(start);
        if let Some(plan) = self.naming() {
            plan.declare(name, at, false);
        }
    }
    /// The lambda that began at `start` ends here.
    pub(super) fn names_lambda_end(&mut self, scope: usize, start: usize) {
        self.names_end(scope);
        let end = self.at;
        if let Some(plan) = self.naming() {
            plan.names.answers.pop();
            plan.names.lambdas.push((start, end));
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
            here: match ty {
                Ty::Class(class) => self.classes[class].unit == unit,
                Ty::ErrorClass(class) => self.error_unit(class) == unit,
                _ => false,
            },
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
            Ty::ErrorClass(class) => Some(self.error_name(class).to_owned()),
            Ty::Future(at) | Ty::TaskFuture(at) | Ty::CallFuture(at) => {
                let result = self.future_types.borrow()[at];
                Some(format!("Future<{}>", self.index_type(result)?))
            }
            _ => self.written(ty).map(|ty| coverage::type_name(&ty)),
        }
    }
}

impl Checker<'_> {
    /// The call that is being checked is the built-in with this name.
    fn builtin(&mut self, name: impl FnOnce() -> String) {
        if self.site.is_some() {
            self.calling.found = Some(Builtin {
                name: name(),
                writes: false,
                fields: None,
            });
        }
    }
    /// A built-in that is named as it is written, such as `stdio.println`.
    pub(super) fn builtin_as_written(&mut self, callee: &Expr) {
        match callee {
            Expr::Name(name) => self.builtin(|| name.clone()),
            Expr::Member(owner, name) => {
                if let Expr::Name(owner) = owner.as_ref() {
                    self.builtin(|| format!("{owner}.{name}"));
                }
            }
            _ => {}
        }
    }
    /// A function of the library that comes with the compiler. One that changes
    /// an argument is not listed as a built-in, because the change is not known.
    pub(super) fn builtin_function(&mut self, called: &Signature) {
        let library = self.declarations.units[called.unit].library.is_some();
        let changes = called.params.iter().any(|one| one.loan == Loan::BorrowMut);
        if library && !changes {
            let owner = called
                .owner
                .map(|class| &self.declarations.classes[class].name);
            self.builtin(|| match owner {
                Some(owner) => format!("{owner}.{}", called.name),
                None => called.name.clone(),
            });
        }
    }
    /// A method of a built-in type is named after the type: `Array.get`.
    pub(super) fn builtin_method(&mut self, receiver: &TypedValue, name: &str) {
        let of_sources = matches!(
            receiver.ty,
            Ty::Class(_) | Ty::Shared(_) | Ty::Row(_) | Ty::Interface(_) | Ty::ActorRef(_)
        );
        // A send is a call of the actor; waiting for its start or end is not.
        let waits =
            matches!(receiver.ty, Ty::ActorRef(_)) && matches!(name, "get_done" | "get_ready");
        if waits {
            return self.builtin(|| format!("ActorRef.{name}"));
        }
        if of_sources || self.site.is_none() {
            return;
        }
        let Some(ty) = self.declarations.index_type(receiver.ty) else {
            return;
        };
        let ty = match ty.split('<').next() {
            Some("string") => "String",
            Some(ty) if ty.starts_with(|first: char| first.is_ascii_uppercase()) => ty,
            _ => return,
        };
        self.builtin(|| format!("{ty}.{name}"));
        self.calling.receiver = (receiver.root, receiver.place);
    }
    /// The call of `callee` is checked, and this is known about it.
    pub(super) fn note_call(&self, callee: &Expr, arity: usize, calling: Calling) {
        let Some(site) = self.site else {
            return;
        };
        let callee = match callee {
            Expr::Generic(callee, _) => callee,
            callee => callee,
        };
        let name = match callee {
            Expr::Name(name) | Expr::Member(_, name) => name,
            _ => return,
        };
        self.declarations
            .note_called(site, format!("{name}/{arity}"), calling.found);
    }
    /// `.name` is read from a value of this type, or from the state of an actor.
    pub(super) fn note_property(&self, ty: Option<Ty>, name: &str) {
        let Some(site) = self.site else {
            return;
        };
        let built_in = matches!(
            ty,
            Some(
                Ty::Text
                    | Ty::Array(_)
                    | Ty::Channel(_)
                    | Ty::Error
                    | Ty::IoError
                    | Ty::DbError
                    | Ty::SendError
                    | Ty::RequestError
            )
        );
        let found = built_in.then(|| Builtin {
            name: name.to_owned(),
            writes: false,
            fields: None,
        });
        self.declarations
            .note_called(site, format!(".{name}"), found);
    }
    /// `named` is the function `target`, as a value.
    pub(super) fn note_function_value(&self, named: &Expr, target: usize) {
        if let (Some(site), Some(written)) = (self.site, written(named)) {
            let mut known = self.declarations.function_values.borrow_mut();
            let kept = known.entry((site, written)).or_insert(Some(target));
            if *kept != Some(target) {
                *kept = None;
            }
        }
    }
    /// As `note_call`, for a built-in that is not checked as a call.
    pub(super) fn note_builtin(&self, written: &str, name: &str) {
        if let Some(site) = self.site {
            let found = Builtin {
                name: name.to_owned(),
                writes: false,
                fields: None,
            };
            self.declarations
                .note_called(site, written.to_owned(), Some(found));
        }
    }
    /// `new` of a class without a constructor puts its arguments into the fields
    /// that have no value of their own.
    pub(super) fn note_built(&self, written: &TypeSyntax, ty: Ty, fields: Vec<Option<String>>) {
        let Some(site) = self.site else {
            return;
        };
        let written = coverage::type_name(written);
        let class = written.split('<').next().unwrap_or_default();
        let written = format!("{class}.constructor/{}", fields.len());
        let declared = match ty {
            Ty::Class(class) => Some(self.declarations.classes[class].unit),
            Ty::ErrorClass(class) => Some(self.declarations.error_unit(class)),
            _ => None,
        };
        let here = declared == Some(self.signature.unit);
        let name = self.declarations.index_type(ty).filter(|_| here);
        let found = name.map(|name| Builtin {
            name: bare_type(&name).to_owned(),
            writes: false,
            fields: Some(fields),
        });
        self.declarations.note_called(site, written, found);
    }
}

/// A copy of a generic type without its arguments: the declaration.
fn bare_type(name: &str) -> &str {
    name.split('<').next().unwrap_or(name)
}

impl Declarations {
    fn note_called(&self, site: u32, written: String, found: Option<Builtin>) {
        let mut known = self.builtin_calls.borrow_mut();
        let entry = known.entry((site, written));
        let kept = entry.or_insert_with(|| found.clone());
        if *kept != found {
            *kept = None;
        }
    }
}
