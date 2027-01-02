//! Which functions and loop rounds may free the arrays they made, and which loop
//! rounds may free their text and objects.
//!
//! An invocation has a bounded table of array slots. A function returns the
//! slots it used when no array made during the call can still be reached
//! afterwards; a loop does the same after each round. The analysis only looks
//! for ways out: a result, a store into something older, or an operation it
//! does not follow. Anything unclear keeps the arrays until the caller returns.
//! A thrown or raised error is no way out: its fields cannot hold an array, and
//! one that leaves a loop also skips the end of the round.
//!
//! Text and objects have a bounded table too, in the region of the invocation.
//! The same analysis finds the rounds after which none of theirs is reachable.
use super::{Binary, Function, Guest, Instruction, Program, Ty};
use crate::nominal_frontend::{CliOp, NioOp, PlainClass, STATE_TEXT_ARRAY};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Kind {
    #[default]
    Arrays,
    /// Text, objects and the other values kept in the region.
    Handles,
}
/// The tables that code adds to.
pub(super) const TEXT: u8 = 1;
pub(super) const RECORDS: u8 = 2;

#[derive(Clone, Default, PartialEq)]
struct Stores {
    /// Into something this analysis cannot name.
    anywhere: bool,
    /// Into the object or array passed as this parameter.
    parameters: BTreeSet<usize>,
    /// Text into a variable from before the round, which can keep it.
    texts: BTreeSet<usize>,
    /// The same for an object of numbers, text and arrays of numbers.
    objects: BTreeSet<usize>,
}
/// What one round of a loop can free.
#[derive(Clone, Default)]
pub(super) struct RoundFrees {
    /// The tables that it empties again, none if it frees nothing.
    pub(super) tables: u8,
    /// The variables whose text stays.
    pub(super) kept: Vec<usize>,
    /// The variables whose object stays.
    pub(super) objects: Vec<KeptObject>,
}
#[derive(Clone, Copy)]
pub(super) struct KeptObject {
    pub(super) local: usize,
    pub(super) class: usize,
    pub(super) plain: PlainClass,
}
/// Each costs code at the end of the round.
const MOST_KEPT: usize = 16;
const MOST_KEPT_OBJECTS: usize = 4;
#[derive(Default)]
pub(super) struct ArrayLifetimes {
    kind: Kind,
    /// Every returned value is an object or array made during the call.
    fresh_result: Vec<bool>,
    stores: Vec<Stores>,
    /// Arrays made during the call are still there after it returns.
    leaves_arrays: Vec<bool>,
    /// The tables of text and objects that a call adds to.
    makes: Vec<u8>,
    /// Some actor has an array of text in its state.
    copies_state_text: bool,
}
enum Node<'a> {
    Code(&'a Instruction),
    Value(&'a Guest),
}

fn walk_code<'a>(code: &'a [Instruction], visit: &mut dyn FnMut(Node<'a>)) {
    for instruction in code {
        visit(Node::Code(instruction));
        match instruction {
            Instruction::Let(_, value)
            | Instruction::Set(_, value)
            | Instruction::Eval(value)
            | Instruction::DropArray(value)
            | Instruction::Panic(value)
            | Instruction::Throw(value)
            | Instruction::Raise(value)
            | Instruction::Return(Some(value)) => walk_value(value, visit),
            Instruction::SetField(_, _, _, receiver, value, _) => {
                walk_value(receiver, visit);
                walk_value(value, visit);
            }
            Instruction::For(init, condition, step, body, _) => {
                walk_code(init, visit);
                walk_value(condition, visit);
                walk_code(step, visit);
                walk_code(body, visit);
            }
            Instruction::ForEach(_, _, _, array, body) => {
                walk_value(array, visit);
                walk_code(body, visit);
            }
            Instruction::Loop(body, _) => walk_code(body, visit),
            Instruction::Try(body, _, catch) => {
                walk_code(body, visit);
                walk_code(catch, visit);
            }
            Instruction::Protect(body, _, _, cleanup, _) => {
                walk_code(body, visit);
                walk_code(cleanup, visit);
            }
            Instruction::If(condition, yes, no) => {
                walk_value(condition, visit);
                walk_code(yes, visit);
                walk_code(no, visit);
            }
            Instruction::Break
            | Instruction::Continue
            | Instruction::Cover(..)
            | Instruction::Return(None) => {}
        }
    }
}
/// Visits each loop with its condition, its step and its body.
fn walk_loops<'a>(
    code: &'a [Instruction],
    visit: &mut dyn FnMut(&'a Instruction, &'a Guest, &'a [Instruction], &'a [Instruction]),
) {
    walk_code(code, &mut |node| {
        let Node::Code(at) = node else { return };
        match at {
            Instruction::For(_, condition, step, body, _) => visit(at, condition, step, body),
            Instruction::ForEach(.., body) | Instruction::Loop(body, _) => {
                visit(at, &Guest::Int(0), &[], body);
            }
            _ => {}
        }
    });
}
fn walk_value<'a>(value: &'a Guest, visit: &mut dyn FnMut(Node<'a>)) {
    visit(Node::Value(value));
    match value {
        Guest::Int(_) | Guest::Text(_) | Guest::Local(_) | Guest::Viewed(_) | Guest::Process(_) => {
        }
        Guest::Unary(_, a)
        | Guest::Field(_, _, a)
        | Guest::TextField(_, _, a)
        | Guest::TextLength(a)
        | Guest::TextCodepoints(a)
        | Guest::TextFromCodepoints(_, a)
        | Guest::ArraySize(a)
        | Guest::ArrayView(a)
        | Guest::SumTest(_, _, a)
        | Guest::SumUnwrap(_, _, a)
        | Guest::InterfaceCast(a)
        | Guest::Print(_, _, _, a)
        | Guest::TrapCall(_, _, a)
        | Guest::TrapFlat(_, a)
        | Guest::ToText(_, a)
        | Guest::ArrayPop(_, a) => walk_value(a, visit),
        Guest::Binary(_, a, b)
        | Guest::StartsWith(a, b)
        | Guest::TextContains(a, b)
        | Guest::TextSplit(a, b)
        | Guest::ProductIndex(_, _, a, b)
        | Guest::ArrayGet(a, b)
        | Guest::ArrayGetCopy(_, a, b)
        | Guest::ArrayAdd(a, b, _)
        | Guest::FlatArrayAdd(_, a, b)
        | Guest::Row(a, b) => {
            walk_value(a, visit);
            walk_value(b, visit);
        }
        Guest::Choose(a, b, c)
        | Guest::Replace(a, b, c)
        | Guest::ArraySet(a, b, c, _)
        | Guest::FlatArraySet(_, a, b, c) => {
            walk_value(a, visit);
            walk_value(b, visit);
            walk_value(c, visit);
        }
        Guest::New(_, _, values)
        | Guest::Call(_, values)
        | Guest::CallOrdered(_, values, _)
        | Guest::ArrayNew(values)
        | Guest::Product(_, values) => {
            for value in values {
                walk_value(value, visit);
            }
        }
        Guest::Sum(_, _, payload) => {
            if let Some(payload) = payload {
                walk_value(payload, visit);
            }
        }
        Guest::InterfaceCall(_, receiver, values) => {
            walk_value(receiver, visit);
            for value in values {
                walk_value(value, visit);
            }
        }
        Guest::Block(code, value) => {
            walk_code(code, visit);
            walk_value(value, visit);
        }
        // For arrays the visitor gives up at these, for handles at most of them.
        Guest::StateGuard(code, value) | Guest::ActorInline(code, value) => {
            walk_code(code, visit);
            walk_value(value, visit);
        }
        Guest::Cli(_, values) | Guest::SuspCall(_, values) => {
            for value in values {
                walk_value(value, visit);
            }
        }
        Guest::Await(_, future) | Guest::TrapAwait(_, future) => walk_value(future, visit),
        Guest::CliStaticSelect(_, _, streams, arms) => {
            for value in streams.iter().chain(arms.iter().map(|(_, arm)| arm)) {
                walk_value(value, visit);
            }
        }
        // Not followed: the visitor sees the operation and gives up there.
        Guest::Http(..)
        | Guest::CliMixedSelect(..)
        | Guest::TaskSpawn(..)
        | Guest::TaskSpawnV2(..)
        | Guest::TaskSpawnV3(..)
        | Guest::ChannelNew(..)
        | Guest::HeldAwait(..)
        | Guest::StreamSink(..)
        | Guest::PipeOpen(..)
        | Guest::HttpServe(..) => {}
    }
}
fn not_followed(kind: Kind, value: &Guest) -> bool {
    if kind == Kind::Handles {
        match value {
            Guest::StateGuard(..)
            | Guest::ActorInline(..)
            | Guest::SuspCall(..)
            | Guest::Await(..)
            | Guest::TrapAwait(..)
            | Guest::CliStaticSelect(..) => return false,
            Guest::Cli(op, _) => return !copies_its_values(*op),
            _ => {}
        }
    }
    matches!(
        value,
        Guest::StateGuard(..)
            | Guest::ActorInline(..)
            | Guest::Http(..)
            | Guest::Cli(..)
            | Guest::CliStaticSelect(..)
            | Guest::CliMixedSelect(..)
            | Guest::TaskSpawn(..)
            | Guest::TaskSpawnV2(..)
            | Guest::TaskSpawnV3(..)
            | Guest::ChannelNew(..)
            | Guest::SuspCall(..)
            | Guest::HeldAwait(..)
            | Guest::TrapAwait(..)
            | Guest::StreamSink(..)
            | Guest::PipeOpen(..)
            | Guest::HttpServe(..)
            | Guest::Await(..)
    )
}

