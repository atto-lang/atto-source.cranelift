//! A model of the general actors of a checked program, for
//! `atto-model-checker --actors`. That tool runs every schedule of the model and
//! lists each text that the program can print. `docs/ACTOR_MODEL_V1.md` says what
//! is modelled.
//!
//! The model is complete or there is none: code that it cannot express is refused
//! with E_MODEL and a reason. Nothing is left out without a word, except what the
//! document lists.
//!
//! This file has the values and the whole model, `nominal_model_flow.rs` the
//! statements, cleanups and tasks.
use super::model_flow::{CANCELS, Region};
use super::*;
use std::collections::BTreeMap;
use std::fmt::Write;

const MAX_LINES: usize = 20_000;
/// The shape of every error on its way to a handler.
pub(super) const ERROR: &str = "error";

pub(super) type Modelled<T> = Result<T, String>;

pub(super) fn refuse<T>(what: impl std::fmt::Display) -> Modelled<T> {
    Err(error(format!("E_MODEL: {what}")))
}

/// A whole number in the model. It has no effects, so it may be written later or
/// twice, as long as nothing that it reads has changed.
#[derive(Clone, PartialEq)]
pub(super) struct Number {
    pub(super) text: String,
    pub(super) constant: Option<i64>,
}
impl Number {
    pub(super) fn of(value: i64) -> Self {
        // The explorer reads a minus sign as an operator.
        let text = if value == i64::MIN {
            "(0 - 9223372036854775807 - 1)".into()
        } else if value < 0 {
            format!("(0 - {})", value.unsigned_abs())
        } else {
            value.to_string()
        };
        Self {
            text,
            constant: Some(value),
        }
    }
    pub(super) fn named(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            constant: None,
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) enum Piece {
    Text(String),
    Number(Number),
    Bool(Number),
    /// A whole String, as its place in `texts`.
    Word(Number),
}

#[derive(Clone, PartialEq)]
pub(super) enum Item {
    Nothing,
    /// A number, a bool, an actor, or a String by its place in `texts`.
    Number(Number),
    /// Only its numbers are values of the model. The words around them are fixed.
    Text(Vec<Piece>),
    Record(Vec<Item>),
    /// An Option or Result: whether it is Some or Ok, and both payloads. The one
    /// that is not there has no meaning.
    Sum(Number, Box<[Item; 2]>),
    /// An array: one list of the model for each number of an element. The first
    /// name finds the shape of the elements, the second starts the names.
    List(String, String),
    /// A task of this program, and the number of the one that runs.
    Task(usize, Number),
    /// The message of an actor that gets several types.
    Mail(usize),
    /// A value that no code has made yet, as far as this pass knows.
    Unknown,
    /// Something that the program may hold but the model cannot use.
    Unusable(&'static str),
}

/// What an `Item` is once all its numbers are variables.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Shape {
    Unknown,
    Nothing,
    Number,
    Record(Vec<Shape>),
    Sum(Box<[Shape; 2]>),
    List(String),
    Task(usize),
}
impl Shape {
    fn of(item: &Item) -> Modelled<Self> {
        Ok(match item {
            Item::Nothing => Shape::Nothing,
            Item::Number(_) | Item::Text(_) => Shape::Number,
            Item::Record(items) => {
                Shape::Record(items.iter().map(Shape::of).collect::<Modelled<_>>()?)
            }
            Item::Sum(_, payloads) => {
                let [absent, present] = &**payloads;
                Shape::Sum(Box::new([Shape::of(absent)?, Shape::of(present)?]))
            }
            Item::List(key, _) => Shape::List(key.clone()),
            Item::Task(task, _) => Shape::Task(*task),
            Item::Unknown => Shape::Unknown,
            Item::Mail(_) => return refuse("a message of several types that is kept as a whole"),
            Item::Unusable(what) => return refuse(what),
        })
    }
    /// The numbers in it. A list has no place here.
    fn width(&self) -> Modelled<usize> {
        Ok(match self {
            Shape::Unknown | Shape::Nothing => 0,
            Shape::Number | Shape::Task(_) => 1,
            Shape::Record(items) => {
                let mut width = 0;
                for item in items {
                    width += item.width()?;
                }
                width
            }
            Shape::Sum(payloads) => 1 + payloads[0].width()? + payloads[1].width()?,
            Shape::List(_) => return refuse("an array inside an array, a message or a result"),
        })
    }
}

/// An actor of the program of which at least one is started.
struct Kind {
    mailbox: Option<u32>,
}

/// One function that is being written out, by position in `stack`.
pub(super) struct Frame {
    pub(super) id: usize,
    /// Where `return` goes, and how many regions are open there.
    pub(super) end: Option<(String, usize)>,
    /// Where `continue` and `break` go, and the open regions there.
    pub(super) loops: Vec<(String, String, usize)>,
}

pub(super) struct Writer<'a> {
    pub(super) program: &'a Program,
    /// The actor whose code is being written out. None in `main`.
    pub(super) actor: Option<usize>,
    kinds: BTreeMap<usize, Kind>,
    pub(super) lines: Vec<String>,
    pub(super) frames: Vec<Frame>,
    /// The functions around this code, to notice recursion.
    pub(super) stack: Vec<usize>,
    /// The code around this that catches errors or cleans up.
    pub(super) regions: Vec<Region>,
    /// How many cleanups this code is in.
    pub(super) cleaning: usize,
    names: usize,
    /// What each variable of the program holds.
    pub(super) slots: HashMap<String, Item>,
    /// The Strings that are values of the model. The first is empty.
    texts: Vec<String>,
    /// What earlier passes found: the variables that do not keep their first
    /// value, and the shape of messages, elements, results and errors.
    pub(super) learned: HashMap<String, Shape>,
    /// A number for each place in the code, by the function around it. It is the
    /// same in every pass, so that what was learned fits.
    sites: HashMap<(usize, usize), usize>,
    again: bool,
}

/// As it is written between quotes in the model.
fn escaped(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '#' => out.push_str("\\h"),
            '"' | '\\' => out.extend(['\\', c]),
            c => out.push(c),
        }
    }
    out
}

