//! A model of the general actors of a checked program, for
//! `atto-model-checker --actors`. That tool runs every schedule of the model and
//! lists each text that the program can print. `docs/ACTOR_MODEL_V1.md` says what
//! is modelled.
//!
//! The model is complete or there is none: code that it cannot express is refused
//! with E_MODEL and a reason. Nothing is left out without a word, except what the
//! document lists.
use super::*;
use std::collections::BTreeMap;
use std::fmt::Write;

/// Calls inside calls. A recursive function is refused earlier.
const MAX_CALLS: usize = 64;
const MAX_LINES: usize = 20_000;

type Modelled<T> = Result<T, String>;

fn refuse<T>(what: impl std::fmt::Display) -> Modelled<T> {
    Err(error(format!("E_MODEL: {what}")))
}

/// A whole number in the model. It has no effects, so it may be written later or
/// twice, as long as nothing that it reads has changed.
#[derive(Clone, PartialEq)]
struct Number {
    text: String,
    constant: Option<i64>,
}
impl Number {
    fn of(value: i64) -> Self {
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
    fn named(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            constant: None,
        }
    }
}

#[derive(Clone, PartialEq)]
enum Piece {
    Text(String),
    Number(Number),
    Bool(Number),
    /// A whole String from a message or from state, as its place in `texts`.
    Word(Number),
}

#[derive(Clone, PartialEq)]
enum Item {
    Nothing,
    Number(Number),
    /// Only its numbers are values of the model. The words around them are fixed.
    Text(Vec<Piece>),
    Record(Vec<Item>),
    /// The message: its only value, or the fields of its class.
    Message(usize),
    /// Something that the program may hold but the model cannot use.
    Unusable(&'static str),
}

struct Instance {
    actor: usize,
    name: String,
    mailbox: Option<u32>,
    state: Vec<i64>,
}

/// One function that is being written out, by position in `stack`.
struct Frame {
    id: usize,
    locals: HashMap<usize, Item>,
    result: Option<(String, String)>,
    returned: Option<Item>,
    /// Where `continue` and `break` go.
    loops: Vec<(String, String)>,
}

/// Whose code is being written out.
#[derive(Clone, Copy, PartialEq)]
enum Of {
    Main,
    /// The start hook of an instance. It runs while the model is made.
    Start(usize),
    /// The same hook after a failure. It must leave the kept state alone.
    Restart(usize),
    Receive(usize),
}

struct Writer<'a> {
    program: &'a Program,
    of: Of,
    instances: Vec<Instance>,
    lines: Vec<String>,
    frames: Vec<Frame>,
    /// The functions around this code, to notice recursion.
    stack: Vec<usize>,
    names: usize,
    /// The Strings that are values of the model. The first is empty.
    texts: Vec<String>,
    /// Locals that do not keep their first constant, found by an earlier pass.
    varying: HashSet<String>,
    again: bool,
}

fn returns(code: &[Instruction]) -> bool {
    code.iter().any(|instruction| match instruction {
        Instruction::Return(_) => true,
        Instruction::If(_, a, b) | Instruction::Try(a, _, b) => returns(a) || returns(b),
        Instruction::Protect(a, _, _, b, _) => returns(a) || returns(b),
        Instruction::For(a, _, b, c, _) => returns(a) || returns(b) || returns(c),
        Instruction::ForEach(_, _, _, _, a) | Instruction::Loop(a, _) => returns(a),
        _ => false,
    })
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
        Value::Cli(op, _) => format!("the operation {op:?}"),
        Value::Process(op) => format!("the process value {op:?}"),
        Value::Http(..) | Value::HttpServe(..) => "HTTP".into(),
        Value::InterfaceCall(..) | Value::InterfaceCast(_) => "a call through an interface".into(),
        Value::SuspCall(..) | Value::HeldAwait(..) => "a call of a suspending function".into(),
        Value::TaskSpawn(..) | Value::TaskSpawnV2(..) | Value::TaskSpawnV3(..) => "a task".into(),
        Value::TrapAwait(..) | Value::TrapCall(..) | Value::TrapFlat(..) => "trap!".into(),
        Value::Sum(..) | Value::SumTest(..) | Value::SumUnwrap(..) | Value::SumUnwrapOr(..) => {
            "an Option or Result".into()
        }
        Value::ProductIndex(..) => "an enum with fields".into(),
        Value::ArrayNew(_)
        | Value::ArrayView(_)
        | Value::Viewed(_)
        | Value::ArraySize(_)
        | Value::ArrayGet(..)
        | Value::ArrayGetCopy(..)
        | Value::ArrayAdd(..)
        | Value::ArraySet(..)
        | Value::FlatArrayAdd(..)
        | Value::FlatArraySet(..)
        | Value::ArrayPop(..)
        | Value::Row(..) => "an array".into(),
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
        | Value::TextSplit(..)
        | Value::TextField(..) => "the contents of a String".into(),
        _ => "a value".into(),
    }
}