/// Whether a frame can ever have an array: one that its code or a function in
/// `reached` makes, or one in a value that the runtime gives it, which is then the
/// type of a local. What this does not know may have one.
pub(super) fn can_hold_arrays(
    program: &Program,
    reached: &BTreeSet<usize>,
    function: &Function,
) -> bool {
    // A reference to an actor and what a send returns are numbers.
    let number = |ty: &Ty| {
        matches!(
            ty,
            Ty::ActorRef(_) | Ty::MailToken | Ty::SendAck | Ty::SendError
        )
    };
    let free = |ty: &Ty| number(ty) || program.array_free.ty(*ty);
    let reached = reached.iter().map(|index| &program.functions[*index]);
    std::iter::once(function).chain(reached).any(|function| {
        let mut found = function.local_types.len() != function.locals
            || !free(&function.result)
            || !function.local_types.iter().all(free);
        walk_code(&function.body, &mut |node| {
            if let Node::Value(value) = node {
                found |= !makes_no_array(program, value);
            }
        });
        found
    })
}
/// The operation itself makes no array and gets none from the runtime.
fn makes_no_array(program: &Program, value: &Guest) -> bool {
    match value {
        Guest::Await(ty, _) => program.array_free.ty(*ty),
        Guest::Cli(op, _) => matches!(
            op,
            CliOp::Nio(NioOp::Sleep)
                | CliOp::Write(..)
                | CliOp::TaskScopeOpen
                | CliOp::TaskScopeClose
                | CliOp::MailSpawn(..)
                | CliOp::MailSend(..)
                | CliOp::MailRequest(..)
                | CliOp::MailReply(..)
                | CliOp::MailReserve(_)
                | CliOp::MailStart(_)
                | CliOp::MailSlotDrop
                | CliOp::MailRestarted
                | CliOp::MailOutput(_)
                | CliOp::MailStateGet(_)
                | CliOp::MailStateSet(_)
        ),
        Guest::Int(_)
        | Guest::Text(_)
        | Guest::Local(_)
        | Guest::Viewed(_)
        | Guest::Process(_)
        | Guest::Unary(..)
        | Guest::Binary(..)
        | Guest::Choose(..)
        | Guest::New(..)
        | Guest::Field(..)
        | Guest::TextField(..)
        | Guest::Call(..)
        | Guest::CallOrdered(..)
        | Guest::SuspCall(..)
        | Guest::InterfaceCall(..)
        | Guest::InterfaceCast(_)
        | Guest::Replace(..)
        | Guest::TextLength(_)
        | Guest::StartsWith(..)
        | Guest::TextContains(..)
        | Guest::Product(..)
        | Guest::ProductIndex(..)
        | Guest::Sum(..)
        | Guest::SumTest(..)
        | Guest::SumUnwrap(..)
        | Guest::Print(..)
        | Guest::ToText(..)
        | Guest::TrapCall(..)
        | Guest::TrapFlat(..)
        | Guest::StateGuard(..)
        | Guest::ActorInline(..)
        | Guest::Block(..) => true,
        _ => false,
    }
}