/// What a value is, for the reason of a refusal.
fn kind(value: &Value) -> String {
    match value {
        Value::Cli(CliOp::TaskScopeOpen, _) => "task scope".into(),
        Value::Cli(op, _) => format!("the operation {op:?}"),
        Value::Process(op) => format!("the process value {op:?}"),
        Value::Http(..) | Value::HttpServe(..) => "HTTP".into(),
        Value::InterfaceCall(..) | Value::InterfaceCast(_) => "a call through an interface".into(),
        Value::ChannelNew(..) | Value::CliStaticSelect(..) | Value::CliMixedSelect(..) => {
            "a channel or select".into()
        }
        Value::StreamSink(..) | Value::PipeOpen(..) => "a stream or pipe".into(),
        Value::Replace(..)
        | Value::TextLength(_)
        | Value::TextCodepoints(_)
        | Value::TextFromCodepoints(..)
        | Value::StartsWith(..)
        | Value::TextContains(..)
        | Value::TextSplit(..) => "the contents of a String".into(),
        _ => "a value".into(),
    }
}

impl<'a> Writer<'a> {
    fn new(
        program: &'a Program,
        learned: HashMap<String, Shape>,
        sites: HashMap<(usize, usize), usize>,
    ) -> Self {
        Self {
            program,
            actor: None,
            kinds: BTreeMap::new(),
            lines: vec![],
            frames: vec![],
            stack: vec![],
            regions: vec![],
            cleaning: 0,
            names: 0,
            slots: HashMap::new(),
            texts: vec![String::new()],
            learned,
            sites,
            again: false,
        }
    }
    pub(super) fn line(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
    }
    pub(super) fn fresh(&mut self, kind: &str) -> String {
        self.names += 1;
        format!("__{kind}{}", self.names)
    }
    pub(super) fn site<T>(&mut self, node: &T) -> usize {
        let around = self.frames.last().map_or(0, |frame| frame.id);
        let next = self.sites.len() + 1;
        let node = std::ptr::from_ref(node) as usize;
        *self.sites.entry((around, node)).or_insert(next)
    }
    /// The variable for the result of a value that is made on several paths.
    pub(super) fn place(&mut self, node: &Value) -> String {
        format!("__v{}", self.site(node))
    }
    pub(super) fn number_of_name(&mut self) -> usize {
        self.names += 1;
        self.names
    }
    pub(super) fn frame(&mut self) -> &mut Frame {
        self.frames.last_mut().expect("code is inside a function")
    }
    pub(super) fn too_long(&self) -> bool {
        self.lines.len() > MAX_LINES
    }

    // ---- shapes ----

    /// What the passes know about `key`.
    pub(super) fn shape(&self, key: &str) -> Shape {
        self.learned.get(key).cloned().unwrap_or(Shape::Unknown)
    }
    /// Makes room for one more value under `key`.
    pub(super) fn learn(&mut self, key: &str, shape: Shape) -> Modelled<Shape> {
        let known = self.shape(key);
        let joined = self.joined(known.clone(), shape)?;
        if joined != known || !self.learned.contains_key(key) {
            self.learned.insert(key.into(), joined.clone());
            self.again = true;
        }
        Ok(joined)
    }
    fn joined(&mut self, a: Shape, b: Shape) -> Modelled<Shape> {
        Ok(match (a, b) {
            (a, b) if a == b => a,
            (Shape::Unknown | Shape::Nothing, other) | (other, Shape::Unknown | Shape::Nothing) => {
                other
            }
            (Shape::Record(a), Shape::Record(b)) => {
                // Errors of different classes have different fields.
                let (mut a, mut b) = (a.into_iter(), b.into_iter());
                let mut items = vec![];
                loop {
                    items.push(match (a.next(), b.next()) {
                        (Some(a), Some(b)) => self.joined(a, b)?,
                        (Some(one), None) | (None, Some(one)) => one,
                        (None, None) => break,
                    });
                }
                Shape::Record(items)
            }
            (Shape::Sum(a), Shape::Sum(b)) => {
                let ([a0, a1], [b0, b1]) = (*a, *b);
                Shape::Sum(Box::new([self.joined(a0, b0)?, self.joined(a1, b1)?]))
            }
            (Shape::List(a), Shape::List(b)) => {
                self.alike(&a, &b)?;
                Shape::List(a)
            }
            _ => return refuse("a value whose contents differ from path to path"),
        })
    }
    /// The elements of both arrays are of one shape from now on.
    fn alike(&mut self, a: &str, b: &str) -> Modelled<()> {
        let shape = self.shape(b);
        let shape = self.learn(a, shape)?;
        self.learn(b, shape)?;
        Ok(())
    }
    /// An item whose numbers have these names.
    pub(super) fn built(shape: &Shape, names: &mut dyn Iterator<Item = String>) -> Item {
        let mut next = || Number::named(names.next().expect("a name for each number"));
        match shape {
            Shape::Unknown => Item::Unknown,
            Shape::Nothing => Item::Nothing,
            Shape::Number => Item::Number(next()),
            Shape::Task(task) => Item::Task(*task, next()),
            Shape::Record(items) => {
                Item::Record(items.iter().map(|s| Self::built(s, names)).collect())
            }
            Shape::Sum(payloads) => {
                let tag = next();
                let absent = Self::built(&payloads[0], names);
                Item::Sum(tag, Box::new([absent, Self::built(&payloads[1], names)]))
            }
            Shape::List(_) => unreachable!("a list has no width"),
        }
    }
    /// The names `start_0` and so on for the numbers of a shape.
    pub(super) fn named(&self, shape: &Shape, start: &str) -> Modelled<(Item, Vec<String>)> {
        let names: Vec<String> = (0..shape.width()?)
            .map(|at| format!("{start}_{at}"))
            .collect();
        Ok((Self::built(shape, &mut names.clone().into_iter()), names))
    }
    /// The numbers of an item in the order of the shape. What is not there is 0.
    pub(super) fn numbers(
        &mut self,
        shape: &Shape,
        item: Item,
        out: &mut Vec<Number>,
    ) -> Modelled<()> {
        match (shape, item) {
            (Shape::Number, item) => out.push(self.as_number(item)?),
            (Shape::Task(_), Item::Task(_, number)) => out.push(number),
            (Shape::Record(shapes), Item::Record(items)) => {
                let mut items = items.into_iter();
                for shape in shapes {
                    let item = items.next().unwrap_or(Item::Unknown);
                    self.numbers(shape, item, out)?;
                }
            }
            (Shape::Sum(shapes), Item::Sum(tag, payloads)) => {
                out.push(tag);
                let [absent, present] = *payloads;
                self.numbers(&shapes[0], absent, out)?;
                self.numbers(&shapes[1], present, out)?;
            }
            (_, Item::Unusable(what)) => return refuse(what),
            (shape, Item::Unknown | Item::Nothing) => {
                out.extend((0..shape.width()?).map(|_| Number::of(0)));
            }
            (Shape::Unknown | Shape::Nothing, _) => {}
            _ => return refuse("a value whose contents differ from path to path"),
        }
        Ok(())
    }