impl<'a> Writer<'a> {
    fn new(program: &'a Program, varying: HashSet<String>) -> Self {
        Self {
            program,
            of: Of::Main,
            instances: vec![],
            lines: vec![],
            frames: vec![],
            stack: vec![],
            names: 0,
            texts: vec![String::new()],
            varying,
            again: false,
        }
    }
    fn line(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
    }
    fn fresh(&mut self, kind: &str) -> String {
        self.names += 1;
        format!("__{kind}{}", self.names)
    }
    fn frame(&mut self) -> &mut Frame {
        self.frames.last_mut().expect("code is inside a function")
    }
    fn receiving(&self) -> Option<usize> {
        match self.of {
            Of::Receive(instance) | Of::Start(instance) | Of::Restart(instance) => Some(instance),
            Of::Main => None,
        }
    }

    // ---- locals ----

    /// Writes `value` to the variables of `name` and gives back how to read them.
    fn store(&mut self, name: &str, value: Item) -> Modelled<Item> {
        Ok(match value {
            Item::Number(number) => Item::Number(self.store_number(name, number)),
            Item::Text(pieces) if self.varying.contains(name) => {
                let number = self.as_number(Item::Text(pieces))?;
                Item::Number(self.store_number(name, number))
            }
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
            other => other,
        })
    }
    fn store_number(&mut self, name: &str, number: Number) -> Number {
        if number.constant.is_some() && !self.varying.contains(name) {
            return number;
        }
        self.line(format!("let {name} {}", number.text));
        Number::named(name)
    }
    fn assign(&mut self, local: usize, value: Item) -> Modelled<()> {
        let name = format!("__{}_{local}", self.frame().id);
        let stored = self.store(&name, value)?;
        match self.frame().locals.insert(local, stored.clone()) {
            Some(before) if before != stored => self.differs(&name, &before, &stored),
            _ => Ok(()),
        }
    }
    /// Two assignments of one local. A number that was taken for a constant gets
    /// a variable in the next pass.
    fn differs(&mut self, name: &str, before: &Item, after: &Item) -> Modelled<()> {
        match (before, after) {
            (Item::Number(a), Item::Number(b)) => {
                if a != b {
                    self.varying.insert(name.into());
                    self.again = true;
                }
                Ok(())
            }
            (Item::Record(a), Item::Record(b)) if a.len() == b.len() => {
                for (i, (a, b)) in a.iter().zip(b).enumerate() {
                    self.differs(&format!("{name}_{i}"), a, b)?;
                }
                Ok(())
            }
            // From now on its place in the table. A String that is put together has
            // none and is refused then.
            (Item::Text(_) | Item::Number(_), Item::Text(_) | Item::Number(_)) => {
                self.varying.insert(name.into());
                self.again = true;
                Ok(())
            }
            _ => refuse("a local whose contents differ from path to path"),
        }
    }

    // ---- values ----

