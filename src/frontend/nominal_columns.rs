//! Loads each column handle of an `InvertedArray` once.
//!
//! A store never changes its column arrays, so a handle read from a store
//! local stays valid for as long as that local does. This pass reads the
//! handle where the store is bound and passes the handles a callee needs as
//! extra arguments, so a method called for each row loads none. It runs on
//! checked code and changes no result. A function with an operation outside
//! the inventory of `operands` keeps its code and its signature. The hooks of a
//! general actor take part as callers; a handle may stay live across a wait.
//!
//! An operation on one element of a column of scalars, or a read of text, needs no handle but a view:
//! the address where the runtime keeps the elements and the length. It is as
//! stable as the handle, so it is loaded and passed in the same way. The same
//! goes for an ordinary array of scalars in a local that is never assigned.
//!
//! A store or such an array may also be the field of an object. An object gets
//! all its fields when it is made, so a field that is never assigned afterwards
//! is as stable as the local that holds the object, and is treated alike. It
//! costs a little to load, so this is done only where the code is sure to use
//! the field or uses it in a loop.
use super::*;
use std::collections::{BTreeMap, btree_map::Entry};

/// The field of an ordinary array, which is a store with one unnamed column.
const WHOLE: usize = 0;
/// A local that holds a store, or an object with a store in this field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    local: usize,
    field: Option<usize>,
}
impl Place {
    fn local(local: usize) -> Self {
        Self { local, field: None }
    }
    /// This place of the callee or of another name, seen from `source`.
    fn from(self, source: Self) -> Option<Self> {
        match (source.field, self.field) {
            (None, field) => Some(Self { field, ..source }),
            (Some(_), None) => Some(source),
            (Some(_), Some(_)) => None,
        }
    }
}
/// A store, one of its fields, which is a column, and what is read of it.
type Column = (Place, usize, Kind);
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    /// The store in the field of an object. Its column is `WHOLE`.
    Itself,
    Handle,
    View,
}
/// All columns of the stores in one local or in the object it holds.
fn of_local(local: usize) -> std::ops::Range<Column> {
    let first = |local| (Place::local(local), 0, Kind::Itself);
    first(local)..first(local + 1)
}
/// Elements that hold no reference.
fn scalar(ty: Ty) -> bool {
    matches!(ty, Ty::Int | Ty::Double | Ty::Bool | Ty::Enum(_))
}
/// Elements that are read where the runtime keeps them. An array in the state of an actor
/// keeps its text in another form, and any function may be given such an array.
fn in_place(declarations: &Declarations, ty: Ty) -> bool {
    scalar(ty) || ty == Ty::Text && !declarations.text_in_state.get()
}
/// The row class when `class` is a store. What a function value captures also has
/// a class number, which is beyond the declared ones.
fn rows(declarations: &Declarations, class: usize) -> Option<usize> {
    declarations.classes.get(class)?.rows
}
/// The type of the field, when `class` is declared and no store.
fn object_field(declarations: &Declarations, class: usize, field: usize) -> Option<Ty> {
    let class = declarations.classes.get(class)?;
    if class.rows.is_some() {
        return None;
    }
    Some(class.fields.get(field)?.ty)
}
/// The type of a store, or of an array that is read through a view.
fn store_type(declarations: &Declarations, ty: Ty) -> Option<Ty> {
    match ty {
        Ty::Class(class) => rows(declarations, class).map(|_| ty),
        Ty::Array(element) => {
            in_place(declarations, declarations.array_element(element)).then_some(ty)
        }
        _ => None,
    }
}
/// The type at `place`, when that is a store.
fn place_type(declarations: &Declarations, types: &[Ty], place: Place) -> Option<Ty> {
    let ty = match (types[place.local], place.field) {
        (ty, None) => ty,
        (Ty::Class(class), Some(field)) => object_field(declarations, class, field)?,
        _ => return None,
    };
    store_type(declarations, ty)
}
/// The place a value ends in: a local, or a store in a field of one.
fn place(declarations: &Declarations, value: &Value) -> Option<Place> {
    match value {
        Value::Local(local) => Some(Place::local(*local)),
        Value::Field(class, field, object) => {
            store_type(declarations, object_field(declarations, *class, *field)?)?;
            match **object {
                Value::Local(local) => Some(Place {
                    local,
                    field: Some(*field),
                }),
                _ => None,
            }
        }
        Value::Block(_, result) => place(declarations, result),
        _ => None,
    }
}
/// A place that no code runs before.
fn direct(declarations: &Declarations, value: &Value) -> Option<Place> {
    match value {
        Value::Block(..) => None,
        _ => place(declarations, value),
    }
}
/// The store and field when `array` is a column.
fn column(declarations: &Declarations, array: &Value) -> Option<(Place, usize)> {
    match array {
        Value::Field(class, field, store) if rows(declarations, *class).is_some() => {
            Some((direct(declarations, store)?, *field))
        }
        _ => Some((direct(declarations, array)?, WHOLE)),
    }
}
/// The same when a view can serve the elements. `types` are those of the
/// locals.
fn scalar_column(
    declarations: &Declarations,
    types: &[Ty],
    array: &Value,
) -> Option<(Place, usize)> {
    let (store, field) = column(declarations, array)?;
    let holds = match place_type(declarations, types, store)? {
        Ty::Class(class) => {
            let row = rows(declarations, class)?;
            in_place(declarations, declarations.classes[row].fields[field].ty)
        }
        _ => true,
    };
    holds.then_some((store, field))
}
/// The array operand of an operation that a view can serve. A write of text needs the
/// handle, because the runtime checks that the array may keep it.
fn viewable(value: &mut Value) -> Option<&mut Value> {
    match value {
        Value::ArrayGet(array, _) | Value::ArrayGetCopy(_, array, _) | Value::ArraySize(array) => {
            Some(array)
        }
        Value::ArraySet(array, _, _, ty) if *ty != Ty::Text => Some(array),
        _ => None,
    }
}

