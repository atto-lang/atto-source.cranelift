//! Error classes, `define class Foo extends Error as ... end`, and typed
//! catch clauses.
//!
//! Every error is one record: a code word and a message, then for a class
//! with fields a shape word and the fields. The upper half of the code word
//! names the class, zero for plain Error. A task boundary copies the whole
//! record, so the class and its fields survive it. Widening to a parent
//! changes only the static type.
//!
//! A class that implements Throwable, Raisable or Panicable without extending
//! Error uses the same record as its envelope. It is not an Error: it does
//! not widen to one, and `catch (Error e)` passes it by.

use super::*;

/// Built-in names that a declaration cannot take over.
pub(super) fn reserved(name: &str) -> Result<(), String> {
    if name == "Error" || name == display::UNWRITTEN || capability(name).is_some() {
        return Err(error(format!("E_RESERVED: {name} is a built-in type")));
    }
    Ok(())
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Capability {
    Throwable,
    Raisable,
    Panicable,
}
fn capability(name: &str) -> Option<Capability> {
    Some(match name {
        "Throwable" => Capability::Throwable,
        "Raisable" => Capability::Raisable,
        "Panicable" => Capability::Panicable,
        _ => return None,
    })
}
pub(super) fn named_capability(ty: &TypeSyntax) -> Option<Capability> {
    match ty.name.as_slice() {
        [name] if ty.args.is_empty() => capability(name),
        _ => None,
    }
}
const CODE_MASK: i64 = 0xffff_ffff;
/// Set in the code word of a class with fields, which the runtime then
/// copies too.
pub(crate) const ERROR_HAS_FIELDS: i64 = 1 << 61;
const FIRST_FIELD: usize = 3;
/// A record holds 16 words.
const MAX_ERROR_FIELDS: usize = 16 - FIRST_FIELD;

#[derive(Clone)]
pub(super) struct RawError {
    name: String,
    public: Visibility,
    parent: Option<TypeSyntax>,
    capabilities: Vec<Capability>,
    fields: Vec<RawField>,
}
impl RawError {
    pub(super) fn name(&self) -> &str {
        &self.name
    }
    pub(super) fn public(&self) -> Visibility {
        self.public
    }
    pub(super) fn public_mut(&mut self) -> &mut Visibility {
        &mut self.public
    }
    pub(super) fn walk(&mut self, visit: &mut generics::Visit<'_>) -> Result<(), String> {
        if let Some(parent) = &mut self.parent {
            visit(generics::Node::Type(parent))?;
        }
        generics::walk_fields(&mut self.fields, visit)
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Parent {
    Error,
    Class(usize),
    /// It extends nothing and is thrown on its own capabilities.
    None,
}
/// The words of an error for a compiler that keeps no record of it in memory.
pub(super) struct ErrorLayout {
    /// The code word, the message and then the fields.
    pub(super) words: Vec<Ty>,
    /// The word of each field of each class.
    pub(super) fields: Vec<Vec<usize>>,
}
pub(super) struct ErrorClass {
    unit: usize,
    public: Visibility,
    name: String,
    parent: Parent,
    capabilities: Vec<Capability>,
    /// The inherited fields first.
    fields: Vec<ErrorField>,
}
pub(super) struct ErrorText {
    pub(super) identity: i64,
    pub(super) name: String,
    pub(super) message: bool,
    /// The name and type of each field, and where the record keeps it.
    pub(super) fields: Vec<(String, Ty, usize)>,
}
#[derive(Clone)]
struct ErrorField {
    unit: usize,
    name: String,
    ty: Ty,
    public: Visibility,
    init: Option<Expr>,
}

impl Parser {
    /// A class declaration, which declares an error if it extends one or
    /// implements one of the three capabilities.
    pub(super) fn class_or_error(
        &mut self,
        public: Visibility,
        inverted: bool,
        classes: &mut Vec<RawClass>,
        errors: &mut Vec<RawError>,
    ) -> Result<(), String> {
        let mut class = self.class(public)?;
        class.inverted = inverted;
        let capabilities: Vec<_> = class
            .implements
            .iter()
            .filter_map(named_capability)
            .collect();
        if class.extends.is_none() && capabilities.is_empty() {
            classes.push(class);
            return Ok(());
        }
        if capabilities.len() != class.implements.len() {
            return Err(error(
                "E_ERROR_CLASS: an error class implements only Throwable, Raisable and Panicable",
            ));
        }
        if class.constructor.is_some() || !class.methods.is_empty() {
            return Err(error(
                "E_ERROR_CLASS: an error class cannot have methods or its own constructor yet",
            ));
        }
        if inverted {
            return Err(error("E_ERROR_CLASS: an error class cannot be inverted"));
        }
        if class.fields.iter().any(|field| field.mutable) {
            return Err(error("E_ERROR_CLASS: the fields of an error class are val"));
        }
        errors.push(RawError {
            name: class.name,
            public,
            parent: class.extends.take(),
            capabilities,
            fields: class.fields,
        });
        Ok(())
    }
    /// The catch clauses of `guarded`: `catch {` and `catch (e) {` take
    /// everything thrown, `catch (Type e) {` what is a Type. The first clause
    /// that matches runs; an error that none matches is thrown on, unchanged.
    pub(super) fn catches(
        &mut self,
        guarded: Vec<Stmt>,
        form: attempts::Form,
        head: usize,
        depth: usize,
    ) -> Result<Stmt, String> {
        let hidden = format!("$failure{}", self.at);
        let mut clauses = Vec::new();
        while self.peek() == "catch" {
            let clause = self.at;
            self.at += 1;
            let names = self.names_begin();
            if matches!(clauses.last(), Some((None, _, _))) {
                return Err(error(
                    "E_CATCH_UNREACHABLE: an earlier catch takes everything",
                ));
            }
            let mut ty = None;
            let mut name = hidden.clone();
            if self.eat("(") {
                // `catch ()` names nothing.
                if form == attempts::Form::Braces || self.peek() != ")" {
                    if self
                        .tokens
                        .get(self.at + 1)
                        .is_none_or(|token| token != ")")
                    {
                        ty = Some(self.ty(0)?);
                    }
                    let at = self.at;
                    name = self.name()?;
                    self.names_caught(at, &name);
                }
                self.need(")")?;
            } else if form != attempts::Form::Braces {
                self.need("(")?;
            }
            let mut body = self.try_body(form, &["catch", "finally", "end"], depth)?;
            self.names_end(names);
            // A single clause is reported at its `try`, as in atto-source.rs.
            let only = clauses.is_empty() && self.peek() != "catch";
            self.cover_block("error", if only { head } else { clause }, &mut body);
            clauses.push((ty, name, body));
        }
        if let [(None, _, _)] = clauses.as_slice() {
            let (_, name, body) = clauses.remove(0);
            return Ok(Stmt::Try(guarded, name, body));
        }
        if clauses.is_empty() {
            return Err(error("a try needs a catch or a finally"));
        }
        let mut handler = vec![Stmt::Throw(Expr::Name(hidden.clone()))];
        for (ty, name, body) in clauses.into_iter().rev() {
            let mut selected = Vec::new();
            if name != hidden {
                selected.push(Stmt::Let(
                    name,
                    None,
                    Expr::Caught(hidden.clone(), ty.clone()),
                    BindingFlavor::Read,
                ));
            }
            selected.extend(body);
            handler = match ty {
                Some(ty) => vec![Stmt::If(
                    Expr::IsError(hidden.clone(), ty),
                    selected,
                    handler,
                )],
                None => selected,
            };
        }
        Ok(Stmt::Try(guarded, hidden, handler))
    }
}

impl Declarations {
    pub(super) fn error_name(&self, class: usize) -> &str {
        &self.errors[class].name
    }
    /// The file that declares an error class.
    pub(super) fn error_unit(&self, class: usize) -> usize {
        self.errors[class].unit
    }
    /// Names every error class. Their fields come later, because a field can have
    /// the type of an enum.
    pub(super) fn register_errors(&mut self) -> Result<Vec<RawError>, String> {
        for unit in 0..self.units.len() {
            for raw in self.units[unit].errors.clone() {
                let key = (unit, raw.name.clone());
                if self.errors.len() == MAX_CLASSES {
                    return Err(error("error class limit"));
                }
                if self.class_names.contains_key(&key)
                    || self.interface_names.contains_key(&key)
                    || self.actor_names.contains_key(&key)
                    || self.error_names.insert(key, self.errors.len()).is_some()
                {
                    return Err(error("E_DUPLICATE: duplicate error class name"));
                }
                self.errors.push(ErrorClass {
                    unit,
                    public: raw.public,
                    name: raw.name,
                    parent: Parent::None,
                    capabilities: raw.capabilities,
                    fields: Vec::new(),
                });
            }
        }
        // A parent can be in another file of the namespace.
        self.share_errors();
        let mut raws = Vec::new();
        for unit in 0..self.units.len() {
            for raw in self.units[unit].errors.clone() {
                let class = self.error_names[&(unit, raw.name.clone())];
                let syntax = TypeSyntax {
                    name: vec![raw.name.clone()],
                    args: vec![],
                    lifetime: None,
                };
                if self.resolve_type(unit, &syntax)? != Ty::ErrorClass(class) {
                    return Err(error(format!(
                        "E_RESERVED: {} is a built-in type",
                        raw.name
                    )));
                }
                if let Some(parent) = &raw.parent {
                    self.errors[class].parent = match self.resolve_type(unit, parent)? {
                        Ty::Error => Parent::Error,
                        Ty::ErrorClass(parent) => Parent::Class(parent),
                        _ => {
                            return Err(error(
                                "E_CLASS_EXTENDS: only Error and classes that can be thrown can be extended",
                            ));
                        }
                    };
                }
                raws.push(raw);
            }
        }
        Ok(raws)
    }
    pub(super) fn register_error_fields(&mut self, raws: &[RawError]) -> Result<(), String> {
        for class in 0..self.errors.len() {
            let mut fields = Vec::new();
            for at in self.error_ancestry(class)?.into_iter().rev() {
                let unit = self.errors[at].unit;
                for raw in &raws[at].fields {
                    let ty = self.resolve_type(unit, &raw.ty)?;
                    if !matches!(ty, Ty::Int | Ty::Bool | Ty::Text | Ty::Enum(_)) {
                        return Err(error(
                            "E_ERROR_CLASS: a field of an error class is an int, a bool, a String or an enum without fields",
                        ));
                    }
                    if raw.init.as_ref().is_some_and(|init| {
                        !matches!(init, Expr::Int(_) | Expr::Bool(_) | Expr::Text(_))
                    }) {
                        return Err(error(
                            "E_ERROR_CLASS: a default field value of an error class is a literal",
                        ));
                    }
                    let inherited = matches!(raw.name.as_str(), "code" | "message")
                        && self.extends_error(class);
                    if inherited
                        || fields
                            .iter()
                            .any(|field: &ErrorField| field.name == raw.name)
                    {
                        return Err(error(format!(
                            "E_DUPLICATE: {} already has a field {}",
                            self.errors[class].name, raw.name
                        )));
                    }
                    fields.push(ErrorField {
                        unit,
                        name: raw.name.clone(),
                        ty,
                        public: raw.public,
                        init: raw.init.clone(),
                    });
                }
            }
            if fields.len() > MAX_ERROR_FIELDS {
                return Err(error("E_ERROR_CLASS: too many fields in an error class"));
            }
            self.errors[class].fields = fields;
        }
        Ok(())
    }
    /// `class` and the classes it extends, itself first.
    fn error_ancestry(&self, class: usize) -> Result<Vec<usize>, String> {
        let mut classes = vec![class];
        while let Parent::Class(parent) = self.errors[classes[classes.len() - 1]].parent {
            if classes.contains(&parent) {
                return Err(error("E_CLASS_EXTENDS: an error class extends itself"));
            }
            classes.push(parent);
        }
        Ok(classes)
    }
    fn error_root(&self, mut class: usize) -> usize {
        while let Parent::Class(parent) = self.errors[class].parent {
            class = parent;
        }
        class
    }
    pub(super) fn extends_error(&self, class: usize) -> bool {
        self.errors[self.error_root(class)].parent == Parent::Error
    }
    fn error_can(&self, class: usize, capability: Capability) -> bool {
        self.extends_error(class)
            || self.error_ancestry(class).is_ok_and(|classes| {
                classes
                    .iter()
                    .any(|class| self.errors[*class].capabilities.contains(&capability))
            })
    }
    /// The fields of every error class, as in `Program::error_layouts`.
    pub(super) fn error_layouts(&self) -> Vec<Option<Vec<ActorValueLayout>>> {
        let layout =
            |field: &ErrorField| self.value_layout(field.ty, generic_actor::Goes::Stays).ok();
        let fields = |class: &ErrorClass| class.fields.iter().map(layout).collect();
        self.errors.iter().map(fields).collect()
    }
    /// The cells of the record of every error class. Without fields of its own an error
    /// has two, and then the class is only in its code word.
    pub(super) fn error_records(&self) -> Vec<(usize, Vec<Ty>)> {
        let cells = |class: &ErrorClass| {
            let mut cells = vec![Ty::Int, Ty::Text];
            if !class.fields.is_empty() {
                cells.push(Ty::Int);
                cells.extend(class.fields.iter().map(|field| field.ty));
            }
            ((ERROR_SCHEMA - 1) as usize, cells)
        };
        self.errors.iter().map(cells).collect()
    }
    /// What an error of each class is written as.
    pub(super) fn error_texts(&self) -> Vec<ErrorText> {
        let text = |class: usize| {
            let declared = &self.errors[class];
            let fields = declared.fields.iter().enumerate();
            ErrorText {
                identity: self.error_identity(class),
                name: declared.name.clone(),
                message: self.extends_error(class),
                fields: fields
                    .map(|(at, field)| (field.name.clone(), field.ty, FIRST_FIELD + at))
                    .collect(),
            }
        };
        (0..self.errors.len()).map(text).collect()
    }
    fn error_identity(&self, class: usize) -> i64 {
        let fields = if self.errors[class].fields.is_empty() {
            0
        } else {
            ERROR_HAS_FIELDS
        };
        fields | (class as i64 + 1) << 32
    }
    pub(super) fn named_error(
        &self,
        owner: usize,
        name: &str,
        unit: usize,
    ) -> Result<Option<Ty>, String> {
        let Some(class) = self.error_names.get(&(owner, name.to_owned())).copied() else {
            return Ok(None);
        };
        if !self.admits((owner, name, None), unit, self.errors[class].public) {
            return Err(error(format!("private class {name}")));
        }
        Ok(Some(Ty::ErrorClass(class)))
    }
    /// The fields at the same position share a word, unless only some of them
    /// are strings.
    pub(super) fn error_layout(&self) -> ErrorLayout {
        let mut words = vec![Ty::Int, Ty::Text];
        let mut places = BTreeMap::new();
        let mut place = |(at, field): (usize, &ErrorField)| {
            let text = field.ty == Ty::Text;
            *places.entry((at, text)).or_insert_with(|| {
                words.push(if text { Ty::Text } else { Ty::Int });
                words.len() - 1
            })
        };
        let fields = self
            .errors
            .iter()
            .map(|class| class.fields.iter().enumerate().map(&mut place).collect())
            .collect();
        ErrorLayout { words, fields }
    }
    /// The code word and the name of every class.
    pub(super) fn error_identities(&self) -> Vec<(i64, String)> {
        self.errors
            .iter()
            .enumerate()
            .map(|(class, declared)| (self.error_identity(class), declared.name.clone()))
            .collect()
    }
    /// Whether every `from` is a `to`.
    pub(super) fn error_widens(&self, from: Ty, to: Ty) -> bool {
        let Ty::ErrorClass(class) = from else {
            return false;
        };
        match to {
            Ty::Error => self.extends_error(class),
            Ty::ErrorClass(to) => self
                .error_ancestry(class)
                .is_ok_and(|classes| classes.contains(&to)),
            _ => false,
        }
    }
}

impl Checker<'_> {
    /// `new Foo("text", field, ...)`: the message of an Error, then the
    /// fields without a default, inherited ones first. `new Foo()` leaves the
    /// message empty when no field needs a value.
    /// The field that each argument of `new` goes into. The message is no field.
    pub(super) fn error_fields(&self, class: usize, arguments: usize) -> Vec<Option<String>> {
        let fields = self.declarations.errors[class].fields.iter();
        let given = fields.filter(|field| field.init.is_none());
        let given: Vec<_> = given.map(|field| Some(field.name.clone())).collect();
        let message = arguments.saturating_sub(given.len());
        std::iter::repeat_n(None, message).chain(given).collect()
    }
    pub(super) fn new_error(
        &mut self,
        scope: &mut Scope,
        class: usize,
        arguments: &[Expr],
    ) -> Result<TypedValue, String> {
        self.uses_text = true;
        let declared = &self.declarations.errors[class];
        let fields = declared.fields.clone();
        let needed = fields.iter().filter(|field| field.init.is_none()).count();
        let mut given = arguments.iter();
        let mut message = Value::Text(String::new());
        let has_message = self.declarations.extends_error(class);
        if has_message && !(arguments.is_empty() && needed == 0) {
            let Some(text) = given.next() else {
                return Err(error(format!(
                    "E_ERROR_CLASS: {} takes a message, then its fields",
                    declared.name
                )));
            };
            message = self
                .expression_expected(scope, text, Some(Ty::Text))?
                .expect(Ty::Text, false)?;
        }
        if given.len() != needed {
            return Err(error(format!(
                "E_ERROR_CLASS: {} takes {}{needed} field values, found {}",
                self.declarations.errors[class].name,
                if has_message { "a message and " } else { "" },
                given.len()
            )));
        }
        let mut record = vec![Value::Int(self.declarations.error_identity(class)), message];
        if !fields.is_empty() {
            let texts = fields
                .iter()
                .enumerate()
                .filter(|(_, field)| field.ty == Ty::Text)
                .fold(0, |mask, (index, _)| mask | 1 << index);
            record.push(Value::Int(fields.len() as i64 | texts << 8));
        }
        for field in &fields {
            let value = match &field.init {
                Some(init) => init,
                None => given.next().expect("checked arity"),
            };
            record.push(
                self.expression_expected(scope, value, Some(field.ty))?
                    .expect(field.ty, false)?,
            );
        }
        Ok(TypedValue::owned(
            Ty::ErrorClass(class),
            Value::Product(ERROR_SCHEMA, record),
        ))
    }
    /// The operand of `throw!`, `raise!` or `panic!` as an error record.
    pub(super) fn capable(
        &self,
        value: TypedValue,
        capability: Capability,
        fresh: bool,
    ) -> Result<Value, String> {
        let can = match value.ty {
            // What a catch took may be a class without the capability.
            Ty::Error => {
                fresh
                    || (0..self.declarations.errors.len())
                        .all(|class| self.declarations.error_can(class, capability))
                    || capability == Capability::Throwable
            }
            Ty::ErrorClass(class) => self.declarations.error_can(class, capability),
            _ => false,
        };
        if !can {
            return Err(error(match capability {
                Capability::Throwable => {
                    "E_FAILURE_TRAIT: throw! requires an Error or a class that implements Throwable"
                }
                Capability::Raisable => {
                    "E_FAILURE_TRAIT: raise! requires an Error or a class that implements Raisable"
                }
                Capability::Panicable => {
                    "E_FAILURE_TRAIT: panic! requires an Error or a class that implements Panicable"
                }
            }));
        }
        let ty = value.ty;
        value.expect(ty, true)
    }
    /// A field an error class declares, or None for `code` and `message`.
    pub(super) fn error_field(
        &self,
        class: usize,
        name: &str,
        receiver: &Value,
    ) -> Result<Option<TypedValue>, String> {
        let declared = &self.declarations.errors[class];
        let Some(index) = declared.fields.iter().position(|field| field.name == name) else {
            if self.declarations.extends_error(class) && matches!(name, "code" | "message") {
                return Ok(None);
            }
            return Err(error(format!("unknown field {name}")));
        };
        let field = &declared.fields[index];
        if field.unit != self.signature.unit && !self.opens(field.public, field.unit) {
            return Err(error("private field"));
        }
        Ok(Some(TypedValue::plain(
            field.ty,
            Value::Field(
                (ERROR_SCHEMA - 1) as usize,
                FIRST_FIELD + index,
                Box::new(receiver.clone()),
            ),
        )))
    }
    /// `code` without the class.
    pub(super) fn error_code(value: Value) -> Value {
        Value::Binary(
            Binary::BitAnd,
            Box::new(value),
            Box::new(Value::Int(CODE_MASK)),
        )
    }
    /// Whether the caught error `name` is a `ty`.
    pub(super) fn is_error(
        &mut self,
        scope: &mut Scope,
        name: &str,
        ty: &TypeSyntax,
    ) -> Result<TypedValue, String> {
        let selected = self.declarations.resolve_type(self.signature.unit, ty)?;
        if !matches!(selected, Ty::Error | Ty::ErrorClass(_)) {
            return Err(error(
                "E_CATCH_TYPE: a catch clause names Error or a class that can be thrown",
            ));
        }
        let binding = Self::local(scope, name)?;
        let failure = binding.index;
        if let Some(audit) = &mut self.audit {
            audit.read(binding);
        }
        // Errors the runtime makes have no class here, so for Error the test
        // rules out the classes that are not one.
        let every = selected == Ty::Error;
        let test = (0..self.declarations.errors.len())
            .filter(|class| {
                self.declarations
                    .error_widens(Ty::ErrorClass(*class), selected)
                    != every
            })
            .map(|class| {
                Value::Binary(
                    if every { Binary::Ne } else { Binary::Eq },
                    Box::new(Value::Field(
                        (ERROR_SCHEMA - 1) as usize,
                        0,
                        Box::new(Value::Local(failure)),
                    )),
                    Box::new(Value::Int(self.declarations.error_identity(class))),
                )
            })
            .reduce(|left, right| {
                let join = if every { Binary::And } else { Binary::Or };
                Value::Binary(join, Box::new(left), Box::new(right))
            })
            .unwrap_or(Value::Int(1));
        Ok(TypedValue::plain(Ty::Bool, test))
    }
    /// The caught error `name`, as the type its clause tested.
    pub(super) fn caught(
        &mut self,
        scope: &mut Scope,
        name: &str,
        ty: Option<&TypeSyntax>,
    ) -> Result<TypedValue, String> {
        let ty = match ty {
            Some(ty) => self.declarations.resolve_type(self.signature.unit, ty)?,
            None => Ty::Error,
        };
        let failure = self.consume(scope, name)?;
        Ok(TypedValue::owned(ty, failure.value))
    }
}