    // ---- variables ----

    /// Keeps `value` under names of its own, as it is now.
    pub(super) fn store(&mut self, name: &str, value: Item) -> Modelled<Item> {
        Ok(match value {
            Item::Number(number) => Item::Number(self.store_number(name, number)),
            Item::Task(task, number) => Item::Task(task, self.store_number(name, number)),
            Item::Text(pieces) => {
                let mut kept = vec![];
                for (i, piece) in pieces.into_iter().enumerate() {
                    let name = format!("{name}_{i}");
                    kept.push(match piece {
                        Piece::Text(text) => Piece::Text(text),
                        Piece::Number(n) => Piece::Number(self.store_number(&name, n)),
                        Piece::Bool(n) => Piece::Bool(self.store_number(&name, n)),
                        Piece::Word(n) => Piece::Word(self.store_number(&name, n)),
                    });
                }
                Item::Text(kept)
            }
            Item::Record(items) => {
                let mut kept = vec![];
                for (i, item) in items.into_iter().enumerate() {
                    kept.push(self.store(&format!("{name}_{i}"), item)?);
                }
                Item::Record(kept)
            }
            Item::Sum(tag, payloads) => {
                let [absent, present] = *payloads;
                let tag = self.store_number(&format!("{name}_t"), tag);
                let absent = self.store(&format!("{name}_0"), absent)?;
                let present = self.store(&format!("{name}_1"), present)?;
                Item::Sum(tag, Box::new([absent, present]))
            }
            other => other,
        })
    }
    fn store_number(&mut self, name: &str, number: Number) -> Number {
        if number.constant.is_some() || number.text == name {
            return number;
        }
        self.line(format!("let {name} {}", number.text));
        Number::named(name)
    }
    /// Writes an item to the variables that a known shape has under `name`.
    fn fit(&mut self, name: &str, shape: &Shape, item: Item) -> Modelled<Item> {
        if let Shape::List(key) = shape {
            let width = self.list_width(key)?;
            match item {
                Item::List(other, from) => {
                    self.alike(key, &other)?;
                    for at in 0..width {
                        if from != name {
                            self.line(format!("copy {name}_{at} {from}_{at}"));
                        }
                    }
                }
                _ => {
                    for at in 0..width {
                        self.line(format!("new {name}_{at}"));
                    }
                }
            }
            return Ok(Item::List(key.clone(), name.into()));
        }
        if let (Shape::Record(shapes), true) = (shape, shape.width().is_err()) {
            // Columns of an array.
            let Item::Record(items) = item else {
                return refuse("an array that is not there on every path");
            };
            let mut kept = vec![];
            for (at, (shape, item)) in shapes.iter().zip(items).enumerate() {
                kept.push(self.fit(&format!("{name}_{at}"), shape, item)?);
            }
            return Ok(Item::Record(kept));
        }
        let mut numbers = vec![];
        self.numbers(shape, item, &mut numbers)?;
        let (item, names) = self.named(shape, name)?;
        // One of them may be read for a later one.
        let reads = |later: &[Number], name: &String| later.iter().any(|n| n.text.contains(name));
        for at in 0..names.len() {
            if reads(&numbers[at + 1..], &names[at]) {
                for number in &mut numbers[at + 1..] {
                    let kept = self.fresh("t");
                    *number = self.store_number(&kept, number.clone());
                }
            }
            if numbers[at].text != names[at] {
                self.line(format!("let {} {}", names[at], numbers[at].text));
            }
        }
        Ok(item)
    }
    /// Gives a variable of the program a value. One that gets different values
    /// has the shape for all of them in the next pass.
    pub(super) fn set(&mut self, name: &str, value: Item) -> Modelled<()> {
        let stored = if self.learned.contains_key(name) {
            let shape = Shape::of(&value)?;
            let shape = self.learn(name, shape)?;
            self.fit(name, &shape, value)?
        } else {
            let stored = self.store(name, value)?;
            if let Some(before) = self.slots.get(name)
                && *before != stored
            {
                let before = Shape::of(before)?;
                self.learn(name, before)?;
                let after = Shape::of(&stored)?;
                self.learn(name, after)?;
            }
            stored
        };
        self.slots.insert(name.into(), stored);
        Ok(())
    }
    pub(super) fn local(&mut self, local: usize) -> String {
        format!("__{}_{local}", self.frame().id)
    }

    // ---- values ----

    /// The operands from left to right. Each keeps the value it had, also when
    /// one after it has an effect.
    pub(super) fn operands(&mut self, values: &[&Value]) -> Modelled<Vec<Item>> {
        let mut items: Vec<Item> = vec![];
        for value in values {
            let before = self.lines.len();
            let item = self.value(value)?;
            if self.lines.len() > before {
                let after = self.lines.split_off(before);
                for earlier in &mut items {
                    let name = self.fresh("t");
                    let kept = std::mem::replace(earlier, Item::Nothing);
                    *earlier = self.store(&name, kept)?;
                }
                self.lines.extend(after);
            }
            items.push(item);
        }
        Ok(items)
    }
    pub(super) fn all(&mut self, values: &[Value]) -> Modelled<Vec<Item>> {
        self.operands(&values.iter().collect::<Vec<_>>())
    }
    pub(super) fn number(&mut self, value: &Value) -> Modelled<Number> {
        let item = self.value(value)?;
        self.as_number(item)
    }
    pub(super) fn as_number(&mut self, item: Item) -> Modelled<Number> {
        match item {
            Item::Number(number) => Ok(number),
            Item::Mail(_) => Ok(Number::named("__m0")),
            Item::Unknown => Ok(Number::of(0)),
            Item::Unusable(what) => refuse(what),
            Item::Text(mut pieces) => match pieces.as_mut_slice() {
                [Piece::Word(number)] => Ok(number.clone()),
                [] => Ok(Number::of(0)),
                [Piece::Text(text)] => {
                    let known = self.texts.iter().position(|known| known == text);
                    let at = known.unwrap_or_else(|| {
                        self.texts.push(text.clone());
                        self.texts.len() - 1
                    });
                    Ok(Number::of(at as i64))
                }
                _ => {
                    let name = self.fresh("s");
                    let pieces = Self::parts(pieces).join(", ");
                    self.line(format!("join {name} {pieces}"));
                    Ok(Number::named(name))
                }
            },
            Item::Record(_) | Item::Sum(..) | Item::List(..) | Item::Task(..) => {
                refuse("an object used as a value")
            }
            Item::Nothing => refuse("nothing used as a value"),
        }
    }
    fn text(&mut self, value: &Value) -> Modelled<Vec<Piece>> {
        let item = self.value(value)?;
        self.as_text(item)
    }
    fn as_text(&mut self, item: Item) -> Modelled<Vec<Piece>> {
        match item {
            Item::Text(pieces) => Ok(pieces),
            Item::Number(number) => Ok(vec![match number.constant {
                Some(at) => {
                    let text = usize::try_from(at).ok().and_then(|at| self.texts.get(at));
                    Piece::Text(text.cloned().unwrap_or_default())
                }
                None => Piece::Word(number),
            }]),
            Item::Mail(_) => Ok(vec![Piece::Word(Number::named("__m0"))]),
            Item::Unknown => Ok(vec![]),
            Item::Unusable(what) => refuse(what),
            _ => refuse("an object used as a String"),
        }
    }
    /// The object that `value` is, if the model has one.
    fn fields(&mut self, class: i64, value: &Value) -> Modelled<Option<Vec<Item>>> {
        match self.value(value)? {
            Item::Record(fields) => Ok(Some(fields)),
            Item::Mail(actor) => {
                let program = self.program;
                let messages = &program.mail_actors[actor].messages;
                let schema = |layout: &ActorValueLayout| layout.nodes[layout.root as usize].schema;
                let Some(ordinal) = messages.iter().position(|one| schema(one) == class) else {
                    return refuse("a part of a message that is none of its types");
                };
                match self.mail(actor, ordinal)? {
                    Item::Record(fields) => Ok(Some(fields)),
                    Item::Unknown => Ok(None),
                    _ => refuse("a field of an object that the model does not have"),
                }
            }
            Item::Unknown => Ok(None),
            Item::Unusable(what) => refuse(what),
            _ => refuse("a field of an object that the model does not have"),
        }
    }
    fn field(&mut self, class: i64, field: usize, object: &Value) -> Modelled<Item> {
        let Some(mut fields) = self.fields(class, object)? else {
            return Ok(Item::Unknown);
        };
        Ok(if field < fields.len() {
            fields.swap_remove(field)
        } else {
            Item::Unknown
        })
    }