/// The direct operands of `value`, or `None` outside the inventory.
/// What `nested` returns for the value is code, which the callers visit first.
fn operands(value: &mut Value) -> Option<Vec<&mut Value>> {
    Some(match value {
        Value::Int(_) | Value::Text(_) | Value::Local(_) | Value::Viewed(_) | Value::Process(_) => {
            vec![]
        }
        Value::Unary(_, a)
        | Value::Field(_, _, a)
        | Value::TextField(_, _, a)
        | Value::TextLength(a)
        | Value::TextCodepoints(a)
        | Value::TextFromCodepoints(_, a)
        | Value::ArraySize(a)
        | Value::ArrayView(a)
        | Value::ArrayPop(_, a)
        | Value::SumTest(_, _, a)
        | Value::SumUnwrap(_, _, a)
        | Value::InterfaceCast(a)
        | Value::Print(_, _, _, a)
        | Value::ToText(_, a)
        | Value::Await(_, a)
        | Value::TrapAwait(_, a)
        | Value::TrapCall(_, _, a)
        | Value::TrapFlat(_, a)
        | Value::StateGuard(_, a)
        | Value::ActorInline(_, a)
        | Value::Block(_, a) => vec![a],
        Value::Binary(_, a, b)
        | Value::StartsWith(a, b)
        | Value::ProductIndex(_, _, a, b)
        | Value::ArrayGet(a, b)
        | Value::ArrayGetCopy(_, a, b)
        | Value::ArrayAdd(a, b, _)
        | Value::FlatArrayAdd(_, a, b) => vec![a, b],
        Value::Choose(a, b, c)
        | Value::Replace(a, b, c)
        | Value::ArraySet(a, b, c, _)
        | Value::FlatArraySet(_, a, b, c) => vec![a, b, c],
        Value::New(_, _, all)
        | Value::ArrayNew(all)
        | Value::Product(_, all)
        | Value::Cli(_, all)
        | Value::SuspCall(_, all)
        | Value::Call(_, all)
        | Value::CallOrdered(_, all, _) => all.iter_mut().collect(),
        Value::InterfaceCall(_, receiver, all) => {
            let mut values = vec![receiver.as_mut()];
            values.extend(all);
            values
        }
        Value::Sum(_, _, payload) => payload.iter_mut().map(|a| a.as_mut()).collect(),
        _ => return None,
    })
}
/// The code that runs before the result of `value` is evaluated.
fn nested(value: &mut Value) -> Option<&mut Vec<Instruction>> {
    match value {
        Value::Block(code, _) | Value::StateGuard(code, _) | Value::ActorInline(code, _) => {
            Some(code)
        }
        _ => None,
    }
}
/// Position in `args` of the value for parameter `slot`.
fn argument(slots: Option<&[usize]>, slot: usize) -> usize {
    slots.map_or(slot, |slots| {
        slots
            .iter()
            .position(|known| *known == slot)
            .expect("complete call")
    })
}

/// Whether control may go elsewhere than to the next instruction.
fn leaves(code: &[Instruction], in_loop: bool) -> bool {
    code.iter().any(|instruction| match instruction {
        Instruction::Return(_)
        | Instruction::Panic(_)
        | Instruction::Throw(_)
        | Instruction::Raise(_) => true,
        Instruction::Break | Instruction::Continue => !in_loop,
        Instruction::If(_, yes, no) => leaves(yes, in_loop) || leaves(no, in_loop),
        Instruction::Try(body, _, catch) => leaves(body, in_loop) || leaves(catch, in_loop),
        Instruction::Protect(body, _, _, cleanup, _) => {
            leaves(body, in_loop) || leaves(cleanup, in_loop)
        }
        Instruction::For(_, _, _, body, _)
        | Instruction::ForEach(_, _, _, _, body)
        | Instruction::Loop(body, _) => leaves(body, true),
        _ => false,
    })
}

