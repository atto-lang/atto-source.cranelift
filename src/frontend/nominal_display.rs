//! The text that `stdio` and the output endpoints write for a value: `[1, 2]`,
//! `(1, x)`, `Some(1)`, `None`, `Ok([1])` and `Err(Error{message=boom})`, as in
//! the Java compiler. A string is written as it is, also inside another value. An
//! object is written by its own `to_string()`, or else as `Box{n=7}`.
//!
//! The checker leaves `Value::ToText(ty, value)`. After it, `resolve` adds one
//! function for each such type and calls it. The function only borrows its value.
use super::errors::ErrorText;
use super::*;

/// The interface that marks a class as not to be written. Every program has it.
pub(super) const UNWRITTEN: &str = "NonSerializable";
const TO_STRING: &str = "to_string";
/// A value inside more values than this is not written, as in the Java compiler. So
/// an object that holds itself ends as well.
const MAX_DEPTH: i64 = 64;

/// One function: the text of a value, or of the array elements from one index up
/// to another. That one halves its range, so a long array copies little text. The
/// last parameter of both is the number of values around this one.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Whole(Ty),
    Elements(Ty),
}

impl Declarations {
    /// The `to_string()` that a class declares.
    fn own_text(&self, class: usize) -> Option<usize> {
        let index = *self.method_names.get(&(class, TO_STRING.into(), 0))?;
        self.functions[index].instance_receiver.then_some(index)
    }
    /// The name as written, without the type arguments of a copy.
    fn class_text(&self, class: usize) -> String {
        let name = &self.classes[class].name;
        name.split(['<', '$']).next().unwrap_or(name).into()
    }
    /// The classes that a value of this interface can have.
    fn implementers(&self, interface: usize) -> Vec<usize> {
        let all = self.implements.iter();
        let mut classes: Vec<_> = all
            .filter(|(_, known)| *known == interface)
            .map(|(class, _)| *class)
            .collect();
        classes.sort_unstable();
        classes
    }
    /// The types of the values that are written as a part of this one, or why it has
    /// no text.
    fn shown_parts(&self, ty: Ty) -> Result<Vec<Ty>, String> {
        let none = |what: &str| Err(error(format!("E_DISPLAY: cannot write {what}")));
        Ok(match ty {
            Ty::Int | Ty::Double | Ty::Bool | Ty::Text | Ty::Enum(_) => vec![],
            Ty::Error | Ty::ErrorClass(_) | Ty::IoError | Ty::DbError | Ty::SendError => vec![],
            Ty::Array(id) => vec![self.array_element(id)],
            Ty::Option(id) => vec![self.option_types.borrow()[id]],
            Ty::Result(id) => {
                let (ok, err) = self.result_types.borrow()[id];
                let parts = [ok, err].into_iter();
                parts.filter(|ty| *ty != Ty::Void).collect()
            }
            Ty::Product(id) | Ty::OwningProduct(id) => self.product_types.borrow()[id].clone(),
            Ty::Data(id) | Ty::Owning(id) => self.enum_fields(id).collect(),
            Ty::Class(class) | Ty::Shared(class) => {
                if self.implements.contains(&(class, self.unwritten)) {
                    return Err(error(format!(
                        "E_NON_SERIALIZABLE: cannot write {}, which is marked {UNWRITTEN}",
                        self.classes[class].name
                    )));
                }
                if self.own_text(class).is_some() {
                    return Ok(vec![]);
                }
                let fields = self.classes[class].fields.iter();
                fields.map(|field| field.ty).collect()
            }
            Ty::Interface(id) => self.implementers(id).into_iter().map(Ty::Class).collect(),
            Ty::Void => return none("nothing"),
            Ty::Future(_) | Ty::TaskFuture(_) | Ty::CallFuture(_) => {
                return none("a Future; write `await` before it");
            }
            Ty::Function(_) | Ty::Worker(_) => return none("a function"),
            Ty::Channel(_) => return none("a channel"),
            Ty::ActorRef(_) => return none("a reference to an actor"),
            _ => return none("a value of this type"),
        })
    }
    /// Whether `value.to_string()` is the text that `println` writes. A class or an
    /// interface may declare its own.
    pub(super) fn default_text(&self, ty: Ty) -> bool {
        match ty {
            Ty::Class(class) | Ty::Shared(class) => self.own_text(class).is_none(),
            Ty::Interface(id) => !self.interfaces[id]
                .methods
                .contains_key(&(TO_STRING.into(), 0)),
            Ty::Array(_) | Ty::Option(_) | Ty::Result(_) => true,
            Ty::Product(_) | Ty::OwningProduct(_) => true,
            Ty::Enum(_) | Ty::Data(_) | Ty::Owning(_) => true,
            Ty::Error | Ty::ErrorClass(_) | Ty::IoError | Ty::DbError | Ty::SendError => true,
            _ => false,
        }
    }
}