    /// The operands from left to right. Each keeps the value it had, also when
    /// one after it has an effect.
    fn operands(&mut self, values: &[&Value]) -> Modelled<Vec<Item>> {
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
    fn number(&mut self, value: &Value) -> Modelled<Number> {
        let item = self.value(value)?;
        self.as_number(item)
    }
    fn as_number(&mut self, item: Item) -> Modelled<Number> {
        match item {
            Item::Number(number) => Ok(number),
            Item::Message(_) => Ok(Number::named("__m0")),
            Item::Unusable(what) => refuse(what),
            Item::Text(pieces) => match pieces.as_slice() {
                [Piece::Word(number)] => Ok(number.clone()),
                [Piece::Text(text)] => {
                    let known = self.texts.iter().position(|known| known == text);
                    let at = known.unwrap_or_else(|| {
                        self.texts.push(text.clone());
                        self.texts.len() - 1
                    });
                    Ok(Number::of(at as i64))
                }
                _ => refuse("a String that is put together and then kept, sent or compared"),
            },
            Item::Record(_) => refuse("an object used as a value"),
            Item::Nothing => refuse("nothing used as a value"),
        }
    }
    fn text(&mut self, value: &Value) -> Modelled<Vec<Piece>> {
        match self.value(value)? {
            Item::Text(pieces) => Ok(pieces),
            Item::Number(number) => Ok(vec![match number.constant {
                Some(at) => Piece::Text(self.texts[at as usize].clone()),
                None => Piece::Word(number),
            }]),
            Item::Message(_) => Ok(vec![Piece::Word(Number::named("__m0"))]),
            Item::Unusable(what) => refuse(what),
            Item::Record(_) | Item::Nothing => refuse("an object used as a String"),
        }
    }

    fn value(&mut self, value: &Value) -> Modelled<Item> {
        Ok(match value {
            Value::Int(value) => Item::Number(Number::of(*value)),
            Value::Text(text) => Item::Text(vec![Piece::Text(text.clone())]),
            Value::Local(local) => match self.frame().locals.get(local) {
                Some(item) => item.clone(),
                None => return refuse("a local that is read before it is set"),
            },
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
                let name = self.fresh("t");
                self.varying.insert(name.clone());
                self.branch(
                    condition,
                    |this| {
                        let item = this.value(yes)?;
                        this.choice(&name, item)?;
                        Ok(false)
                    },
                    |this| {
                        let item = this.value(no)?;
                        this.choice(&name, item)?;
                        Ok(false)
                    },
                )?;
                Item::Number(Number::named(name))
            }
            Value::New(_, _, fields) | Value::Product(_, fields) => {
                Item::Record(self.operands(&fields.iter().collect::<Vec<_>>())?)
            }
            Value::Field(_, field, object) => match self.value(object)? {
                Item::Record(mut fields) if *field < fields.len() => fields.swap_remove(*field),
                Item::Message(width) if *field < width => {
                    Item::Number(Number::named(format!("__m{field}")))
                }
                Item::Unusable(what) => return refuse(what),
                _ => return refuse("a field of an object that the model does not have"),
            },
            Value::ProductIndex(_, _, object, field) => {
                let Value::Int(field) = **field else {
                    return refuse("a field that is chosen at run time");
                };
                let field = field as usize;
                match self.value(object)? {
                    Item::Record(mut fields) if field < fields.len() => fields.swap_remove(field),
                    Item::Message(width) if field < width => {
                        Item::Number(Number::named(format!("__m{field}")))
                    }
                    Item::Unusable(what) => return refuse(what),
                    _ => return refuse("a field of an enum that the model does not have"),
                }
            }
            Value::Call(function, arguments) => {
                let arguments = self.operands(&arguments.iter().collect::<Vec<_>>())?;
                let program = self.program;
                self.inline(*function, &program.functions[*function], arguments)?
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
                if !to_stderr {
                    self.print(pieces);
                }
                Item::Nothing
            }
            Value::ToText(ty, operand) => match ty {
                Ty::Text => Item::Text(self.text(operand)?),
                Ty::Int => Item::Text(vec![Piece::Number(self.number(operand)?)]),
                Ty::Bool => Item::Text(vec![Piece::Bool(self.number(operand)?)]),
                _ => return refuse("a String made from a value that is not an int or bool"),
            },
            Value::Await(_, future) => {
                // Evaluated in the step that the `await` ends.
                let before = self.lines.len();
                let item = self.value(future)?;
                let name = self.fresh("t");
                let item = self.store(&name, item)?;
                // `done` is an await already.
                let last = self.lines[before..].last();
                if !last.is_some_and(|line| line.starts_with("done @")) {
                    self.line("await");
                }
                item
            }
            Value::StateGuard(body, result)
            | Value::ActorInline(body, result)
            | Value::Block(body, result) => {
                // A failure leaves the enclosing code, and nothing else can.
                if self.code(body)? {
                    return Ok(Item::Unusable("the value of code that always fails"));
                }
                self.value(result)?
            }
            Value::Cli(op, arguments) => self.operation(*op, arguments)?,
            other => return refuse(kind(other)),
        })
    }
    fn choice(&mut self, name: &str, item: Item) -> Modelled<()> {
        let number = self.as_number(item)?;
        self.line(format!("let {name} {}", number.text));
        Ok(())
    }
    fn print(&mut self, pieces: Vec<Piece>) {
        let mut out: Vec<String> = vec![];
        let mut words = String::new();
        let close = |words: &mut String, out: &mut Vec<String>| {
            if !words.is_empty() {
                out.push(format!("\"{}\"", std::mem::take(words)));
            }
        };
        for piece in pieces {
            match piece {
                Piece::Text(text) => words.push_str(&escaped(&text)),
                Piece::Word(number) => {
                    close(&mut words, &mut out);
                    out.push(format!("text {}", number.text));
                }
                Piece::Number(number) => {
                    close(&mut words, &mut out);
                    out.push(number.text);
                }
                Piece::Bool(number) => {
                    close(&mut words, &mut out);
                    out.push(format!("bool {}", number.text));
                }
            }
        }
        close(&mut words, &mut out);
        if !out.is_empty() {
            self.line(format!("print {}", out.join(", ")));
        }
    }
    fn binary(&mut self, op: Binary, left: &Value, right: &Value) -> Modelled<Item> {
        if op == Binary::Concat {
            let mut a = self.text(left)?;
            let before = self.lines.len();
            let b = self.text(right)?;
            if self.lines.len() > before {
                let after = self.lines.split_off(before);
                let name = self.fresh("t");
                let Item::Text(kept) = self.store(&name, Item::Text(a))? else {
                    return refuse("a String that changes");
                };
                a = kept;
                self.lines.extend(after);
            }
            a.extend(b);
            return Ok(Item::Text(a));
        }
        if matches!(op, Binary::And | Binary::Or) {
            return self.logical(op == Binary::And, left, right);
        }
        let mut items = self.operands(&[left, right])?.into_iter();
        let a = self.as_number(items.next().expect("left"))?;
        let b = self.as_number(items.next().expect("right"))?;
        let sign = match op {
            Binary::Add => "+",
            Binary::Sub => "-",
            Binary::Mul => "*",
            Binary::Rem => "%",
            Binary::Mod => {
                let Some(1..) = b.constant else {
                    return refuse("mod by a number that is not a positive constant");
                };
                let text = format!("((({0} % {1}) + {1}) % {1})", a.text, b.text);
                return Ok(Item::Number(Number::named(text)));
            }
            Binary::Eq | Binary::TextEq => "==",
            Binary::Ne | Binary::TextNe => "!=",
            Binary::Lt => "<",
            Binary::Le => "<=",
            Binary::Gt => ">",
            Binary::Ge => ">=",
            Binary::Double(_) => return refuse("double"),
            _ => return refuse("division, shifts and bit operations"),
        };
        if let (Some(a), Some(b)) = (a.constant, b.constant) {
            let value = match op {
                Binary::Add => a.checked_add(b),
                Binary::Sub => a.checked_sub(b),
                Binary::Mul => a.checked_mul(b),
                Binary::Rem => a.checked_rem(b),
                Binary::Eq | Binary::TextEq => Some((a == b) as i64),
                Binary::Ne | Binary::TextNe => Some((a != b) as i64),
                Binary::Lt => Some((a < b) as i64),
                Binary::Le => Some((a <= b) as i64),
                Binary::Gt => Some((a > b) as i64),
                _ => Some((a >= b) as i64),
            };
            if let Some(value) = value {
                return Ok(Item::Number(Number::of(value)));
            }
        }
        let text = format!("({} {sign} {})", a.text, b.text);
        Ok(Item::Number(Number::named(text)))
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
    fn operation(&mut self, op: CliOp, arguments: &[Value]) -> Modelled<Item> {
        match op {
            CliOp::MailStateGet(cell) => {
                let Some(instance) = self.receiving() else {
                    return refuse("state outside an actor");
                };
                if let Of::Restart(_) = self.of {
                    return refuse("a start hook that reads the state after a restart");
                }
                Ok(Item::Number(if let Of::Start(_) = self.of {
                    Number::of(self.instances[instance].state[cell])
                } else {
                    Number::named(self.cell(self.instances[instance].actor, cell)?)
                }))
            }
            CliOp::MailStateSet(cell) => {
                let item = self.value(&arguments[0])?;
                let number = self.as_number(item)?;
                match self.of {
                    Of::Start(instance) => {
                        let Some(value) = number.constant else {
                            return refuse("a start hook that computes its state");
                        };
                        self.instances[instance].state[cell] = value;
                    }
                    Of::Receive(instance) => {
                        let cell = self.cell(self.instances[instance].actor, cell)?;
                        self.line(format!("set {cell} {}", number.text));
                    }
                    Of::Restart(_) => {
                        return refuse("a start hook that changes the state after a restart");
                    }
                    Of::Main => return refuse("state outside an actor"),
                }
                Ok(Item::Nothing)
            }
            CliOp::MailRestarted => {
                let restarted = matches!(self.of, Of::Restart(_));
                Ok(Item::Number(Number::of(restarted as i64)))
            }
            CliOp::ActorStop | CliOp::ActorAwaitDone => {
                if self.of != Of::Main {
                    return refuse("an actor that stops or waits for another actor");
                }
                let Some(instance) = self.number(&arguments[0])?.constant else {
                    return refuse("stopping or waiting for an actor that is chosen at run time");
                };
                let stop = op == CliOp::ActorStop;
                self.line(format!(
                    "{} @{instance}",
                    if stop { "stop" } else { "done" }
                ));
                Ok(Item::Nothing)
            }
            CliOp::MailSpawn(actor, _, _, mailbox) => {
                let arguments = self.operands(&arguments.iter().collect::<Vec<_>>())?;
                self.spawn(actor, mailbox, arguments)
            }
            CliOp::ActorAwaitSpawn => self.value(&arguments[0]),
            CliOp::MailSend(actor, ordinal, ..) => {
                let items = self.operands(&[&arguments[0], &arguments[1]])?;
                self.send(actor, ordinal, items)?;
                Ok(Item::Unusable("the result of a send"))
            }
            CliOp::Nio(NioOp::Sleep) => {
                self.value(&arguments[0])?;
                Ok(Item::Nothing)
            }
            other => refuse(kind(&Value::Cli(other, vec![]))),
        }
    }
    /// The name of a state field. Arrays have no place in the model.
    fn cell(&self, actor: usize, cell: usize) -> Modelled<String> {
        let (names, kinds) = state_names(&self.program.mail_actors[actor]);
        match kinds.get(cell) {
            Some(1..=3) => Ok(names[cell].clone()),
            _ => refuse("an array"),
        }
    }

    // ---- actors ----

    fn spawn(
        &mut self,
        actor: usize,
        mailbox: Option<u32>,
        arguments: Vec<Item>,
    ) -> Modelled<Item> {
        if self.of != Of::Main {
            return refuse("an actor that starts another actor");
        }
        if self.frames.iter().any(|frame| !frame.loops.is_empty()) {
            return refuse("an actor that is started in a loop");
        }
        let declared = &self.program.mail_actors[actor];
        if declared.hosted {
            return refuse("a durable actor, or one with outputs for the host");
        }
        let instance = self.instances.len();
        self.instances.push(Instance {
            actor,
            name: declared.name.clone(),
            mailbox,
            state: vec![0; declared.state_kinds.len()],
        });
        for of in [Of::Start(instance), Of::Restart(instance)] {
            let before = self.lines.len();
            let outer = std::mem::replace(&mut self.of, of);
            let program = self.program;
            let hook = self.inline_task(&program.tasks[declared.start], arguments.clone());
            self.of = outer;
            hook?;
            // What is left of a `return` in the middle does nothing.
            let lines = self.lines.split_off(before);
            let nothing = |line: &String| line.starts_with("goto ") || line.starts_with("label ");
            if !lines.iter().all(nothing) {
                return refuse("a start hook that does more than set its state from constants");
            }
        }
        // The name as the number that stands for the reference.
        Ok(Item::Number(Number::of(instance as i64)))
    }
    fn send(&mut self, actor: usize, ordinal: usize, items: Vec<Item>) -> Modelled<()> {
        let mut items = items.into_iter();
        let target = self.as_number(items.next().expect("target"))?;
        let program = self.program;
        let to = &program.mail_actors[actor];
        let width = message_width(to)?;
        let mut values = match items.next().expect("message") {
            Item::Record(fields) => fields
                .into_iter()
                .map(|field| self.as_number(field))
                .collect::<Modelled<Vec<_>>>()?,
            Item::Message(_) => return refuse("a message that is passed on as a whole"),
            one => vec![self.as_number(one)?],
        };
        values.resize(width, Number::of(0));
        let mut all: Vec<String> = values.into_iter().map(|value| value.text).collect();
        if to.messages.len() > 1 {
            all.insert(0, ordinal.to_string());
        }
        let all = all.join(", ");
        // Instances are named after all of `main` is known.
        if let Some(instance) = target.constant {
            self.line(format!("send @{instance} {all}"));
        } else {
            self.line(format!("dispatch {actor} {} | {all}", target.text));
        }
        if self.of == Of::Main {
            // `main` is not an actor: its mail arrives at once.
            self.line("await");
        }
        Ok(())
    }

    // ---- statements ----

    fn branch(
        &mut self,
        condition: Number,
        yes: impl FnOnce(&mut Self) -> Modelled<bool>,
        no: impl FnOnce(&mut Self) -> Modelled<bool>,
    ) -> Modelled<bool> {
        match condition.constant {
            Some(0) => no(self),
            Some(_) => yes(self),
            None => {
                self.line(format!("if {}", condition.text));
                let yes = yes(self)?;
                self.line("else");
                let no = no(self)?;
                self.line("end");
                Ok(yes && no)
            }
        }
    }
    /// Whether the code never reaches its end. What follows such code is left out.
    fn code(&mut self, code: &[Instruction]) -> Modelled<bool> {
        for instruction in code {
            if self.lines.len() > MAX_LINES {
                return refuse("the model is too long");
            }
            if self.instruction(instruction)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
    fn instruction(&mut self, instruction: &Instruction) -> Modelled<bool> {
        match instruction {
            Instruction::Cover(_) => {}
            Instruction::Let(local, value) | Instruction::Set(local, value) => {
                let item = self.value(value)?;
                self.assign(*local, item)?;
            }
            Instruction::Eval(value) => {
                // Unused, but it can still fail.
                if let Item::Number(number) = self.value(value)?
                    && number.constant.is_none()
                {
                    let name = self.fresh("t");
                    self.line(format!("let {name} {}", number.text));
                }
            }
            Instruction::If(condition, yes, no) => {
                let condition = self.number(condition)?;
                return self.branch(condition, |this| this.code(yes), |this| this.code(no));
            }
            Instruction::For(init, condition, step, body, _) => {
                self.code(init)?;
                self.repeat(Some(condition), step, body)?;
            }
            Instruction::Loop(body, _) => self.repeat(None, &[], body)?,
            Instruction::Break | Instruction::Continue => {
                let Some((next, done)) = self.frame().loops.last().cloned() else {
                    return refuse("break outside a loop");
                };
                let breaks = matches!(instruction, Instruction::Break);
                self.line(format!("goto {}", if breaks { done } else { next }));
                return Ok(true);
            }
            Instruction::Return(value) => {
                let item = match value {
                    Some(value) => self.value(value)?,
                    None => Item::Nothing,
                };
                let Some((name, end)) = self.frame().result.clone() else {
                    return refuse("return outside a function");
                };
                self.varying.insert(name.clone());
                let stored = self.store(&name, item)?;
                match self.frame().returned.replace(stored.clone()) {
                    Some(before) if before != stored => self.differs(&name, &before, &stored)?,
                    _ => {}
                }
                self.line(format!("goto {end}"));
                return Ok(true);
            }
            Instruction::Panic(_) | Instruction::Throw(_) | Instruction::Raise(_) => {
                if self.of == Of::Main {
                    return refuse("main can fail");
                }
                self.line("fail");
                return Ok(true);
            }
            Instruction::SetField(..) => return refuse("changing an object"),
            Instruction::DropArray(_) | Instruction::ForEach(..) => return refuse("an array"),
            Instruction::Try(..) => return refuse("catching an error"),
            Instruction::Protect(..) => return refuse("defer or finally"),
        }
        Ok(false)
    }
    fn repeat(
        &mut self,
        condition: Option<&Value>,
        step: &[Instruction],
        body: &[Instruction],
    ) -> Modelled<()> {
        let (top, next, done) = (self.fresh("top"), self.fresh("next"), self.fresh("done"));
        self.frame().loops.push((next.clone(), done.clone()));
        self.line(format!("label {top}"));
        if let Some(condition) = condition {
            let condition = self.number(condition)?;
            let done = format!("goto {done}");
            self.branch(
                condition,
                |_| Ok(false),
                |this| {
                    this.line(done);
                    Ok(true)
                },
            )?;
        }
        self.code(body)?;
        self.line(format!("label {next}"));
        self.code(step)?;
        self.line(format!("goto {top}"));
        self.line(format!("label {done}"));
        self.frame().loops.pop();
        Ok(())
    }

    // ---- functions ----

    fn inline(
        &mut self,
        index: usize,
        function: &Function,
        arguments: Vec<Item>,
    ) -> Modelled<Item> {
        if self.stack.contains(&index) {
            return refuse("a recursive function");
        }
        if function.suspends {
            return refuse("a call of a suspending function");
        }
        self.stack.push(index);
        let result = self.body(function, arguments.into_iter().enumerate().collect());
        self.stack.pop();
        result
    }
    fn inline_task(&mut self, task: &TaskSignature, arguments: Vec<Item>) -> Modelled<Item> {
        let locals = task.captures.iter().map(|capture| capture.0);
        self.body(&task.function, locals.zip(arguments).collect())
    }
    fn body(&mut self, function: &Function, arguments: Vec<(usize, Item)>) -> Modelled<Item> {
        if self.frames.len() >= MAX_CALLS {
            return refuse("too many calls inside calls");
        }
        self.names += 1;
        let id = self.names;
        self.frames.push(Frame {
            id,
            locals: HashMap::new(),
            result: None,
            returned: None,
            loops: vec![],
        });
        for (local, item) in arguments {
            self.assign(local, item)?;
        }
        // One return at the end needs no jump.
        let item = match function.body.split_last() {
            Some((Instruction::Return(value), before)) if !returns(before) => {
                match value {
                    _ if self.code(before)? => {
                        Item::Unusable("the value of code that always fails")
                    }
                    Some(value) => {
                        // It may read locals that a second call would overwrite.
                        let item = self.value(value)?;
                        let name = self.fresh("r");
                        self.store(&name, item)?
                    }
                    None => Item::Nothing,
                }
            }
            _ => {
                let end = self.fresh("end");
                self.frame().result = Some((format!("__r{id}"), end.clone()));
                self.code(&function.body)?;
                self.line(format!("label {end}"));
                self.frame().returned.take().unwrap_or(Item::Nothing)
            }
        };
        self.frames.pop();
        Ok(item)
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

/// The most values that one message of the actor has.
fn message_width(actor: &MailActorProgram) -> Modelled<usize> {
    let mut width = 1;
    for layout in &actor.messages {
        let root = &layout.nodes[layout.root as usize];
        width = width.max(root.child_count as usize);
    }
    Ok(width)
}

pub(crate) fn actor_model(program: &Program) -> Result<String, String> {
    let mut varying = HashSet::new();
    // Each pass turns at least one supposed constant into a variable.
    loop {
        let mut writer = Writer::new(program, varying);
        let model = writer.model()?;
        if !writer.again {
            return Ok(model);
        }
        varying = writer.varying;
    }
}

impl Writer<'_> {
    fn model(&mut self) -> Modelled<String> {
        let program = self.program;
        if program.mail_actors.is_empty() {
            return refuse("the program has no general actors");
        }
        self.inline_entry()?;
        // After `main`, everything accepted is handled and then the actors end one
        // at a time, the newest first. Only their stop hooks can show that.
        let hook = |at: &Instance| program.mail_actors[at.actor].tear_down;
        if self.instances.iter().any(|at| hook(at).is_some()) {
            for instance in (0..self.instances.len()).rev() {
                self.line("drain");
                self.line(format!("stop @{instance}"));
                self.line(format!("done @{instance}"));
            }
        }
        let main = std::mem::take(&mut self.lines);
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for instance in &self.instances {
            *counts
                .entry(&program.mail_actors[instance.actor].name)
                .or_default() += 1;
        }
        let mut next: BTreeMap<String, usize> = BTreeMap::new();
        let single: Vec<bool> = (self.instances.iter())
            .map(|instance| counts[instance.name.as_str()] == 1)
            .collect();
        for (instance, single) in self.instances.iter_mut().zip(single) {
            let count = next.entry(instance.name.clone()).or_default();
            *count += 1;
            if !single {
                write!(instance.name, "_{count}").expect("write to a String");
            }
        }
        let mut out = String::from("actors 1\noutputs\nrestarts 3\n");
        for index in 0..self.instances.len() {
            let Instance { actor, mailbox, .. } = self.instances[index];
            let declared = &program.mail_actors[actor];
            self.of = Of::Receive(index);
            let width = message_width(declared)?;
            let many = declared.messages.len() > 1;
            let task = &program.tasks[declared.receive];
            let whole =
                |layout: &ActorValueLayout| layout.nodes[layout.root as usize].child_count == 0;
            let message = vec![
                match declared.messages.as_slice() {
                    [one] if whole(one) => Item::Number(Number::named("__m0")),
                    _ => Item::Message(width),
                },
                Item::Unusable("mail.sequence"),
                match many {
                    true => Item::Number(Number::named("__kind")),
                    false => Item::Number(Number::of(0)),
                },
            ];
            self.inline_task(task, message)?;
            let instance = &self.instances[index];
            let form = if declared.serial {
                "serial"
            } else {
                "concurrent"
            };
            write!(out, "\nactor {} {form}", instance.name).expect("write to a String");
            if let Some(mailbox) = mailbox {
                write!(out, " mailbox {mailbox}").expect("write to a String");
            }
            out.push('\n');
            let (names, kinds) = state_names(declared);
            for ((name, kind), value) in names.iter().zip(kinds).zip(&instance.state) {
                if matches!(kind, 1..=3) {
                    writeln!(out, "var {name} {value}").expect("write to a String");
                }
            }
            out += "receive";
            if many {
                out += " __kind";
            }
            for value in 0..width {
                write!(out, " __m{value}").expect("write to a String");
            }
            out.push('\n');
            let lines = std::mem::take(&mut self.lines);
            self.finish(lines, &mut out);
            if let Some(hook) = declared.tear_down {
                self.inline_task(&program.tasks[hook], vec![])?;
                out += "stopping\n";
                let lines = std::mem::take(&mut self.lines);
                self.finish(lines, &mut out);
            }
        }
        for (at, text) in self.texts.iter().enumerate() {
            writeln!(out, "text {at} \"{}\"", escaped(text)).expect("write to a String");
        }
        out += "\nactor main serial\nreceive __start\n";
        self.finish(main, &mut out);
        out += "\nmail main 0\n";
        Ok(out)
    }
    fn inline_entry(&mut self) -> Modelled<Item> {
        let program = self.program;
        let entry = &program.functions[program.entry];
        self.stack.push(program.entry);
        let result = self.body(entry, vec![]);
        self.stack.pop();
        result
    }
    /// Names the targets of the sends, now that every actor is known.
    fn finish(&self, lines: Vec<String>, out: &mut String) {
        let mut depth = 1;
        for line in lines {
            if matches!(line.as_str(), "else" | "end") {
                depth -= 1;
            }
            let indent = "  ".repeat(depth);
            if let Some(send) = line.strip_prefix("send @") {
                let (instance, values) = send.split_once(' ').expect("send line");
                let instance: usize = instance.parse().expect("instance");
                let name = &self.instances[instance].name;
                writeln!(out, "{indent}send {name} {values}").expect("write to a String");
            } else if let Some((word @ ("stop" | "done"), instance)) = line.split_once(" @") {
                let instance: usize = instance.parse().expect("instance");
                let name = &self.instances[instance].name;
                writeln!(out, "{indent}{word} {name}").expect("write to a String");
            } else if let Some(send) = line.strip_prefix("dispatch ") {
                let (actor, rest) = send.split_once(' ').expect("dispatch line");
                let (target, values) = rest.split_once(" | ").expect("dispatch line");
                let actor: usize = actor.parse().expect("actor");
                for (index, instance) in self.instances.iter().enumerate() {
                    if instance.actor == actor {
                        let name = &instance.name;
                        writeln!(
                            out,
                            "{indent}if {target} == {index}\n{indent}  send {name} {values}\n{indent}end"
                        )
                        .expect("write to a String");
                    }
                }
            } else {
                writeln!(out, "{indent}{line}").expect("write to a String");
            }
            if line.starts_with("if ") || line == "else" {
                depth += 1;
            }
        }
        out.push_str("end\n");
    }
}