/// How a place is used. This decides where it pays to load the store of an
/// object; a store in a local is always loaded.
#[derive(Clone, Copy, Default, PartialEq)]
struct Seen {
    /// More than once for each time the local is bound.
    often: bool,
    /// In every call that returns normally.
    surely: bool,
}
impl Seen {
    const LOCAL: Self = Self {
        often: true,
        surely: true,
    };
    /// Adds `other` and says whether that changed anything.
    fn add(&mut self, other: Self) -> bool {
        let old = *self;
        self.often |= other.often;
        self.surely |= other.surely;
        *self != old
    }
}
/// What one function does with stores.
#[derive(Default)]
struct Uses {
    columns: BTreeMap<Column, Seen>,
    /// Callee, its parameter, and the caller's place passed there.
    passed: Vec<(usize, usize, Place, Seen)>,
    /// A local and the place it was bound to: two names for one value.
    names: Vec<(usize, Place, Seen)>,
    bound: HashMap<usize, usize>,
    /// Class and field of each assignment.
    assigned: HashSet<(usize, usize)>,
}
impl Uses {
    fn add(&mut self, column: Column, seen: Seen) -> bool {
        let seen = match column.0.field {
            None => Seen::LOCAL,
            Some(_) => seen,
        };
        match self.columns.entry(column) {
            Entry::Vacant(entry) => {
                entry.insert(seen);
                true
            }
            Entry::Occupied(mut entry) => entry.get_mut().add(seen),
        }
    }
}
struct Collector<'a> {
    declarations: &'a Declarations,
    local_types: &'a [Ty],
    uses: Uses,
    /// Loops around the present code, and around the binding of each local.
    loops: usize,
    bound_in: HashMap<usize, usize>,
    /// The present code may be skipped.
    skipped: bool,
}
impl Collector<'_> {
    fn bind(&mut self, local: usize) {
        *self.uses.bound.entry(local).or_default() += 1;
        self.bound_in.insert(local, self.loops);
    }
    fn seen(&self, place: Place) -> Seen {
        let bound = self.bound_in.get(&place.local).copied().unwrap_or(0);
        Seen {
            often: self.loops > bound,
            surely: !self.skipped,
        }
    }
    fn read(&mut self, place: Place, field: usize, kind: Kind) {
        let mut seen = self.seen(place);
        seen.often |= self.uses.columns.contains_key(&(place, field, kind));
        self.uses.add((place, field, kind), seen);
    }
    fn named(&mut self, local: usize, value: &Value) {
        if let Some(source) = place(self.declarations, value) {
            self.uses.names.push((local, source, self.seen(source)));
        }
    }
    /// Code that may be skipped, or that a loop repeats.
    fn inner(&mut self, loops: usize, skipped: bool, code: &mut [Instruction]) -> Option<()> {
        let before = self.skipped;
        self.skipped |= skipped;
        self.loops += loops;
        let result = self.code(code);
        self.loops -= loops;
        self.skipped = before;
        result
    }
    fn code(&mut self, code: &mut [Instruction]) -> Option<()> {
        for instruction in code {
            match instruction {
                Instruction::Let(local, value) => {
                    self.value(value)?;
                    self.bind(*local);
                    self.named(*local, value);
                }
                Instruction::Set(local, value) => {
                    // A store is never assigned; count it so it is left alone.
                    *self.uses.bound.entry(*local).or_default() += 2;
                    self.value(value)?;
                }
                Instruction::SetField(class, field, _, receiver, value, _) => {
                    self.uses.assigned.insert((*class, *field));
                    self.value(receiver)?;
                    self.value(value)?;
                }
                Instruction::For(init, condition, step, body, _) => {
                    self.code(init)?;
                    self.loops += 1;
                    self.value(condition)?;
                    self.loops -= 1;
                    self.inner(1, false, step)?;
                    self.inner(1, false, body)?;
                }
                Instruction::ForEach(array, counter, element, value, body) => {
                    self.value(value)?;
                    if in_place(self.declarations, self.local_types[*element]) {
                        for local in [*array, *counter, *element] {
                            self.bind(local);
                        }
                        self.read(Place::local(*array), WHOLE, Kind::View);
                        self.named(*array, value);
                    }
                    self.inner(1, false, body)?;
                }
                Instruction::Loop(body, _) => self.inner(1, false, body)?,
                Instruction::Break
                | Instruction::Continue
                | Instruction::Cover(..)
                | Instruction::Return(None) => {}
                Instruction::Panic(value)
                | Instruction::Throw(value)
                | Instruction::Raise(value)
                | Instruction::Eval(value)
                | Instruction::DropArray(value)
                | Instruction::Return(Some(value)) => self.value(value)?,
                Instruction::Try(body, _, catch) => {
                    self.inner(0, false, body)?;
                    self.inner(0, true, catch)?;
                }
                Instruction::Protect(body, _, _, cleanup, _) => {
                    self.inner(0, false, body)?;
                    self.inner(0, false, cleanup)?;
                }
                Instruction::If(condition, yes, no) => {
                    self.value(condition)?;
                    self.inner(0, true, yes)?;
                    self.inner(0, true, no)?;
                }
            }
            self.skipped |= leaves(std::slice::from_ref(instruction), false);
        }
        Some(())
    }
    fn value(&mut self, value: &mut Value) -> Option<()> {
        if let Some(code) = nested(value) {
            self.code(code)?;
        }
        let declarations = self.declarations;
        let viewed = viewable(value)
            .and_then(|array| scalar_column(declarations, self.local_types, array))
            .map(|(store, field)| self.read(store, field, Kind::View))
            .is_some();
        if !viewed && let Some((store, field)) = self.loaded(value) {
            self.read(
                store,
                field.unwrap_or(WHOLE),
                field.map_or(Kind::Itself, |_| Kind::Handle),
            );
            return Some(());
        }
        match value {
            Value::Call(callee, args) => {
                for (slot, arg) in args.iter().enumerate() {
                    self.pass(*callee, slot, arg);
                }
            }
            Value::CallOrdered(callee, args, slots) => {
                for (arg, slot) in args.iter().zip(slots) {
                    self.pass(*callee, *slot, arg);
                }
            }
            _ => {}
        }
        // The choice not taken is not evaluated.
        let choice = matches!(value, Value::Choose(..));
        let before = self.skipped;
        for (at, operand) in operands(value)?.into_iter().enumerate() {
            self.skipped |= choice && at != 0;
            if at != 0 || !viewed {
                self.value(operand)?;
            }
        }
        self.skipped = before;
        Some(())
    }
    /// A store in a field of an object, or the column of a store: what a
    /// `Field` can be replaced with.
    fn loaded(&self, value: &Value) -> Option<(Place, Option<usize>)> {
        loaded(self.declarations, value)
    }
    fn pass(&mut self, callee: usize, slot: usize, arg: &Value) {
        if let Some(source) = place(self.declarations, arg) {
            let seen = self.seen(source);
            self.uses.passed.push((callee, slot, source, seen));
        }
    }
}
fn loaded(declarations: &Declarations, value: &Value) -> Option<(Place, Option<usize>)> {
    let Value::Field(class, field, store) = value else {
        return None;
    };
    if rows(declarations, *class).is_some() {
        Some((direct(declarations, store)?, Some(*field)))
    } else {
        Some((direct(declarations, value)?, None))
    }
}