    pub(super) fn value(&mut self, value: &Value) -> Modelled<Item> {
        Ok(match value {
            Value::Int(value) => Item::Number(Number::of(*value)),
            Value::Text(text) => Item::Text(vec![Piece::Text(text.clone())]),
            Value::Local(local) | Value::Viewed(local) => {
                let name = self.local(*local);
                match self.slots.get(&name) {
                    Some(item) => item.clone(),
                    None => return refuse("a local that is read before it is set"),
                }
            }
            Value::Unary(op, operand) => {
                let number = self.number(operand)?;
                Item::Number(match (op, number.constant) {
                    (Unary::Not, Some(value)) => Number::of((value == 0) as i64),
                    (Unary::Not, None) => Number::named(format!("({} == 0)", number.text)),
                    (Unary::Negate, Some(value)) if value != i64::MIN => Number::of(-value),
                    (Unary::Negate, _) => Number::named(format!("(0 - {})", number.text)),
                    _ => return refuse("double"),
                })
            }
            Value::Binary(op, left, right) => self.binary(*op, left, right)?,
            Value::Choose(condition, yes, no) => {
                let condition = self.number(condition)?;
                let name = self.place(value);
                let choice = |value: &'_ Value, this: &mut Self| {
                    let item = this.value(value)?;
                    this.set(&name, item)?;
                    Ok(false)
                };
                self.branch(condition, |this| choice(yes, this), |this| choice(no, this))?;
                self.slots[&name].clone()
            }
            Value::New(_, _, fields) | Value::Product(_, fields) => Item::Record(self.all(fields)?),
            Value::Field(class, field, object) | Value::TextField(class, field, object) => {
                self.field(*class as i64 + 1, *field, object)?
            }
            Value::ProductIndex(schema, _, object, field) => {
                let Value::Int(field) = **field else {
                    return refuse("a field that is chosen at run time");
                };
                self.field(*schema, field as usize, object)?
            }
            Value::Call(function, arguments) => {
                let arguments = self.all(arguments)?;
                self.inline(value, *function, arguments)?
            }
            Value::CallOrdered(..) => return refuse("arguments given out of order"),
            Value::Print(ty, to_stderr, newline, operand) => {
                let mut pieces = match ty {
                    Ty::Text => self.text(operand)?,
                    Ty::Int => vec![Piece::Number(self.number(operand)?)],
                    Ty::Bool => vec![Piece::Bool(self.number(operand)?)],
                    _ => return refuse("printing a value that is not an int, bool or String"),
                };
                if *newline {
                    pieces.push(Piece::Text("\n".into()));
                }
                let parts = Self::parts(pieces);
                if !to_stderr && !parts.is_empty() {
                    self.line(format!("print {}", parts.join(", ")));
                }
                Item::Nothing
            }
            Value::ToText(ty, operand) => match ty {
                Ty::Text => Item::Text(self.text(operand)?),
                Ty::Int => Item::Text(vec![Piece::Number(self.number(operand)?)]),
                Ty::Bool => Item::Text(vec![Piece::Bool(self.number(operand)?)]),
                _ => return refuse("a String made from a value that is not an int or bool"),
            },
            Value::Await(_, future) => self.awaited(future)?,
            Value::TrapAwait(_, awaited) => self.trap(value, false, |this| match &**awaited {
                Value::Await(_, future) => this.awaited(future),
                future => this.awaited(future),
            })?,
            Value::TrapCall(_, keeps, operand) => {
                self.trap(value, *keeps, |this| this.value(operand))?
            }
            Value::TrapFlat(layers, operand) => self.flat(value, layers.option, operand)?,
            Value::Sum(_, tag, payload) => {
                let payload = match payload {
                    Some(payload) => self.value(payload)?,
                    None => Item::Unknown,
                };
                Self::sum(*tag != 0, payload)
            }
            Value::SumTest(_, expected, sum) => match self.value(sum)? {
                Item::Sum(tag, _) => Self::compared("==", &tag, &Number::of(*expected)),
                Item::Unknown => Item::Unknown,
                _ => return refuse("an Option or Result that the model does not have"),
            },
            Value::SumUnwrap(schema, expected, sum) => match self.value(sum)? {
                Item::Sum(tag, payloads) => {
                    let [absent, present] = *payloads;
                    let Item::Number(there) = Self::compared("==", &tag, &Number::of(*expected))
                    else {
                        unreachable!("a comparison is a number");
                    };
                    let name = self.fresh("t");
                    let payload = if *expected == 0 { absent } else { present };
                    let payload = self.store(&name, payload)?;
                    let message = if *schema < RESULT_SCHEMAS {
                        "called Option::unwrap() on a None value"
                    } else {
                        "called Result::unwrap() on an Err value"
                    };
                    let fails = self.branch(
                        there,
                        |_| Ok(false),
                        |this| {
                            this.throw(Self::fault(1, message), Number::of(0))?;
                            Ok(true)
                        },
                    )?;
                    if fails { Item::Unknown } else { payload }
                }
                Item::Unknown => Item::Unknown,
                _ => return refuse("an Option or Result that the model does not have"),
            },
            Value::SumUnwrapOr(_, sum, other) => {
                let mut items = self.operands(&[sum, other])?.into_iter();
                let (sum, other) = (items.next().expect("sum"), items.next().expect("other"));
                let Item::Sum(tag, payloads) = sum else {
                    return match sum {
                        Item::Unknown => Ok(other),
                        _ => refuse("an Option or Result that the model does not have"),
                    };
                };
                let name = self.place(value);
                let [_, present] = *payloads;
                self.branch(
                    tag,
                    |this| this.set(&name, present).map(|()| false),
                    |this| this.set(&name, other).map(|()| false),
                )?;
                self.slots[&name].clone()
            }
            Value::StateGuard(body, result)
            | Value::ActorInline(body, result)
            | Value::Block(body, result) => {
                // A failure leaves the enclosing code, and nothing else can.
                if self.code(body)? {
                    return Ok(Item::Unknown);
                }
                self.value(result)?
            }
            Value::ArrayNew(..)
            | Value::ArrayView(..)
            | Value::ArraySize(..)
            | Value::ArrayGet(..)
            | Value::ArrayGetCopy(..)
            | Value::ArrayAdd(..)
            | Value::ArraySet(..)
            | Value::FlatArrayAdd(..)
            | Value::FlatArraySet(..)
            | Value::ArrayPop(..) => self.array(value)?,
            Value::TaskSpawn(task, _, _, _, captures)
            | Value::TaskSpawnV2(task, _, _, _, _, captures)
            | Value::TaskSpawnV3(task, _, _, _, _, _, captures) => {
                let captures = self.all(captures)?;
                self.task(value, *task, captures)?
            }
            Value::SuspCall(..) | Value::HeldAwait(..) => {
                return refuse("a suspending call that is not awaited");
            }
            Value::Cli(op, arguments) => self.operation(*op, arguments)?,
            other => return refuse(kind(other)),
        })
    }
    pub(super) fn sum(present: bool, payload: Item) -> Item {
        let payloads = match present {
            true => [Item::Unknown, payload],
            false => [payload, Item::Unknown],
        };
        Item::Sum(Number::of(present as i64), Box::new(payloads))
    }
    /// An error that the language itself throws.
    pub(super) fn fault(code: i64, message: &str) -> Item {
        let message = Item::Text(vec![Piece::Text(message.into())]);
        Item::Record(vec![Item::Number(Number::of(code)), message])
    }
    /// Joins the layers of a trapped Option or Result into one Result.
    fn flat(&mut self, node: &Value, option: bool, operand: &Value) -> Modelled<Item> {
        let sum = |item| match item {
            Item::Sum(tag, payloads) => Ok((tag, *payloads)),
            Item::Unknown => Ok((Number::of(0), [Item::Unknown, Item::Unknown])),
            _ => refuse("an Option or Result that the model does not have"),
        };
        let (given, [failure, inner]) = sum(self.value(operand)?)?;
        let (present, [other, payload]) = sum(inner)?;
        let other = match option {
            true => Self::fault((1 << 30) << 32, "value is None"),
            false => other,
        };
        let name = self.place(node);
        let set = |this: &mut Self, item| this.set(&name, item).map(|()| false);
        self.branch(
            given,
            |this| {
                this.branch(
                    present,
                    |this| set(this, Self::sum(true, payload)),
                    |this| set(this, Self::sum(false, other)),
                )
            },
            |this| set(this, Self::sum(false, failure)),
        )?;
        Ok(self.slots[&name].clone())
    }
    /// The parts of a `print` or `join` line.
    fn parts(pieces: Vec<Piece>) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        let mut words = String::new();
        let close = |words: &mut String, out: &mut Vec<String>| {
            if !words.is_empty() {
                out.push(format!("\"{}\"", std::mem::take(words)));
            }
        };
        for piece in pieces {
            let part = match piece {
                Piece::Text(text) => {
                    words.push_str(&escaped(&text));
                    continue;
                }
                Piece::Word(number) => format!("text {}", number.text),
                Piece::Number(number) => number.text,
                Piece::Bool(number) => format!("bool {}", number.text),
            };
            close(&mut words, &mut out);
            out.push(part);
        }
        close(&mut words, &mut out);
        out
    }
    fn binary(&mut self, op: Binary, left: &Value, right: &Value) -> Modelled<Item> {
        if matches!(op, Binary::And | Binary::Or) {
            return self.logical(op == Binary::And, left, right);
        }
        let mut items = self.operands(&[left, right])?.into_iter();
        let (a, b) = (items.next().expect("left"), items.next().expect("right"));
        if op == Binary::Concat {
            let mut a = self.as_text(a)?;
            a.extend(self.as_text(b)?);
            return Ok(Item::Text(a));
        }
        let (a, b) = (self.as_number(a)?, self.as_number(b)?);
        let sign = match op {
            Binary::Add => "+",
            Binary::Sub => "-",
            Binary::Mul => "*",
            Binary::Div => "/",
            Binary::Rem => "%",
            Binary::Mod => {
                let Some(1..) = b.constant else {
                    return refuse("mod by a number that is not a positive constant");
                };
                let text = format!("((({0} % {1}) + {1}) % {1})", a.text, b.text);
                return Ok(Item::Number(Number::named(text)));
            }
            // The bits below a power of two, as for the code of an error.
            Binary::BitAnd
                if b.constant
                    .is_some_and(|b| b > 0 && b < i64::MAX && b & (b + 1) == 0) =>
            {
                let size = b.constant.expect("checked above") + 1;
                let text = format!("((({0} % {size}) + {size}) % {size})", a.text);
                return Ok(Item::Number(match a.constant {
                    Some(a) => Number::of(a & (size - 1)),
                    None => Number::named(text),
                }));
            }
            Binary::Eq | Binary::TextEq => "==",
            Binary::Ne | Binary::TextNe => "!=",
            Binary::Lt => "<",
            Binary::Le => "<=",
            Binary::Gt => ">",
            Binary::Ge => ">=",
            Binary::Double(_) => return refuse("double"),
            _ => return refuse("shifts and bit operations"),
        };
        Ok(Self::compared(sign, &a, &b))
    }
    fn compared(sign: &str, a: &Number, b: &Number) -> Item {
        if let (Some(a), Some(b)) = (a.constant, b.constant) {
            let value = match sign {
                "+" => a.checked_add(b),
                "-" => a.checked_sub(b),
                "*" => a.checked_mul(b),
                "/" => a.checked_div(b),
                "%" => a.checked_rem(b),
                "==" => Some((a == b) as i64),
                "!=" => Some((a != b) as i64),
                "<" => Some((a < b) as i64),
                "<=" => Some((a <= b) as i64),
                ">" => Some((a > b) as i64),
                _ => Some((a >= b) as i64),
            };
            if let Some(value) = value {
                return Item::Number(Number::of(value));
            }
        }
        Item::Number(Number::named(format!("({} {sign} {})", a.text, b.text)))
    }
    /// The right side runs only if the left one does not decide.
    fn logical(&mut self, and: bool, left: &Value, right: &Value) -> Modelled<Item> {
        let a = self.number(left)?;
        if let Some(a) = a.constant {
            return Ok(Item::Number(if (a != 0) == and {
                self.number(right)?
            } else {
                Number::of(a)
            }));
        }
        let before = self.lines.len();
        let b = self.number(right)?;
        if self.lines.len() == before {
            let sign = if and { "&&" } else { "||" };
            let text = format!("({} {sign} {})", a.text, b.text);
            return Ok(Item::Number(Number::named(text)));
        }
        let effects = self.lines.split_off(before);
        let name = self.fresh("t");
        self.line(format!("let {name} {}", a.text));
        self.line(format!("if {name} == {}", !and as i64));
        self.line("else");
        self.lines.extend(effects);
        self.line(format!("let {name} {}", b.text));
        self.line("end");
        Ok(Item::Number(Number::named(name)))
    }

    // ---- arrays ----

    /// How many lists an array has. One without numbers still has a size.
    fn list_width(&self, key: &str) -> Modelled<usize> {
        Ok(self.shape(key).width()?.max(1))
    }
    fn list(&mut self, value: &Value) -> Modelled<Option<(String, String)>> {
        match self.value(value)? {
            Item::List(key, name) => Ok(Some((key, name))),
            Item::Unknown => Ok(None),
            Item::Unusable(what) => refuse(what),
            _ => refuse("an array that the model does not have"),
        }
    }
    /// The numbers of one more element.
    fn element(&mut self, key: &str, item: Item) -> Modelled<Vec<String>> {
        let shape = Shape::of(&item)?;
        let shape = self.learn(key, shape)?;
        let mut numbers = vec![];
        self.numbers(&shape, item, &mut numbers)?;
        numbers.resize(self.list_width(key)?, Number::of(0));
        Ok(numbers.into_iter().map(|number| number.text).collect())
    }
    /// The element at a position. Reading beyond the end fails here.
    pub(super) fn read(&mut self, key: &str, name: &str, at: &Number) -> Modelled<Item> {
        let shape = self.shape(key);
        let to = self.fresh("e");
        let (item, _) = self.named(&shape, &to)?;
        for column in 0..self.list_width(key)? {
            self.line(format!("let {to}_{column} {name}_{column}[{}]", at.text));
        }
        Ok(item)
    }
    fn array(&mut self, value: &Value) -> Modelled<Item> {
        Ok(match value {
            Value::ArrayView(array) => self.value(array)?,
            Value::ArrayNew(values) => {
                let items = self.all(values)?;
                let name = format!("__l{}", self.site(value));
                self.learn(&name, Shape::Unknown)?;
                let mut columns = vec![String::new(); self.list_width(&name)?];
                for item in items {
                    for (column, number) in columns.iter_mut().zip(self.element(&name, item)?) {
                        let comma = if column.is_empty() { " " } else { ", " };
                        write!(column, "{comma}{number}").expect("write to a String");
                    }
                }
                for (at, column) in columns.into_iter().enumerate() {
                    self.line(format!("new {name}_{at}{column}"));
                }
                Item::List(name.clone(), name)
            }
            Value::ArraySize(array) => {
                let Some((_, name)) = self.list(array)? else {
                    return Ok(Item::Unknown);
                };
                let to = self.fresh("t");
                self.line(format!("let {to} {name}_0.size"));
                Item::Number(Number::named(to))
            }
            Value::ArrayGet(array, at) | Value::ArrayGetCopy(_, array, at) => {
                let Some((key, name)) = self.list(array)? else {
                    return Ok(Item::Unknown);
                };
                let at = self.number(at)?;
                self.read(&key, &name, &at)?
            }
            Value::ArrayAdd(array, item, _) | Value::FlatArrayAdd(_, array, item) => {
                let Some((key, name)) = self.list(array)? else {
                    return Ok(Item::Nothing);
                };
                let item = self.value(item)?;
                for (at, number) in self.element(&key, item)?.into_iter().enumerate() {
                    self.line(format!("push {name}_{at} {number}"));
                }
                Item::Nothing
            }
            Value::ArraySet(array, at, item, _) | Value::FlatArraySet(_, array, at, item) => {
                let Some((key, name)) = self.list(array)? else {
                    return Ok(Item::Nothing);
                };
                let mut items = self.operands(&[at, item])?.into_iter();
                let at = self.as_number(items.next().expect("position"))?;
                let item = items.next().expect("element");
                for (column, number) in self.element(&key, item)?.into_iter().enumerate() {
                    self.line(format!("put {name}_{column} {}, {number}", at.text));
                }
                Item::Nothing
            }
            Value::ArrayPop(_, array) => {
                let Some((key, name)) = self.list(array)? else {
                    return Ok(Item::Unknown);
                };
                let shape = self.shape(&key);
                let to = self.fresh("e");
                let (item, _) = self.named(&shape, &to)?;
                let width = self.list_width(&key)?;
                self.line(format!("let {to} {name}_0.size > 0"));
                self.line(format!("if {to}"));
                for column in 0..width {
                    self.line(format!("pop {name}_{column} {to}_{column}"));
                }
                self.line("else");
                for column in 0..width {
                    self.line(format!("let {to}_{column} 0"));
                }
                self.line("end");
                let payloads = Box::new([Item::Unknown, item]);
                Item::Sum(Number::named(to), payloads)
            }
            _ => unreachable!("only arrays come here"),
        })
    }

    // ---- operations ----

    fn operation(&mut self, op: CliOp, arguments: &[Value]) -> Modelled<Item> {
        match op {
            CliOp::MailStateGet(cell) => {
                let (name, _) = self.cell(cell)?;
                Ok(Item::Number(Number::named(name)))
            }
            CliOp::MailStateSet(cell) => {
                let item = self.value(&arguments[0])?;
                let number = self.as_number(item)?;
                let (name, _) = self.cell(cell)?;
                self.line(format!("set {name} {}", number.text));
                Ok(Item::Nothing)
            }
            CliOp::MailStateArray(array, _) => self.state_array(array),
            CliOp::MailStateAssign(array) => {
                let Item::List(key, name) = self.state_array(array)? else {
                    unreachable!("the array of an actor is a list");
                };
                if let Some((other, from)) = self.list(&arguments[0])? {
                    self.alike(&key, &other)?;
                    for at in 0..self.list_width(&key)? {
                        self.line(format!("copy {name}_{at} {from}_{at}"));
                    }
                }
                Ok(Item::Nothing)
            }
            CliOp::MailRestarted => Ok(Item::Number(Number::named("__again"))),
            CliOp::ActorStop => {
                let target = self.number(&arguments[0])?;
                let target = self.single(target);
                self.line(format!("stop @{target}"));
                Ok(Item::Nothing)
            }
            CliOp::TaskCancel => {
                let Item::Task(_, number) = self.value(&arguments[0])? else {
                    return Ok(Item::Nothing);
                };
                self.learn(CANCELS, Shape::Nothing)?;
                let number = self.single(number);
                self.line(format!("cancel {number}"));
                Ok(Item::Nothing)
            }
            CliOp::MailSpawn(actor, _, _, mailbox) => {
                let arguments = self.all(arguments)?;
                self.spawn(actor, mailbox, arguments)
            }
            CliOp::MailSend(actor, ordinal, ..) => {
                let items = self.operands(&[&arguments[0], &arguments[1]])?;
                let name = self.fresh("q");
                self.send(actor, ordinal, items, Some(&name))?;
                let to = &self.program.mail_actors[actor].name;
                let mut message = vec![];
                for (reason, text) in [
                    (1, format!("FULL: mailbox of actor {to} is full")),
                    (2, format!("CLOSED: actor {to} is stopping")),
                    (3, format!("TERMINATED: actor {to} has ended")),
                ] {
                    let text = self.as_number(Item::Text(vec![Piece::Text(text)]))?;
                    message.push(format!("({name} == {reason}) * {}", text.text));
                }
                let message = Number::named(format!("({})", message.join(" + ")));
                let code = Number::named(name.clone());
                let refused = Item::Record(vec![Item::Number(code), Item::Number(message)]);
                let sent = Item::Unusable("the sequence number of a message");
                let accepted = Number::named(format!("({name} == 0)"));
                Ok(Item::Sum(accepted, Box::new([refused, sent])))
            }
            // The failure of a task counts also when nobody wants its result.
            CliOp::TaskDiscard => {
                self.value(&arguments[0])?;
                Ok(Item::Nothing)
            }
            other => refuse(kind(&Value::Cli(other, vec![]))),
        }
    }
    /// A number as one word, for the place behind an `@`.
    pub(super) fn single(&mut self, number: Number) -> String {
        if number.constant.is_some() || number.text.chars().all(|c| c.is_alphanumeric() || c == '_')
        {
            return number.text;
        }
        let name = self.fresh("t");
        self.line(format!("let {name} {}", number.text));
        name
    }
    /// The name and kind of a state cell of the running actor.
    fn cell(&self, cell: usize) -> Modelled<(String, u64)> {
        let Some(actor) = self.actor else {
            return refuse("state outside an actor");
        };
        let (names, kinds) = state_names(&self.program.mail_actors[actor]);
        Ok((names[cell].clone(), kinds[cell]))
    }
    fn state_array(&self, array: usize) -> Modelled<Item> {
        let Some(actor) = self.actor else {
            return refuse("state outside an actor");
        };
        let (names, kinds) = state_names(&self.program.mail_actors[actor]);
        let mut arrays = (names.iter().zip(kinds)).filter(|(_, kind)| mail::is_state_array(**kind));
        let (name, _) = arrays.nth(array).expect("a state array");
        Ok(Item::List(format!("state {actor} {name}"), name.clone()))
    }

    // ---- actors ----

    fn spawn(
        &mut self,
        actor: usize,
        mailbox: Option<u32>,
        arguments: Vec<Item>,
    ) -> Modelled<Item> {
        let declared = &self.program.mail_actors[actor];
        if declared.hosted {
            return refuse("a durable actor, or one with outputs for the host");
        }
        let kind = self.kinds.entry(actor).or_insert(Kind { mailbox });
        if kind.mailbox != mailbox {
            return refuse("an actor whose mailbox has different sizes");
        }
        let item = Item::Record(arguments);
        let values = self.sent(&format!("start {actor}"), item)?;
        let name = self.fresh("a");
        self.line(format!("spawn {name} {} {values}", declared.name));
        // The explorer's number of the actor stands for the reference.
        Ok(Item::Number(Number::named(name)))
    }
    /// `answer` is the variable for the reason why the mail was refused.
    pub(super) fn send(
        &mut self,
        actor: usize,
        ordinal: usize,
        items: Vec<Item>,
        answer: Option<&str>,
    ) -> Modelled<()> {
        let mut items = items.into_iter();
        let target = self.as_number(items.next().expect("target"))?;
        let message = items.next().expect("message");
        let message = match message {
            Item::Mail(_) => return refuse("a message of several types that is passed on"),
            message => message,
        };
        let program = self.program;
        let to = &program.mail_actors[actor];
        let mut values = self.sent(&format!("mail {actor} {ordinal}"), message)?;
        let width = self.mail_width(actor)?;
        let given = if values.is_empty() {
            0
        } else {
            values.split(", ").count()
        };
        for _ in given..width {
            values += if values.is_empty() { "0" } else { ", 0" };
        }
        if to.messages.len() > 1 {
            values = format!("{ordinal}, {values}");
        }
        let target = self.single(target);
        let send = match answer {
            Some(answer) => format!("try-send {answer}"),
            None => "send".into(),
        };
        self.line(format!("{send} {}@{target} {values}", to.name));
        Ok(())
    }
    /// The numbers of a value that leaves this code, each as one word.
    pub(super) fn sent(&mut self, key: &str, item: Item) -> Modelled<String> {
        let shape = Shape::of(&item)?;
        let shape = self.learn(key, shape)?;
        let mut numbers = vec![];
        self.numbers(&shape, item, &mut numbers)?;
        let numbers: Vec<String> = numbers.into_iter().map(|number| number.text).collect();
        Ok(numbers.join(", "))
    }
    /// The most numbers that a message of the actor has, and at least one.
    fn mail_width(&self, actor: usize) -> Modelled<usize> {
        let mut width = 1;
        for ordinal in 0..self.program.mail_actors[actor].messages.len() {
            width = width.max(self.shape(&format!("mail {actor} {ordinal}")).width()?);
        }
        Ok(width)
    }
    /// A message of one type, as the receive finds it.
    fn mail(&self, actor: usize, ordinal: usize) -> Modelled<Item> {
        let shape = self.shape(&format!("mail {actor} {ordinal}"));
        let mut names = (0..).map(|at| format!("__m{at}"));
        Ok(Self::built(&shape, &mut names))
    }
}