/// The runtime keeps no handle that it is given: it copies text and messages.
/// A read is given only its stream, and what it returns is new.
fn copies_its_values(op: CliOp) -> bool {
    matches!(
        op,
        CliOp::Nio(
            NioOp::Sleep | NioOp::ReadText | NioOp::WriteText | NioOp::HttpGet | NioOp::DurableCall
        ) | CliOp::EnvState
            | CliOp::Stdin
            | CliOp::Read(..)
            | CliOp::Select(..)
            | CliOp::StreamNext(..)
            | CliOp::EnvText
            | CliOp::Write(..)
            | CliOp::MailSpawn(..)
            | CliOp::MailSend(..)
            | CliOp::MailRequest(..)
            | CliOp::MailReply(..)
            | CliOp::ActorStop
            | CliOp::ActorAwaitDone
            | CliOp::MailRestarted
            | CliOp::MailOutput(_)
            | CliOp::MailStateGet(_)
            | CliOp::MailStateSet(_)
            | CliOp::MailStateArray(..)
    )
}
/// Values of this type are plain numbers, never a place in the region.
fn scalar(ty: Ty) -> bool {
    matches!(
        ty,
        Ty::Int | Ty::Double | Ty::Bool | Ty::Void | Ty::Enum(_) | Ty::ActorRef(_)
    )
}