struct Rewriter<'a> {
    declarations: &'a Declarations,
    /// Extra parameters of each function, in order.
    extra: &'a [Vec<Column>],
    /// The declared parameters of each function.
    formals: &'a [Vec<Ty>],
    parameters: usize,
    shift: usize,
    /// Locals with what was loaded, keyed by the shifted place.
    handles: BTreeMap<Column, usize>,
    local_types: Vec<Ty>,
}
impl Rewriter<'_> {
    fn moved(&self, local: usize) -> usize {
        if local < self.parameters {
            local
        } else {
            local + self.shift
        }
    }
    fn moved_place(&self, place: Place) -> Place {
        Place {
            local: self.moved(place.local),
            ..place
        }
    }
    fn place(&self, value: &Value) -> Option<Place> {
        Some(self.moved_place(place(self.declarations, value)?))
    }
    fn fresh(&mut self, ty: Ty) -> usize {
        self.local_types.push(ty);
        self.local_types.len() - 1
    }
    fn column(&self, column: Column) -> Value {
        match self.handles.get(&column) {
            Some(local) => Value::Local(*local),
            None => self.load_column(column),
        }
    }
    /// Reads `column` from what it is part of, which may be loaded.
    fn load_column(&self, (place, field, kind): Column) -> Value {
        let holder = Value::Local(place.local);
        match (kind, place.field) {
            (Kind::Itself, Some(at)) => {
                let Ty::Class(class) = self.local_types[place.local] else {
                    unreachable!("object with a store");
                };
                Value::Field(class, at, Box::new(holder))
            }
            (Kind::Itself, None) => holder,
            (Kind::Handle, _) => {
                let store = match place.field {
                    Some(_) => self.column((place, WHOLE, Kind::Itself)),
                    None => holder,
                };
                match place_type(self.declarations, &self.local_types, place) {
                    Some(Ty::Class(class)) => Value::Field(class, field, Box::new(store)),
                    _ => store,
                }
            }
            (Kind::View, _) => {
                Value::ArrayView(Box::new(self.column((place, field, Kind::Handle))))
            }
        }
    }
    /// Loads what is used of the value just bound to `local`. When that is
    /// another name for `source`, it is already loaded.
    fn load(&self, local: usize, source: Option<Place>, code: &mut Vec<Instruction>) {
        for (known, handle) in self.handles.range(of_local(local)) {
            let (place, field, kind) = *known;
            let read = match source.and_then(|source| place.from(source)) {
                Some(source) => self.column((source, field, kind)),
                // Sorted so that what this is part of comes first.
                None => self.load_column(*known),
            };
            code.push(Instruction::Let(*handle, read));
        }
    }
    /// `for (const x of xs)` over scalars, as a loop over a view of `xs`. The
    /// loan of the array lasts for the whole loop, so its size cannot change.
    fn element_loop(
        &mut self,
        [array, counter, element]: [usize; 3],
        value: Value,
        source: Option<Place>,
        mut body: Vec<Instruction>,
    ) -> Instruction {
        let view = self.handles[&(Place::local(array), WHOLE, Kind::View)];
        let mut init = vec![Instruction::Let(array, value)];
        self.load(array, source, &mut init);
        let count = self.fresh(Ty::Int);
        let at = || Box::new(Value::Local(counter));
        init.extend([
            Instruction::Let(counter, Value::Int(0)),
            Instruction::Let(count, Value::ArraySize(Box::new(Value::Viewed(view)))),
        ]);
        let read = Value::ArrayGet(Box::new(Value::Viewed(view)), at());
        body.insert(0, Instruction::Let(element, read));
        let next = Value::Binary(Binary::Add, at(), Box::new(Value::Int(1)));
        Instruction::For(
            init,
            Value::Binary(Binary::Lt, at(), Box::new(Value::Local(count))),
            vec![Instruction::Set(counter, next)],
            body,
            LoopScratch::None,
        )
    }
    fn code(&mut self, code: &mut Vec<Instruction>) {
        let mut result = Vec::with_capacity(code.len());
        for mut instruction in std::mem::take(code) {
            let mut bound = None;
            match &mut instruction {
                Instruction::Let(local, value) => {
                    let source = self.place(value);
                    self.value(value);
                    *local = self.moved(*local);
                    bound = Some((*local, source));
                }
                Instruction::Set(local, value) => {
                    self.value(value);
                    *local = self.moved(*local);
                }
                Instruction::SetField(_, _, _, receiver, value, _) => {
                    self.value(receiver);
                    self.value(value);
                }
                Instruction::For(init, condition, step, body, _) => {
                    self.code(init);
                    self.value(condition);
                    self.code(step);
                    self.code(body);
                }
                Instruction::ForEach(array, counter, element, value, body) => {
                    let source = self.place(value);
                    self.value(value);
                    for local in [&mut *array, counter, element] {
                        *local = self.moved(*local);
                    }
                    self.code(body);
                    let locals = [*array, *counter, *element];
                    if self
                        .handles
                        .contains_key(&(Place::local(*array), WHOLE, Kind::View))
                    {
                        let value = std::mem::replace(value, Value::Int(0));
                        let body = std::mem::take(body);
                        instruction = self.element_loop(locals, value, source, body);
                    }
                }
                Instruction::Loop(body, _) => self.code(body),
                Instruction::Cover(_, readable) => {
                    for variable in readable {
                        variable.local = self.moved(variable.local);
                    }
                }
                Instruction::Break | Instruction::Continue | Instruction::Return(None) => {}
                Instruction::Panic(value)
                | Instruction::Throw(value)
                | Instruction::Raise(value)
                | Instruction::Eval(value)
                | Instruction::DropArray(value)
                | Instruction::Return(Some(value)) => self.value(value),
                Instruction::Try(body, failure, catch) => {
                    *failure = self.moved(*failure);
                    self.code(body);
                    self.code(catch);
                }
                Instruction::Protect(body, kind, value, cleanup, _) => {
                    for local in [kind, value] {
                        *local = self.moved(*local);
                    }
                    self.code(body);
                    self.code(cleanup);
                }
                Instruction::If(condition, yes, no) => {
                    self.value(condition);
                    self.code(yes);
                    self.code(no);
                }
            }
            result.push(instruction);
            if let Some((local, source)) = bound {
                self.load(local, source, &mut result);
            }
        }
        *code = result;
    }
    fn value(&mut self, value: &mut Value) {
        if let Some(code) = nested(value) {
            self.code(code);
        }
        // Places are read before their locals move.
        let declarations = self.declarations;
        if let Some((store, field)) = loaded(declarations, value) {
            let (kind, field) = field.map_or((Kind::Itself, WHOLE), |at| (Kind::Handle, at));
            let store = self.moved_place(store);
            let known = |(place, ..): &Column| *place == store;
            if store.field.is_none() || self.handles.keys().any(known) {
                *value = self.column((store, field, kind));
                return;
            }
        }
        let view = viewable(value).and_then(|array| {
            let (store, field) = column(declarations, array)?;
            let view = self
                .handles
                .get(&(self.moved_place(store), field, Kind::View))?;
            *array = Value::Viewed(*view);
            Some(())
        });
        let places: Vec<Option<Place>> = match value {
            Value::Call(_, args) | Value::CallOrdered(_, args, _) => {
                args.iter().map(|arg| self.place(arg)).collect()
            }
            _ => Vec::new(),
        };
        let first = usize::from(view.is_some());
        for operand in operands(value)
            .expect("collected inventory")
            .into_iter()
            .skip(first)
        {
            self.value(operand);
        }
        match value {
            Value::Local(local) => *local = self.moved(*local),
            Value::Call(callee, args) => {
                let handles = self.passed(*callee, args, None, places);
                args.extend(handles);
            }
            Value::CallOrdered(callee, args, slots) => {
                let handles = self.passed(*callee, args, Some(slots), places);
                let declared = slots.len();
                slots.extend(declared..declared + handles.len());
                args.extend(handles);
            }
            _ => {}
        }
    }
    /// What `callee` declares after its own parameters. `places` are those of
    /// the arguments.
    fn passed(
        &mut self,
        callee: usize,
        args: &mut [Value],
        slots: Option<&[usize]>,
        mut places: Vec<Option<Place>>,
    ) -> Vec<Value> {
        let extra = self.extra;
        let mut handles = Vec::with_capacity(extra[callee].len());
        for (wanted, field, kind) in &extra[callee] {
            let at = argument(slots, wanted.local);
            let known = places[at]
                .and_then(|source| wanted.from(source))
                .filter(|known| {
                    // The callee knows the object by its own type.
                    wanted.field.is_none()
                        || self.local_types[known.local] == self.formals[callee][wanted.local]
                });
            // Any other store is bound first, so it is evaluated once.
            let known = known.unwrap_or_else(|| {
                let local = self.fresh(self.formals[callee][wanted.local]);
                let value = std::mem::replace(&mut args[at], Value::Int(0));
                args[at] = Value::Block(
                    vec![Instruction::Let(local, value)],
                    Box::new(Value::Local(local)),
                );
                places[at] = Some(Place::local(local));
                Place {
                    local,
                    field: wanted.field,
                }
            });
            handles.push(self.column((known, *field, *kind)));
        }
        handles
    }
}