impl Checker<'_> {
    /// The argument of an output call as text. It keeps its owner.
    pub(super) fn displayed(&mut self, scope: &mut Scope, arg: &Expr) -> Result<Value, String> {
        let value = self.expression(scope, arg)?;
        Ok(self.scalar_text(value)?.value)
    }
    /// The text of a value that is not a scalar.
    pub(super) fn whole_text(&mut self, value: TypedValue) -> Result<TypedValue, String> {
        let ty = value.ty;
        let mut all = vec![ty];
        let mut at = 0;
        while let Some(ty) = all.get(at).copied() {
            at += 1;
            for part in self.declarations.shown_parts(ty)? {
                if !all.contains(&part) {
                    all.push(part);
                }
            }
            match ty {
                Ty::Class(class) | Ty::Shared(class) => {
                    if let Some(index) = self.declarations.own_text(class) {
                        self.calls_own_text(index, class, value.root == Some(RECEIVER))?;
                    }
                }
                Ty::Interface(_) => self.uses_dispatch = true,
                _ => {}
            }
        }
        self.uses_text = true;
        self.uses_arrays = true;
        // A part may be a double.
        self.uses_double_text = true;
        let value = Value::ToText(ty, Box::new(value.expect(ty, false)?));
        Ok(TypedValue::plain(Ty::Text, value))
    }
    /// The function is the `to_string()` of a class, which may be one inside the
    /// receiver of this method.
    fn calls_own_text(&mut self, index: usize, class: usize, own: bool) -> Result<(), String> {
        let name = &self.declarations.classes[class].name;
        let method = &self.declarations.functions[index];
        let wrong = |why: &str| {
            let text = format!("E_DISPLAY: {name}.{TO_STRING}() {why}");
            Err(error(text))
        };
        if method.result != Ty::Text {
            return wrong("does not return a String");
        }
        if method.suspends {
            return wrong("may wait, so it cannot write the object");
        }
        if self.signature.owner != Some(class) && !self.opens_function(index) {
            return wrong("is private; write `pub` before it");
        }
        // The first reading of the bodies finds out what each receiver needs.
        if self.receiver_effects.is_none()
            && !matches!(method.params[RECEIVER].loan, Loan::Borrow | Loan::Default)
        {
            return wrong("changes the object");
        }
        self.declarations.uses_method(index);
        if own
            && method.implicit_receiver
            && let Some(effects) = &mut self.receiver_effects
        {
            effects.calls.insert(index);
        }
        Ok(())
    }
}