/// The name and kind of each state cell. An enum with fields has several cells.
fn state_names(actor: &MailActorProgram) -> (Vec<String>, &[u64]) {
    let mut names = vec![];
    for field in &actor.fields {
        let name = field.text.split(':').next().unwrap_or_default();
        for cell in 0..field.cells {
            names.push(match field.cells {
                1 => name.to_owned(),
                _ => format!("{name}_{cell}"),
            });
        }
    }
    (names, &actor.state_kinds)
}

pub(crate) fn actor_model(program: &Program) -> Result<String, String> {
    let (mut learned, mut sites) = (HashMap::new(), HashMap::new());
    // Each pass learns something or is the last one.
    loop {
        let mut writer = Writer::new(program, learned, sites);
        let model = writer.model()?;
        if !writer.again {
            return Ok(model);
        }
        (learned, sites) = (writer.learned, writer.sites);
    }
}

impl Writer<'_> {
    fn model(&mut self) -> Modelled<String> {
        let program = self.program;
        if program.mail_actors.is_empty() {
            return refuse("the program has no general actors");
        }
        let entry = &program.functions[program.entry];
        self.stack.push(program.entry);
        self.body(entry, entry, vec![], false)?;
        self.stack.pop();
        self.leave_main();
        let main = std::mem::take(&mut self.lines);

        let mut out = String::from("actors 1\noutputs\nrestarts 3\ncleanup limit\nfewer states\n");
        // An actor may be the first to start another kind.
        let mut done = HashSet::new();
        while let Some(actor) = (self.kinds.keys().copied()).find(|at| !done.contains(at)) {
            done.insert(actor);
            self.actor = Some(actor);
            self.actor_lines(actor, &mut out)?;
        }
        self.actor = None;
        for (at, text) in self.texts.iter().enumerate() {
            writeln!(out, "text {at} \"{}\"", escaped(text)).expect("write to a String");
        }
        out += "\nactor main serial program\nreceive __start\n";
        finish(main, &mut out);
        out += "\nmail main 0\n";
        Ok(out)
    }
    /// What the runtime does once `main` has returned: it cancels the tasks of
    /// `main`, lets the actors handle what they have accepted, and then ends one
    /// at a time, the newest first.
    fn leave_main(&mut self) {
        if self.program.functions[self.program.entry].spawns_tasks {
            self.line("cancel-tasks 0");
            self.line("await tasks 0 kept");
            self.line("hear 0 else __quiet __f");
            self.line("label __quiet");
        }
        for line in [
            "label __left",
            "await drain",
            "stop-newest __last",
            "if __last >= 0",
            "await done @__last",
            "goto __left",
            "end",
        ] {
            self.line(line);
        }
    }
    fn actor_lines(&mut self, actor: usize, out: &mut String) -> Modelled<()> {
        let program = self.program;
        let declared = &program.mail_actors[actor];
        let form = if declared.serial {
            "serial"
        } else {
            "concurrent"
        };
        write!(out, "\nactor {} {form}", declared.name).expect("write to a String");
        if let Some(mailbox) = self.kinds[&actor].mailbox {
            write!(out, " mailbox {mailbox}").expect("write to a String");
        }
        out.push_str(" started\n");

        let start = self.shape(&format!("start {actor}"));
        let (item, names) = self.named(&start, "__a")?;
        let Item::Record(arguments) = item else {
            return refuse("an actor that is started without arguments");
        };
        self.root(&program.tasks[declared.start], arguments)?;
        let starting = std::mem::take(&mut self.lines);

        let many = declared.messages.len() > 1;
        // Nobody sends it anything that this pass knows of.
        let reached = (0..declared.messages.len())
            .any(|at| self.shape(&format!("mail {actor} {at}")) != Shape::Unknown);
        if reached {
            let message = vec![
                match many {
                    true => Item::Mail(actor),
                    false => self.mail(actor, 0)?,
                },
                Item::Unusable("mail.sequence"),
                match many {
                    true => Item::Number(Number::named("__kind")),
                    false => Item::Number(Number::of(0)),
                },
            ];
            self.root(&program.tasks[declared.receive], message)?;
        }
        let receiving = std::mem::take(&mut self.lines);
        let stopping = match declared.tear_down {
            Some(hook) => {
                self.root(&program.tasks[hook], vec![])?;
                Some(std::mem::take(&mut self.lines))
            }
            None => None,
        };

        let (cells, kinds) = state_names(declared);
        for (name, kind) in cells.iter().zip(kinds) {
            if mail::is_state_array(*kind) {
                for at in 0..self.list_width(&format!("state {actor} {name}"))? {
                    writeln!(out, "list {name}_{at}").expect("write to a String");
                }
            } else {
                writeln!(out, "var {name} 0").expect("write to a String");
            }
        }
        if !starting.is_empty() || !names.is_empty() {
            *out += "starting __again";
            for name in names {
                write!(out, " {name}").expect("write to a String");
            }
            out.push('\n');
            finish(starting, out);
        }
        *out += "receive";
        if many {
            *out += " __kind";
        }
        for value in 0..self.mail_width(actor)? {
            write!(out, " __m{value}").expect("write to a String");
        }
        out.push('\n');
        finish(receiving, out);
        if let Some(stopping) = stopping {
            *out += "stopping\n";
            finish(stopping, out);
        }
        Ok(())
    }
}

fn finish(lines: Vec<String>, out: &mut String) {
    let mut depth = 1;
    for line in lines {
        if matches!(line.as_str(), "else" | "end") {
            depth -= 1;
        }
        writeln!(out, "{}{line}", "  ".repeat(depth)).expect("write to a String");
        if line.starts_with("if ") || line.starts_with("task ") || line == "else" {
            depth += 1;
        }
    }
    out.push_str("end\n");
}