/// `hooks` are the tasks that run a general actor. `fixed` lists functions
/// that are entered by other means than a call. Returns whether any code uses a
/// view.
pub(super) fn load_once(
    declarations: &Declarations,
    functions: &mut [Function],
    tasks: &mut [TaskSignature],
    hooks: &HashSet<usize>,
    fixed: impl Iterator<Item = usize>,
) -> bool {
    if declarations
        .classes
        .iter()
        .all(|class| class.rows.is_none())
        && !declarations
            .array_types
            .borrow()
            .iter()
            .any(|ty| in_place(declarations, *ty))
    {
        return false;
    }
    let mut fixed: HashSet<usize> = fixed.collect();
    let called = functions.len();
    let mut functions: Vec<&mut Function> = functions.iter_mut().collect();
    for (index, task) in tasks.iter_mut().enumerate() {
        if hooks.contains(&index) {
            functions.push(&mut task.function);
        } else {
            fixed.extend(purity::called(&task.function));
        }
    }
    // Only the runtime enters a hook.
    fixed.extend(called..functions.len());
    let formals: Vec<Vec<Ty>> = functions
        .iter()
        .map(|function| function.local_types[..function.parameters].to_vec())
        .collect();
    let mut uses: Vec<Option<Uses>> = Vec::with_capacity(functions.len());
    for (index, function) in functions.iter().enumerate() {
        let plain =
            index >= called || !function.suspends && !function.routine && function.actor.is_none();
        let mut collector = Collector {
            declarations,
            local_types: &function.local_types,
            uses: Uses::default(),
            loops: 0,
            bound_in: HashMap::new(),
            skipped: false,
        };
        let known = plain && collector.code(&mut function.body.clone()).is_some();
        if !known {
            fixed.insert(index);
            fixed.extend(purity::called(function));
        }
        fixed.extend(purity::dispatched(function));
        uses.push(known.then_some(collector.uses));
    }
    // Only a field that nothing assigns keeps the store it was made with. When
    // some code is unknown, the declaration has to say so.
    let complete = uses.iter().all(Option::is_some) && hooks.len() == functions.len() - called;
    let assigned: HashSet<(usize, usize)> = uses
        .iter()
        .flatten()
        .flat_map(|uses| uses.assigned.iter().copied())
        .collect();
    let stable = |types: &[Ty], place: Place| match (types[place.local], place.field) {
        (_, None) => true,
        (Ty::Class(class), Some(field)) => {
            !declarations.classes[class].fields[field].mutable
                || complete && !assigned.contains(&(class, field))
        }
        _ => false,
    };
    let valid = |types: &[Ty], place: Place| {
        place_type(declarations, types, place).is_some() && stable(types, place)
    };
    for (uses, function) in uses.iter_mut().zip(&functions) {
        if let Some(uses) = uses {
            uses.columns
                .retain(|(place, ..), _| valid(&function.local_types, *place));
        }
    }
    // What the caller loaded says nothing about a parameter that is assigned.
    let takes = |index: usize, uses: &Uses, (place, ..): &Column, seen: &Seen| {
        seen.surely
            && !fixed.contains(&index)
            && place.local < formals[index].len()
            && !uses.bound.contains_key(&place.local)
    };
    // What a callee reads, its caller must be able to pass.
    let mut changed = true;
    while changed {
        changed = false;
        for index in 0..uses.len() {
            let Some(own) = &uses[index] else { continue };
            let mut found = Vec::new();
            for (callee, slot, source, seen) in &own.passed {
                let Some(called) = &uses[*callee] else {
                    continue;
                };
                for (column, used) in called.columns.range(of_local(*slot)) {
                    if takes(*callee, called, column, used)
                        && let Some(place) = column.0.from(*source)
                    {
                        found.push(((place, column.1, column.2), *seen));
                    }
                }
            }
            // `ps[i]` binds the store again; its columns are those of `ps`.
            for (local, source, seen) in &own.names {
                for (column, _) in own.columns.range(of_local(*local)) {
                    if let Some(place) = column.0.from(*source) {
                        found.push(((place, column.1, column.2), *seen));
                    }
                }
            }
            let own = uses[index].as_mut().expect("known function");
            for (column, seen) in found {
                if valid(&functions[index].local_types, column.0) {
                    changed |= own.add(column, seen);
                }
            }
        }
    }
    let extra: Vec<Vec<Column>> = uses
        .iter()
        .enumerate()
        .map(|(index, uses)| {
            let uses = uses.iter().flat_map(|uses| {
                let columns = uses.columns.iter();
                columns.filter(move |(column, seen)| takes(index, uses, column, seen))
            });
            uses.map(|(column, _)| *column).collect()
        })
        .collect();
    for (index, function) in functions.iter_mut().enumerate() {
        let Some(uses) = &uses[index] else { continue };
        let parameters = function.parameters;
        let shift = extra[index].len();
        let loaded_type = |types: &[Ty], (place, field, kind): Column| {
            let store = place_type(declarations, types, place).expect("store");
            match (store, kind) {
                (_, Kind::View) => Ty::Int,
                (Ty::Class(class), Kind::Handle) => declarations.classes[class].fields[field].ty,
                _ => store,
            }
        };
        let mut local_types = function.local_types.clone();
        let passed: Vec<Ty> = extra[index]
            .iter()
            .map(|column| loaded_type(&function.local_types, *column))
            .collect();
        local_types.splice(parameters..parameters, passed);
        let mut rewriter = Rewriter {
            declarations,
            extra: &extra,
            formals: &formals,
            parameters,
            shift,
            handles: BTreeMap::new(),
            local_types,
        };
        for (at, column) in extra[index].iter().enumerate() {
            rewriter.handles.insert(*column, parameters + at);
        }
        let mut entered = Vec::new();
        for (column, seen) in &uses.columns {
            let (place, field, kind) = *column;
            let parameter = place.local < parameters;
            let once = uses.bound.get(&place.local).copied() == (!parameter).then_some(1);
            if !seen.often || !once || rewriter.handles.contains_key(column) {
                continue;
            }
            let moved = (rewriter.moved_place(place), field, kind);
            let fresh = rewriter.fresh(loaded_type(&function.local_types, *column));
            rewriter.handles.insert(moved, fresh);
            if parameter {
                entered.push((moved, fresh));
            }
        }
        let mut body = std::mem::take(&mut function.body);
        rewriter.code(&mut body);
        // Sorted like the columns, so what one is part of comes first.
        let mut code: Vec<Instruction> = entered
            .into_iter()
            .map(|(column, local)| Instruction::Let(local, rewriter.load_column(column)))
            .collect();
        code.append(&mut body);
        function.body = code;
        function.parameters += shift;
        function.locals = rewriter.local_types.len();
        function.local_types = rewriter.local_types;
    }
    uses.iter()
        .flatten()
        .any(|uses| uses.columns.keys().any(|(_, _, kind)| *kind == Kind::View))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Field reads inside loops. The program below has no ordinary objects,
    /// so each one loads a column handle again, as `ArrayView` does for a view.
    fn loads(code: &mut [Instruction], inside: bool) -> usize {
        let mut count = 0;
        for instruction in code {
            count += match instruction {
                Instruction::For(init, condition, step, body, _) => {
                    loads(init, inside)
                        + value(condition, true)
                        + loads(step, true)
                        + loads(body, true)
                }
                Instruction::If(condition, yes, no) => {
                    value(condition, inside) + loads(yes, inside) + loads(no, inside)
                }
                Instruction::Let(_, read)
                | Instruction::Set(_, read)
                | Instruction::Eval(read)
                | Instruction::DropArray(read)
                | Instruction::Return(Some(read)) => value(read, inside),
                _ => 0,
            };
        }
        count
    }
    fn value(read: &mut Value, inside: bool) -> usize {
        let mut count =
            usize::from(inside && matches!(read, Value::Field(..) | Value::ArrayView(_)));
        if let Some(code) = nested(read) {
            count += loads(code, inside);
        }
        let operands = operands(read).expect("known operation");
        count
            + operands
                .into_iter()
                .map(|a| value(a, inside))
                .sum::<usize>()
    }

    #[test]
    fn index_loops_load_no_handles() {
        let source = "define inverted class P as
               pub let int x; pub let int v;
               pub constructor(int x) { self.x = x; self.v = 1; }
               pub step(mut self)(): void { self.x = self.x + self.v; return; }
             end
             fnc sum(InvertedArray<P> ps): int {
               let int sum = 0;
               for (let int i = 0; i < ps.size; i++) { set sum <- sum + ps[i].x; }
               return sum;
             }
             pub fnc main(): int {
               const mut ps = new InvertedArray<P>();
               ps.push(new P(1)); ps.push(new P(2));
               for (let int s = 0; s < 3; s++) {
                 for (let int i = 0; i < ps.size; i++) { if (ps[i].v == 1) { ps[i].step(); } }
               }
               return sum(ps);
             }";
        let mut program = parse(source, &[]).unwrap();
        let count: usize = program
            .functions
            .iter_mut()
            .map(|function| loads(&mut function.body, false))
            .sum();
        assert_eq!(count, 0);
    }

    #[test]
    fn loops_over_an_array_look_it_up_once() {
        let source = "fnc bump(mut Array<int> xs, int by): void {
               for (let int i = 0; i < xs.size; i++) { xs.set(i, xs[i] + by); }
               return;
             }
             fnc sum(Array<int> xs): int {
               let int sum = 0;
               for (const x of xs) { set sum <- sum + x; }
               return sum;
             }
             pub fnc main(): int {
               const mut xs = new Array<int>();
               xs.add(1); xs.add(2);
               for (let int i = 0; i < 9; i++) { val by = xs[0]; bump(borrow! mut xs, by); }
               return sum(xs);
             }";
        let mut program = parse(source, &[]).unwrap();
        assert!(program.uses_array_view);
        for function in &mut program.functions {
            assert_eq!(loads(&mut function.body, false), 0);
        }
        let views = |code: &[Instruction]| {
            let made =
                |code: &&Instruction| matches!(code, Instruction::Let(_, Value::ArrayView(_)));
            code.iter().filter(made).count()
        };
        let made = program
            .functions
            .iter()
            .map(|function| views(&function.body));
        assert_eq!(made.sum::<usize>(), 1, "main passes its view to both");
    }

    #[test]
    fn text_is_read_in_place_unless_an_actor_keeps_some() {
        let view = |source: &str| parse(source, &[]).unwrap().uses_array_view;
        let text = "fnc first(Array<String> xs): bool { return xs[0] == \"a\"; }";
        assert!(view(&format!(
            "{text} pub fnc main(): int {{
               const mut xs = new Array<String>(); xs.add(\"a\");
               if (first(xs)) {{ return xs.size; }} return 0;
             }}"
        )));
        let actor = |ty: &str| {
            format!(
                "{text}
                 define actor Keeper receives int as
                   state {{ let Array<{ty}> kept = new Array<{ty}>(); }}
                   receive(ActorMail<int> mail): void using state.write {{
                     self.handle_state(critical-write |s| -> {{ s.kept.pop(); }});
                   }}
                 end
                 pub susp fnc main(): int {{
                   const mut xs = new Array<String>(); xs.add(\"a\");
                   val keeper = spawn Keeper(); keeper.send(1); stop! keeper;
                   if (first(xs)) {{ return 42; }} return 0;
                 }}"
            )
        };
        assert!(view(&actor("int")));
        assert!(!view(&actor("String")));
        // Objects are no plain values.
        assert!(!view(
            "define class P as pub let int x; end
             pub fnc main(): int { const mut xs = new Array<P>(); return xs.size; }"
        ));
    }

    #[test]
    fn loops_in_an_actor_hook_load_no_handles() {
        let source = "define inverted class P as
               pub let int x; pub let int v;
               pub constructor(int x) { self.x = x; self.v = 1; }
               pub step(mut self)(): void { self.x = self.x + self.v; return; }
             end
             define actor World as
               state { let InvertedArray<P> ps = new InvertedArray<P>(); }
               advance(int by): void using state.write {
                 self.handle_state(critical-write |s| -> {
                   for (let int t = 0; t < by; t++) { for (borrow! mut p of s.ps) { p.step(); } }
                 });
                 return;
               }
               susp receive(ActorMail<int> mail): void using state.write {
                 val int n = mail.value;
                 await process.sleep_async(n);
                 self.handle_state(critical-write |s| -> {
                   s.ps.push(new P(n));
                   for (let int i = 0; i < s.ps.size; i++) { s.ps[i].step(); }
                 });
                 self.advance(n);
                 return;
               }
             end
             pub fnc main(): int { val w = spawn World(); w.send(1); return 0; }";
        let mut program = parse(source, &[]).unwrap();
        let receive = program.mail_actors[0].receive;
        let hook = &mut program.tasks[receive].function;
        assert_eq!(loads(&mut hook.body, false), 0);
    }
}