fn text(value: &str) -> Value {
    Value::Text(value.into())
}
fn int(value: i64) -> Value {
    Value::Int(value)
}
fn operation(op: Binary, left: Value, right: Value) -> Value {
    Value::Binary(op, Box::new(left), Box::new(right))
}
fn joined(parts: Vec<Value>) -> Value {
    parts
        .into_iter()
        .reduce(|left, right| operation(Binary::Concat, left, right))
        .unwrap_or_else(|| text(""))
}
fn choose(test: Value, yes: Value, no: Value) -> Value {
    Value::Choose(Box::new(test), Box::new(yes), Box::new(no))
}
/// `name{first=1, second=x}`
fn record(name: &str, fields: Vec<(String, Value)>) -> Value {
    let mut parts = vec![text(&format!("{name}{{"))];
    for (at, (field, value)) in fields.into_iter().enumerate() {
        let comma = if at == 0 { "" } else { ", " };
        parts.extend([text(&format!("{comma}{field}=")), value]);
    }
    parts.push(text("}"));
    joined(parts)
}

struct Display<'a> {
    declarations: &'a Declarations,
    /// The index of the first function that is added.
    base: usize,
    parts: Vec<Part>,
}
impl Display<'_> {
    fn function(&mut self, part: Part) -> usize {
        let known = self.parts.iter().position(|known| *known == part);
        self.base
            + known.unwrap_or_else(|| {
                self.parts.push(part);
                self.parts.len() - 1
            })
    }
    /// The text of a value inside `depth` other values.
    fn text_of(&mut self, ty: Ty, value: Value, depth: Value) -> Value {
        match ty {
            Ty::Text => value,
            Ty::Int | Ty::Double | Ty::Bool => Value::ToText(ty, Box::new(value)),
            _ => Value::Call(self.function(Part::Whole(ty)), vec![value, depth]),
        }
    }
    /// The text of a part of the value that the function is for.
    fn part_text(&mut self, ty: Ty, value: Value) -> Value {
        self.text_of(ty, value, operation(Binary::Add, Value::Local(1), int(1)))
    }
    fn body(&mut self, part: Part) -> Function {
        let value = || Value::Local(0);
        let mut local_types = vec![match part {
            Part::Whole(ty) | Part::Elements(ty) => ty,
        }];
        local_types.extend(match part {
            Part::Whole(_) => vec![Ty::Int],
            Part::Elements(_) => vec![Ty::Int; 3],
        });
        let result = match part {
            Part::Elements(ty) => self.elements(ty),
            Part::Whole(ty @ Ty::Array(_)) => {
                let size = || Value::ArraySize(Box::new(value()));
                let elements = self.function(Part::Elements(ty));
                let depth = operation(Binary::Add, Value::Local(1), int(1));
                let elements = Value::Call(elements, vec![value(), int(0), size(), depth]);
                let some = joined(vec![text("["), elements, text("]")]);
                choose(operation(Binary::Eq, size(), int(0)), text("[]"), some)
            }
            Part::Whole(ty @ (Ty::Option(_) | Ty::Result(_))) => self.sum(ty),
            Part::Whole(Ty::Product(id) | Ty::OwningProduct(id)) => {
                let types = self.declarations.product_types.borrow()[id].clone();
                let parts = types.into_iter().enumerate().map(|(at, ty)| {
                    let value = self.declarations.tuple_part(id, value(), at);
                    self.part_text(ty, value)
                });
                listed("", parts.collect())
            }
            Part::Whole(ty @ Ty::Enum(_)) => {
                let names = self.declarations.enum_texts(ty);
                let names = names.iter().map(|name| text(name)).collect();
                by_tag(value(), names)
            }
            Part::Whole(ty @ (Ty::Data(id) | Ty::Owning(id))) => {
                let names = self.declarations.enum_texts(ty);
                let names = names.into_iter().enumerate();
                let cases = names.map(|(at, name)| self.variant(id, at, name));
                let cases = cases.collect();
                shallow(by_tag(self.declarations.enum_tag(id, value()), cases))
            }
            Part::Whole(Ty::Class(class) | Ty::Shared(class)) => shallow(self.object(class)),
            Part::Whole(Ty::Interface(id)) => self.implementer(id),
            Part::Whole(ty @ (Ty::IoError | Ty::DbError | Ty::SendError)) => {
                let (name, schema) = match ty {
                    Ty::IoError => ("IoError", IO_ERROR_SCHEMA),
                    Ty::DbError => ("DbError", DB_ERROR_SCHEMA),
                    _ => ("SendError", SEND_ERROR_SCHEMA),
                };
                let message = Value::Field((schema - 1) as usize, 1, Box::new(value()));
                record(name, vec![("message".into(), message)])
            }
            Part::Whole(_) => self.failure(),
        };
        Function {
            routine: false,
            suspends: false,
            spawns_tasks: false,
            gives_task: false,
            actor: None,
            result: Ty::Text,
            parameters: local_types.len(),
            locals: local_types.len(),
            local_types,
            body: vec![Instruction::Return(Some(result))],
        }
    }
    /// The elements from local 1 up to local 2, of which there is at least one.
    fn elements(&mut self, ty: Ty) -> Value {
        let Ty::Array(id) = ty else {
            unreachable!("an array")
        };
        let [array, from, to, depth] = [0, 1, 2, 3].map(|local| move || Value::Local(local));
        let count = || operation(Binary::Sub, to(), from());
        let middle = || {
            let half = operation(Binary::ArithmeticShiftRight, count(), int(1));
            operation(Binary::Add, from(), half)
        };
        let element = Value::ArrayGet(Box::new(array()), Box::new(from()));
        let one = self.text_of(self.declarations.array_element(id), element, depth());
        let elements = self.function(Part::Elements(ty));
        let part = |from, to| Value::Call(elements, vec![array(), from, to, depth()]);
        let both = joined(vec![
            part(from(), middle()),
            text(", "),
            part(middle(), to()),
        ]);
        choose(operation(Binary::Eq, count(), int(1)), one, both)
    }
    fn sum(&mut self, ty: Ty) -> Value {
        let schema = Declarations::sum_schema(ty).expect("an Option or Result");
        let mut case = |name: &str, tag| {
            let inside = self.declarations.sum_payload(ty, tag == 1).expect("a case");
            if inside == Ty::Void {
                return text(&format!("{name}()"));
            }
            let value = Value::SumUnwrap(schema, tag, Box::new(Value::Local(0)));
            listed(name, vec![self.part_text(inside, value)])
        };
        let (yes, no) = match ty {
            Ty::Option(_) => (case("Some", 1), text("None")),
            _ => (case("Ok", 1), case("Err", 0)),
        };
        let test = Value::SumTest(schema, 1, Box::new(Value::Local(0)));
        choose(test, yes, no)
    }
    /// `Count.Many(4)`, and `Work.Say({n=1, who=me})` when the fields have names.
    fn variant(&mut self, id: usize, at: usize, name: String) -> Value {
        let fields = self.declarations.variant_fields(id, at);
        let Some((first, _, _)) = fields.first() else {
            return text(&name);
        };
        let named = first.is_some();
        let fields = fields.into_iter().map(|(field, ty, places)| {
            let declarations = self.declarations;
            let value = declarations.enum_field(id, &|| Value::Local(0), ty, &places);
            (field.unwrap_or_default(), self.part_text(ty, value))
        });
        let fields: Vec<_> = fields.collect();
        let fields = if named {
            vec![record("", fields)]
        } else {
            fields.into_iter().map(|(_, value)| value).collect()
        };
        listed(&name, fields)
    }
    /// What the class says with its own `to_string()`, or else its fields.
    fn object(&mut self, class: usize) -> Value {
        if let Some(own) = self.declarations.own_text(class) {
            return Value::Call(own, vec![Value::Local(0)]);
        }
        let declarations = self.declarations;
        let declared = &declarations.classes[class];
        let fields = declared.fields.iter().enumerate().map(|(at, field)| {
            let object = Box::new(Value::Local(0));
            let value = if field.ty == Ty::Text {
                Value::TextField(class, at, object)
            } else {
                Value::Field(class, at, object)
            };
            (field.name.clone(), self.part_text(field.ty, value))
        });
        let fields: Vec<_> = fields.collect();
        let name = declarations.class_text(class);
        let pair = matches!(name.as_str(), "Pair" | "Entry");
        if pair && fields.iter().map(|(name, _)| name).eq(["key", "value"]) {
            return listed(&name, fields.into_iter().map(|(_, value)| value).collect());
        }
        record(&name, fields)
    }
    /// An object behind an interface is written as what it is.
    fn implementer(&mut self, interface: usize) -> Value {
        let classes = self.declarations.implementers(interface).into_iter();
        let targets: Vec<_> = classes
            .map(|class| (class, self.function(Part::Whole(Ty::Class(class)))))
            .collect();
        if targets.is_empty() {
            return text("");
        }
        let (object, depth) = (Box::new(Value::Local(0)), Value::Local(1));
        Value::InterfaceCall(Targets::of(targets), object, vec![depth])
    }
    /// An error says which class it is, whatever type it has here.
    fn failure(&mut self) -> Value {
        let field = |at| Value::Field((ERROR_SCHEMA - 1) as usize, at, Box::new(Value::Local(0)));
        let plain = record("Error", vec![("message".into(), field(1))]);
        let cancelled = operation(Binary::Eq, field(0), int(future::CANCELLED));
        let plain = choose(cancelled, text("#cancelled"), plain);
        let classes = self.declarations.error_texts();
        classes.into_iter().rev().fold(plain, |other, class| {
            let ErrorText {
                identity,
                name,
                message,
                fields,
            } = class;
            let mut parts = Vec::new();
            if message {
                parts.push(("message".into(), field(1)));
            }
            for (name, ty, at) in fields {
                parts.push((name, self.part_text(ty, field(at))));
            }
            let test = operation(Binary::Eq, field(0), int(identity));
            choose(test, record(&name, parts), other)
        })
    }
}
/// `name(1, x)`
fn listed(name: &str, values: Vec<Value>) -> Value {
    let mut parts = vec![text(&format!("{name}("))];
    for (at, value) in values.into_iter().enumerate() {
        if at != 0 {
            parts.push(text(", "));
        }
        parts.push(value);
    }
    parts.push(text(")"));
    joined(parts)
}
/// The text of the variant that the tag names.
fn by_tag(tag: Value, texts: Vec<Value>) -> Value {
    let mut texts = texts.into_iter().enumerate();
    let first = texts.next().map_or_else(|| text(""), |(_, first)| first);
    texts.fold(first, |other, (at, this)| {
        let test = operation(Binary::Eq, tag.clone(), int(at as i64));
        choose(test, this, other)
    })
}
/// Only a type that can hold itself needs the limit.
fn shallow(whole: Value) -> Value {
    let deep = operation(Binary::Gt, Value::Local(1), int(MAX_DEPTH));
    choose(deep, text("<truncated>"), whole)
}

/// Gives each type that the program writes its function.
pub(super) fn resolve(
    declarations: &Declarations,
    functions: &mut Vec<Function>,
    tasks: &mut [TaskSignature],
) -> Result<(), String> {
    let mut display = Display {
        declarations,
        base: functions.len(),
        parts: Vec::new(),
    };
    let bodies = functions
        .iter_mut()
        .chain(tasks.iter_mut().map(|task| &mut task.function));
    for function in bodies {
        held::walk(&mut function.body, &mut |_, value| {
            if let Value::ToText(ty, operand) = value
                && !matches!(ty, Ty::Int | Ty::Double | Ty::Bool)
            {
                let operand = std::mem::replace(operand.as_mut(), Value::Int(0));
                *value = display.text_of(*ty, operand, Value::Int(0));
            }
            Ok(())
        })?;
    }
    let mut at = 0;
    while let Some(part) = display.parts.get(at).copied() {
        let body = display.body(part);
        functions.push(body);
        at += 1;
    }
    Ok(())
}