/// The longest literal that compiled code compares itself, in bytes.
const LONGEST_COMPARED: usize = 64;
/// The other text and the literal, when `value` compares a text with a short literal.
/// Such a comparison makes no text of the literal.
pub(super) fn compares_literal(value: &Guest) -> Option<(&Guest, &str)> {
    let Guest::Binary(Binary::TextEq | Binary::TextNe, left, right) = value else {
        return None;
    };
    match (&**left, &**right) {
        (text, Guest::Text(literal)) | (Guest::Text(literal), text)
            if literal.len() <= LONGEST_COMPARED =>
        {
            Some((text, literal))
        }
        _ => None,
    }
}

/// The code whose arrays are in question: a whole function, or one loop round.
struct Region<'a> {
    program: &'a Program,
    lifetimes: &'a ArrayLifetimes,
    function: &'a Function,
    whole: bool,
    nodes: Vec<Node<'a>>,
    /// Locals that only ever hold objects or arrays made in this region.
    fresh: BTreeSet<usize>,
    /// Locals declared in this region.
    declared: BTreeSet<usize>,
    /// Every value that a local is bound to here, if all of them are known.
    bound: BTreeMap<usize, Option<Vec<&'a Guest>>>,
}
impl<'a> Region<'a> {
    fn new(
        program: &'a Program,
        lifetimes: &'a ArrayLifetimes,
        function: &'a Function,
        round: Option<(&'a Guest, &'a [Instruction], &'a [Instruction])>,
    ) -> Self {
        let mut nodes = Vec::new();
        let mut keep = |node| nodes.push(node);
        if let Some((condition, step, body)) = round {
            walk_value(condition, &mut keep);
            walk_code(step, &mut keep);
            walk_code(body, &mut keep);
        } else {
            walk_code(&function.body, &mut keep);
        }
        let mut region = Self {
            program,
            lifetimes,
            function,
            whole: round.is_none(),
            nodes,
            fresh: BTreeSet::new(),
            declared: BTreeSet::new(),
            bound: BTreeMap::new(),
        };
        let mut unknown = Vec::new();
        for node in &region.nodes {
            let Node::Code(code) = node else { continue };
            match code {
                Instruction::Let(local, value) | Instruction::Set(local, value) => {
                    if matches!(code, Instruction::Let(..)) {
                        region.declared.insert(*local);
                    }
                    let values = region.bound.entry(*local);
                    if let Some(values) = values.or_insert_with(|| Some(Vec::new())) {
                        values.push(value);
                    }
                }
                Instruction::ForEach(array, counter, element, _, _) => {
                    unknown.extend([*array, *counter, *element]);
                }
                Instruction::Try(_, failure, _) => unknown.push(*failure),
                // How the body ended, and the value it returned or threw.
                Instruction::Protect(_, kind, value, _, _) => unknown.extend([*kind, *value]),
                _ => {}
            }
        }
        for local in unknown {
            region.declared.insert(local);
            region.bound.insert(local, None);
        }
        // Every binding of a local must be fresh. One may be another fresh local.
        loop {
            let fresh = region
                .bound
                .iter()
                .filter(|(local, values)| {
                    region.declared.contains(local)
                        && **local >= function.parameters
                        && values
                            .as_ref()
                            .is_some_and(|all| all.iter().all(|value| region.fresh_value(value)))
                })
                .map(|(local, _)| *local)
                .collect::<BTreeSet<_>>();
            if fresh == region.fresh {
                return region;
            }
            region.fresh = fresh;
        }
    }
    fn fresh_value(&self, value: &Guest) -> bool {
        match value {
            Guest::New(..)
            | Guest::ArrayNew(_)
            | Guest::TextSplit(..)
            | Guest::TextCodepoints(_) => true,
            Guest::Local(local) => self.fresh.contains(local),
            Guest::Call(function, _) | Guest::CallOrdered(function, _, _) => {
                self.lifetimes.fresh_result[*function]
            }
            _ => false,
        }
    }
    fn free_type(&self, ty: Ty) -> bool {
        match self.lifetimes.kind {
            Kind::Arrays => self.program.array_free.ty(ty),
            Kind::Handles => scalar(ty),
        }
    }
    /// The value is no array and leads to none; or for handles, is none.
    fn free(&self, value: &Guest) -> bool {
        if self.lifetimes.kind == Kind::Handles {
            return self.number(value);
        }
        let types = &self.program.array_free;
        match value {
            Guest::Int(_)
            | Guest::Text(_)
            | Guest::Unary(..)
            | Guest::Binary(..)
            | Guest::TextField(..)
            | Guest::Replace(..)
            | Guest::TextLength(_)
            | Guest::TextFromCodepoints(..)
            | Guest::StartsWith(..)
            | Guest::TextContains(..)
            | Guest::ArraySize(_)
            | Guest::SumTest(..)
            | Guest::Print(..)
            | Guest::ToText(..)
            | Guest::Process(_) => true,
            Guest::Local(local) => self
                .function
                .local_types
                .get(*local)
                .is_some_and(|ty| types.ty(*ty)),
            Guest::Call(function, _) | Guest::CallOrdered(function, _, _) => {
                types.ty(self.program.functions[*function].result)
            }
            Guest::New(class, ..) => types.class(*class),
            Guest::Field(class, field, _) => types.field(*class, *field),
            Guest::Choose(_, yes, no) => self.free(yes) && self.free(no),
            Guest::Sum(_, _, payload) => payload.as_ref().is_none_or(|payload| self.free(payload)),
            Guest::Block(_, value) => self.free(value),
            _ => false,
        }
    }
    fn number(&self, value: &Guest) -> bool {
        match value {
            Guest::Int(_)
            | Guest::Unary(..)
            | Guest::TextLength(_)
            | Guest::StartsWith(..)
            | Guest::TextContains(..)
            | Guest::ArraySize(_)
            | Guest::SumTest(..) => true,
            Guest::Binary(operator, ..) => *operator != Binary::Concat,
            Guest::Local(local) => self
                .function
                .local_types
                .get(*local)
                .is_some_and(|ty| scalar(*ty)),
            Guest::Call(function, _)
            | Guest::CallOrdered(function, _, _)
            | Guest::SuspCall(function, _) => scalar(self.program.functions[*function].result),
            Guest::Await(ty, _) => scalar(*ty),
            Guest::Choose(_, yes, no) => self.number(yes) && self.number(no),
            Guest::Block(_, value) => self.number(value),
            _ => false,
        }
    }
    fn store_into(&self, target: &Guest, stores: &mut Stores) {
        self.store_through(target, &mut BTreeSet::new(), stores);
    }
    /// `names` are the locals whose values are already looked at.
    fn store_through(&self, target: &Guest, names: &mut BTreeSet<usize>, stores: &mut Stores) {
        if self.fresh_value(target) {
            return;
        }
        match target {
            Guest::Local(local) if self.whole && *local < self.function.parameters => {
                stores.parameters.insert(*local);
            }
            // An object owns what its fields and elements hold, and what several
            // owners share never changes. So nothing else can reach the target.
            Guest::Field(_, _, owner) | Guest::ArrayGet(owner, _) => {
                self.store_through(owner, names, stores);
            }
            // Another name for what the local is bound to.
            Guest::Local(local) if self.declared.contains(local) => {
                if names.insert(*local) {
                    match self.bound.get(local) {
                        Some(Some(values)) => {
                            for value in values {
                                self.store_through(value, names, stores);
                            }
                        }
                        _ => stores.anywhere = true,
                    }
                }
            }
            _ => stores.anywhere = true,
        }
    }
    fn call(&self, function: usize, arguments: &[(usize, &Guest)], stores: &mut Stores) {
        let called = &self.lifetimes.stores[function];
        stores.anywhere |= called.anywhere;
        for (slot, argument) in arguments {
            if called.parameters.contains(slot) {
                self.store_into(argument, stores);
            }
        }
    }
    /// Where the region may put an array that something older can then reach.
    fn stores(&self) -> Stores {
        let mut stores = Stores::default();
        for node in &self.nodes {
            match node {
                Node::Code(Instruction::SetField(_, _, ty, target, value, _)) => {
                    if !self.free_type(*ty) && !self.free(value) {
                        self.store_into(target, &mut stores);
                    }
                }
                Node::Code(Instruction::Set(local, value)) => {
                    let rebinds_parameter = self.whole && *local < self.function.parameters;
                    let outlives = !self.whole && !self.declared.contains(local);
                    if (rebinds_parameter || outlives) && !self.free(value) {
                        let handles = self.lifetimes.kind == Kind::Handles;
                        match self.function.local_types.get(*local) {
                            Some(Ty::Text) if outlives && handles => {
                                stores.texts.insert(*local);
                            }
                            Some(Ty::Class(class))
                                if outlives && self.program.plain_classes[*class].is_some() =>
                            {
                                stores.objects.insert(*local);
                            }
                            _ => stores.anywhere = true,
                        }
                    }
                }
                Node::Code(_) => {}
                Node::Value(Guest::ArrayAdd(array, value, scalar)) => {
                    if !scalar && !self.free(value) {
                        self.store_into(array, &mut stores);
                    }
                }
                Node::Value(Guest::ArraySet(array, _, value, ty)) => {
                    if !self.free_type(*ty) && !self.free(value) {
                        self.store_into(array, &mut stores);
                    }
                }
                Node::Value(
                    Guest::FlatArrayAdd(_, array, _) | Guest::FlatArraySet(_, array, ..),
                ) if self.lifetimes.kind == Kind::Handles => {
                    self.store_into(array, &mut stores);
                }
                Node::Value(Guest::SuspCall(..)) if self.lifetimes.kind == Kind::Arrays => {
                    stores.anywhere = true;
                }
                Node::Value(
                    Guest::Call(function, arguments) | Guest::SuspCall(function, arguments),
                ) => {
                    let arguments = arguments.iter().enumerate().collect::<Vec<_>>();
                    self.call(*function, &arguments, &mut stores);
                }
                Node::Value(Guest::CallOrdered(function, arguments, slots)) => {
                    let arguments = slots.iter().copied().zip(arguments).collect::<Vec<_>>();
                    self.call(*function, &arguments, &mut stores);
                }
                Node::Value(Guest::InterfaceCall(implementations, receiver, arguments)) => {
                    let arguments = std::iter::once(&**receiver)
                        .chain(arguments)
                        .enumerate()
                        .collect::<Vec<_>>();
                    for (_, function) in implementations.list() {
                        self.call(function, &arguments, &mut stores);
                    }
                }
                Node::Value(value) => stores.anywhere |= not_followed(self.lifetimes.kind, value),
            }
        }
        stores
    }
    fn makes_arrays(&self) -> bool {
        self.nodes.iter().any(|node| match node {
            Node::Code(_) => false,
            Node::Value(Guest::ArrayNew(_) | Guest::TextSplit(..) | Guest::TextCodepoints(_)) => {
                true
            }
            Node::Value(Guest::Call(function, _) | Guest::CallOrdered(function, ..)) => {
                self.lifetimes.leaves_arrays[*function]
            }
            Node::Value(Guest::InterfaceCall(implementations, ..)) => implementations
                .list()
                .iter()
                .any(|(_, function)| self.lifetimes.leaves_arrays[*function]),
            Node::Value(value) => not_followed(Kind::Arrays, value),
        })
    }
    /// A maker that this misses only costs memory until the invocation ends.
    fn makes(&self) -> u8 {
        let called = |function: usize| self.lifetimes.makes[function];
        let count = |test: fn(&Guest) -> bool| {
            let values = self.nodes.iter().filter(|node| match node {
                Node::Value(value) => test(value),
                Node::Code(_) => false,
            });
            values.count()
        };
        let compared = count(|value| compares_literal(value).is_some());
        let literals = count(|value| matches!(value, Guest::Text(_)));
        let made = if literals > compared { TEXT } else { 0 };
        self.nodes.iter().fold(made, |made, node| {
            made | match node {
                Node::Code(_) => 0,
                Node::Value(value) => match value {
                    Guest::ToText(..)
                    | Guest::Replace(..)
                    | Guest::Print(..)
                    | Guest::TextSplit(..)
                    | Guest::Binary(Binary::Concat, ..) => TEXT,
                    Guest::New(..)
                    | Guest::Product(..)
                    | Guest::Sum(..)
                    | Guest::ArrayGetCopy(..)
                    | Guest::ArrayPop(..)
                    | Guest::TrapFlat(..)
                    | Guest::InterfaceCast(_) => RECORDS,
                    // An actor's own array gives each reader a copy of its text.
                    Guest::ArrayGet(..) if self.lifetimes.copies_state_text => TEXT,
                    Guest::TextFromCodepoints(..)
                    | Guest::Cli(..)
                    | Guest::CliStaticSelect(..)
                    | Guest::Await(..)
                    | Guest::TrapCall(..)
                    | Guest::TrapAwait(..) => TEXT | RECORDS,
                    Guest::Call(function, _)
                    | Guest::CallOrdered(function, ..)
                    | Guest::SuspCall(function, _) => called(*function),
                    Guest::InterfaceCall(implementations, ..) => implementations
                        .list()
                        .iter()
                        .fold(0, |made, (_, function)| made | called(*function)),
                    _ => 0,
                },
            }
        })
    }
    fn returns_fresh(&self) -> bool {
        let mut returns = false;
        self.nodes.iter().all(|node| match node {
            Node::Code(Instruction::Return(value)) => {
                returns = true;
                value.as_ref().is_some_and(|value| self.fresh_value(value))
            }
            _ => true,
        }) && returns
    }
}

fn kept_objects(program: &Program, function: &Function, stores: &Stores) -> Vec<KeptObject> {
    let objects = stores.objects.iter().filter_map(|local| {
        let Some(Ty::Class(class)) = function.local_types.get(*local) else {
            return None;
        };
        Some(KeptObject {
            local: *local,
            class: *class,
            plain: program.plain_classes[*class]?,
        })
    });
    objects.collect()
}
fn is_plain_call(function: &Function) -> bool {
    !function.suspends && !function.spawns_tasks && function.actor.is_none()
}
impl ArrayLifetimes {
    pub(super) fn new(program: &Program, kind: Kind) -> Self {
        let functions = &program.functions;
        let count = functions.len();
        let mut lifetimes = Self {
            kind,
            fresh_result: vec![false; count],
            stores: vec![Stores::default(); count],
            leaves_arrays: vec![false; count],
            makes: vec![0; count],
            copies_state_text: program
                .mail_actors
                .iter()
                .any(|actor| actor.state_kinds.contains(&STATE_TEXT_ARRAY)),
        };
        if kind == Kind::Arrays && !program.uses_arrays {
            return lifetimes;
        }
        // Each fact only ever changes in one direction, so every pass below ends.
        while lifetimes.pass(program, |region, lifetimes, index| {
            let known = !lifetimes.fresh_result[index] && region.returns_fresh();
            known.then_some(Change::FreshResult)
        }) {}
        while lifetimes.pass(program, |region, lifetimes, index| {
            let stores = region.stores();
            (stores != lifetimes.stores[index]).then_some(Change::Stores(stores))
        }) {}
        if kind == Kind::Handles {
            while lifetimes.pass(program, |region, lifetimes, index| {
                let makes = region.makes();
                (makes != lifetimes.makes[index]).then_some(Change::Makes(makes))
            }) {}
            return lifetimes;
        }
        while lifetimes.pass(program, |region, lifetimes, index| {
            let leaves = !lifetimes.leaves_arrays[index]
                && region.makes_arrays()
                && !lifetimes.nothing_escapes(program, index);
            leaves.then_some(Change::LeavesArrays)
        }) {}
        lifetimes
    }
    fn pass(
        &mut self,
        program: &Program,
        examine: impl Fn(&Region<'_>, &Self, usize) -> Option<Change>,
    ) -> bool {
        let mut changed = false;
        for (index, function) in program.functions.iter().enumerate() {
            let change = examine(&Region::new(program, self, function, None), self, index);
            changed |= change.is_some();
            match change {
                Some(Change::FreshResult) => self.fresh_result[index] = true,
                Some(Change::Stores(stores)) => self.stores[index] = stores,
                Some(Change::LeavesArrays) => self.leaves_arrays[index] = true,
                Some(Change::Makes(makes)) => self.makes[index] = makes,
                None => {}
            }
        }
        changed
    }
    fn nothing_escapes(&self, program: &Program, index: usize) -> bool {
        let function = &program.functions[index];
        is_plain_call(function)
            && program.array_free.ty(function.result)
            && self.stores[index] == Stores::default()
    }
    /// The function makes arrays, and none can be reached after it returns.
    pub(super) fn call_frees(&self, program: &Program, index: usize) -> bool {
        program.uses_arrays
            && self.nothing_escapes(program, index)
            && Region::new(program, self, &program.functions[index], None).makes_arrays()
    }
    /// The loop makes arrays, and after a round none can be reached except in the
    /// objects of these variables.
    pub(super) fn round_frees(
        &self,
        program: &Program,
        index: usize,
        condition: &Guest,
        step: &[Instruction],
        body: &[Instruction],
    ) -> Option<Vec<KeptObject>> {
        let function = &program.functions[index];
        if !is_plain_call(function) {
            return None;
        }
        self.round_arrays(program, function, condition, step, body)
    }
    fn round_arrays(
        &self,
        program: &Program,
        function: &Function,
        condition: &Guest,
        step: &[Instruction],
        body: &[Instruction],
    ) -> Option<Vec<KeptObject>> {
        if !program.uses_arrays {
            return None;
        }
        let round = Region::new(program, self, function, Some((condition, step, body)));
        let stores = round.stores();
        let kept = kept_objects(program, function, &stores);
        let frees = round.makes_arrays()
            && !stores.anywhere
            && stores.parameters.is_empty()
            && kept.len() <= MOST_KEPT_OBJECTS;
        frees.then_some(kept)
    }
    /// The loops of a frame that can wait whose rounds free the arrays they made,
    /// with the objects that stay. No such round can wait itself: `waits` names the
    /// functions that are part of the frame, and printing can wait as well.
    pub(super) fn waiting_rounds<'a>(
        &self,
        program: &Program,
        function: &'a Function,
        waits: &dyn Fn(usize) -> bool,
    ) -> Vec<(&'a Instruction, Vec<KeptObject>)> {
        if function.actor.is_some() {
            return Vec::new();
        }
        let mut rounds = Vec::new();
        walk_loops(&function.body, &mut |at, condition, step, body| {
            let mut stays = true;
            let mut look = |node: Node<'_>| {
                stays &= match node {
                    Node::Code(_) => true,
                    Node::Value(Guest::Print(..)) => false,
                    Node::Value(Guest::Call(called, _) | Guest::CallOrdered(called, ..)) => {
                        !waits(*called)
                    }
                    Node::Value(Guest::InterfaceCall(targets, ..)) => {
                        !targets.list().iter().any(|(_, called)| waits(*called))
                    }
                    Node::Value(value) => !not_followed(Kind::Arrays, value),
                };
            };
            walk_value(condition, &mut look);
            walk_code(step, &mut look);
            walk_code(body, &mut look);
            if stays && let Some(kept) = self.round_arrays(program, function, condition, step, body)
            {
                rounds.push((at, kept));
            }
        });
        rounds
    }
    /// The tables that some loop of the program empties.
    pub(super) fn tables(&self, program: &Program) -> u8 {
        let tasks = program.tasks.iter().map(|task| &task.function);
        let functions = program.functions.iter().chain(tasks);
        functions
            .flat_map(|function| self.rounds(program, function))
            .fold(0, |tables, (_, frees)| tables | frees.tables)
    }
    /// The loops of a function whose rounds free what they made.
    pub(super) fn rounds<'a>(
        &self,
        program: &Program,
        function: &'a Function,
    ) -> Vec<(&'a Instruction, RoundFrees)> {
        let mut rounds = Vec::new();
        walk_loops(&function.body, &mut |at, condition, step, body| {
            let frees = self.round_handles(program, function, condition, step, body);
            if frees.tables != 0 {
                rounds.push((at, frees));
            }
        });
        rounds
    }
    /// The text and objects that no longer matter after a round of the loop.
    pub(super) fn round_handles(
        &self,
        program: &Program,
        function: &Function,
        condition: &Guest,
        step: &[Instruction],
        body: &[Instruction],
    ) -> RoundFrees {
        let round = Region::new(program, self, function, Some((condition, step, body)));
        let stores = round.stores();
        let objects = kept_objects(program, function, &stores);
        let texts = stores.texts.len()
            + objects
                .iter()
                .map(|object| object.plain.text.count_ones() as usize)
                .sum::<usize>();
        if stores.anywhere
            || !stores.parameters.is_empty()
            || texts > MOST_KEPT
            || objects.len() > MOST_KEPT_OBJECTS
        {
            return RoundFrees::default();
        }
        let mut tables = round.makes();
        if tables == 0 {
            return RoundFrees::default();
        }
        if !objects.is_empty() {
            // Only the mark of this table tells which of them the round made.
            tables |= RECORDS;
        }
        RoundFrees {
            tables,
            kept: stores.texts.into_iter().collect(),
            objects,
        }
    }
}
enum Change {
    FreshResult,
    Stores(Stores),
    LeavesArrays,
    Makes(u8),
}
