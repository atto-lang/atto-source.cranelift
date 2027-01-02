//! Column storage for ordinary object code: `define inverted class`,
//! `define inverted struct` and `InvertedArray<T>` (atto-spec chapter 27).
//!
//! `InvertedArray<T>` is a hidden class with one array per field of `T`, so
//! ownership, parameters, fields and actor state need nothing of their own.
//! `rows[i]` is a row place: a store and an index. It has its own type, so
//! code that expects an object rejects it. A method or function that gets a
//! row is compiled again with that parameter as a row place, and a
//! constructor called by `push` is compiled again to write the columns.
//! No object is allocated for a stored row.
use super::*;
use std::rc::Rc;

/// Set in a variant's mask when a constructor appends to a store.
const INTO_STORE: u64 = 1 << 63;
pub(super) const ESCAPE: &str =
    "E_INVERTED_ESCAPE: a stored row is only borrowed; use snapshot() for an object";
const STORE_PREFIX: &str = "$InvertedArray.";
const STORE_PARAMETER: &str = "$store";

/// A callable compiled again for row places.
struct Variant {
    base: usize,
    /// Bit i: parameter i of the base is a row place.
    mask: u64,
    signature: Rc<Signature>,
}
#[derive(Default)]
pub(super) struct Variants(RefCell<Vec<Variant>>);

fn syntax(name: &str, args: Vec<TypeSyntax>) -> TypeSyntax {
    TypeSyntax {
        name: vec![name.into()],
        args,
        lifetime: None,
    }
}
fn column(field: &str) -> String {
    format!("${field}")
}
fn local(name: &str) -> Expr {
    Expr::Name(name.into())
}
fn member(receiver: Expr, name: &str) -> Expr {
    Expr::Member(Box::new(receiver), name.into())
}
fn invoke(receiver: Expr, name: &str, args: Vec<Expr>) -> Stmt {
    Stmt::Eval(Expr::Call(Box::new(member(receiver, name)), args))
}

impl Parser {
    /// After `define [pub]`: the modifier word, or an ordinary declaration.
    pub(super) fn inverted_modifier(&mut self) -> Result<bool, String> {
        if self.peek() != "inverted" {
            return Ok(false);
        }
        self.need("inverted")?;
        match self.peek() {
            "class" | "struct" => Ok(true),
            "actor" => Err(error(
                "E_INVERTED_ACTOR: `inverted` applies to a class or struct; an actor keeps columns in its state as an InvertedArray<T> field",
            )),
            _ => Err(error(
                "E_INVERTED_SYNTAX: `inverted` must be followed by class or struct",
            )),
        }
    }
    /// `InvertedArray<T>` before `.with_capacity(n)`.
    pub(super) fn store_type_name(&self) -> bool {
        self.peek() == "InvertedArray" && self.tokens.get(self.at + 1).is_some_and(|v| v == "<")
    }
    /// A field without `val`, `let` or `final`: `T name;` or `name: T;`.
    /// Both mean `val`. Anything else is a method.
    pub(super) fn plain_field(&mut self, named: bool) -> Option<(TypeSyntax, String)> {
        let start = self.at;
        if named && self.tokens.get(self.at + 1).is_some_and(|v| v == ":") {
            if let Ok(name) = self.name()
                && self.need(":").is_ok()
                && let Ok(ty) = self.ty(0)
                && self.peek() == ";"
            {
                return Some((ty, name));
            }
        } else if let Ok(ty) = self.ty(0)
            && let Ok(name) = self.name()
            && matches!(self.peek(), ";" | "=")
        {
            return Some((ty, name));
        }
        self.at = start;
        None
    }
    /// `define struct Name as fields end`. Methods come from `mtd` and `impl`.
    pub(super) fn structure(&mut self, public: Visibility) -> Result<RawClass, String> {
        let name = self.name()?;
        let type_parameters = self.type_parameters()?;
        let mut implements = Vec::new();
        if self.eat("implements") {
            loop {
                implements.push(self.ty(0)?);
                if !self.eat(",") {
                    break;
                }
            }
        }
        self.need("as")?;
        let braces = self.eat("{");
        let close = if braces { "}" } else { "end" };
        let mut fields: Vec<RawField> = Vec::new();
        while !self.eat(close) {
            // A struct is plain data: a field is public unless it says otherwise
            // (atto-spec decisions/2027-01-02-struct-fields-are-public.md).
            let member_public = if self.eat("private") {
                Visibility::Private
            } else if self.peek() == "pub" {
                self.visibility()?
            } else {
                Visibility::Public
            };
            let mutable = self.eat("let");
            if !mutable {
                self.eat("val");
            }
            let (ty, field) = self.plain_field(true).ok_or_else(|| {
                error(format!(
                    "struct {name} admits only `T field;` or `field: T;`"
                ))
            })?;
            self.need(";")?;
            self.names_declares(&name, &field);
            if fields.len() == MAX_FIELDS {
                return Err(error("struct field limit"));
            }
            fields.push(RawField {
                name: field,
                ty,
                public: member_public,
                mutable,
                writable_ref: false,
                init: None,
            });
        }
        if braces {
            self.eat("end");
        }
        Ok(RawClass {
            extends: None,
            name,
            type_parameters,
            copy: false,
            public,
            value_type: true,
            inverted: false,
            fields,
            methods: Vec::new(),
            constructor: None,
            implements,
        })
    }
    /// `impl Owner as [pub] mtd name(...): T { ... } ... end`
    /// (atto-spec grouped-impl-receivers-v1).
    pub(super) fn grouped_methods(&mut self) -> Result<Vec<mail::OutsideMethod>, String> {
        let owner = (self.name()?, self.type_parameters()?);
        if matches!(self.peek(), "for" | "implements") {
            return Err(error(
                "E_IMPL: conformance is written `implements` on the owner, not on its impl block",
            ));
        }
        self.need("as")?;
        let mut methods = Vec::new();
        while !self.eat("end") {
            let public = self.visibility()?;
            self.need("mtd")
                .map_err(|_| error("E_IMPL: an impl block holds only `mtd` methods"))?;
            if self.peek() == "(" {
                return Err(error(
                    "E_IMPL: the impl block already names the receiver type",
                ));
            }
            let name = (self.name()?, self.type_parameters()?);
            let (params, receiver) = self.parameters(true)?;
            methods.push(self.method_tail(owner.clone(), public, receiver, name, params)?);
        }
        if methods.is_empty() {
            return Err(error("E_IMPL: an impl block needs at least one method"));
        }
        Ok(methods)
    }
    /// `name = e`, `a.b = e`, `rows[i].x = e` and the same with `++`.
    pub(super) fn at_assignment(&self) -> bool {
        let token = |at: usize| self.tokens.get(at).map_or("", String::as_str);
        if !token(self.at).starts_with(|c: char| c.is_alphabetic() || c == '_') {
            return false;
        }
        let mut at = self.at + 1;
        loop {
            match token(at) {
                "=" | "++" => return true,
                "." => at += 2,
                "[" => {
                    let mut open = 0usize;
                    loop {
                        match token(at) {
                            "[" => open += 1,
                            "]" => open -= 1,
                            "" | ";" | "<eof>" => return false,
                            _ => {}
                        }
                        at += 1;
                        if open == 0 {
                            break;
                        }
                    }
                }
                _ => return false,
            }
        }
    }
    /// `for (x of xs)` in the spellings that borrow each element. Mutation
    /// is written `borrow! mut x` (atto-spec chapter 27, loops).
    pub(super) fn element_loop(&mut self) -> Result<Option<(String, bool)>, String> {
        let start = self.at;
        let mut exclusive = false;
        if self.eat("borrow!") {
            exclusive = self.eat("mut");
        } else if !self.eat("const") && !self.eat("val") {
            return Ok(None);
        }
        let borrowed = self.tokens[start] == "borrow!";
        if let Ok(name) = self.name() {
            if borrowed && self.eat(":") {
                self.ty(0)?;
            }
            if self.eat("of") || self.eat("in") {
                return Ok(Some((name, exclusive)));
            }
        }
        if borrowed {
            return Err(error("a borrowed loop variable needs `of` or `in`"));
        }
        self.at = start;
        Ok(None)
    }
}

/// The hidden class behind `InvertedArray<class>`.
fn store_class(class: &RawClass, orders: &[RawFunction]) -> RawClass {
    let int = || syntax("int", vec![]);
    let method = |name: &str, params: Vec<(TypeSyntax, String)>, body| RawFunction {
        name: name.into(),
        type_parameter: None,
        type_parameters: Vec::new(),
        copy: false,
        lifetimes: Vec::new(),
        public: Visibility::Public,
        receiver: Receiver {
            mode: ReceiverMode::Write,
            ..Receiver::implicit()
        },
        routine: false,
        suspends: false,
        static_method: false,
        params: params
            .into_iter()
            .map(|(ty, name)| Parameter {
                name,
                ty,
                loan: Loan::Default,
                rebind: false,
            })
            .collect(),
        result: syntax("void", vec![]),
        body,
    };
    let columns: Vec<Expr> = class
        .fields
        .iter()
        .map(|field| member(local("self"), &column(&field.name)))
        .collect();
    let values: Vec<(TypeSyntax, String)> = class
        .fields
        .iter()
        .enumerate()
        .map(|(at, field)| (field.ty.clone(), format!("$v{at}")))
        .collect();
    let push = columns
        .iter()
        .zip(&values)
        .map(|(column, (_, value))| invoke(column.clone(), "add", vec![local(value)]))
        .collect();
    let replace = columns
        .iter()
        .zip(&values)
        .map(|(column, (_, value))| {
            invoke(column.clone(), "set", vec![local("$row"), local(value)])
        })
        .collect();
    let mut erase = Vec::new();
    if let Some(first) = columns.first() {
        erase.push(Stmt::Let(
            "$last".into(),
            None,
            Expr::Binary(
                "-".into(),
                Box::new(member(first.clone(), "size")),
                Box::new(Expr::Int(1)),
            ),
            BindingFlavor::Read,
        ));
    }
    for column in &columns {
        let last = Expr::Index(Box::new(column.clone()), Box::new(local("$last")));
        erase.push(invoke(column.clone(), "set", vec![local("$row"), last]));
        erase.push(invoke(column.clone(), "pop", vec![]));
    }
    let (insert, remove) = ordered_edits(&columns, &values);
    let mut sorting = orders.to_vec();
    if !sorting.is_empty() {
        let order = (syntax("Array", vec![int()]), "$order".to_owned());
        let reorder = sort::reorder(&columns, &values);
        sorting.push(method("$reorder", vec![order], reorder));
    }
    let mut row_values = vec![(int(), "$row".to_owned())];
    row_values.extend(values.iter().cloned());
    RawClass {
        name: format!("{STORE_PREFIX}{}", class.name),
        type_parameters: Vec::new(),
        copy: false,
        public: class.public,
        value_type: false,
        inverted: false,
        fields: class
            .fields
            .iter()
            .map(|field| {
                let array = syntax("Array", vec![field.ty.clone()]);
                RawField {
                    name: column(&field.name),
                    ty: array.clone(),
                    public: Visibility::Private,
                    mutable: false,
                    writable_ref: true,
                    init: Some(Expr::New(array, Vec::new())),
                }
            })
            .collect(),
        methods: [
            method("$push", values, push),
            method("$replace", row_values.clone(), replace),
            method("$insert", row_values, insert),
            method("erase_swap", vec![(int(), "$row".into())], erase),
            method("remove_at", vec![(int(), "$row".into())], remove),
        ]
        .into_iter()
        .chain(sorting)
        .collect(),
        constructor: None,
        extends: None,
        implements: Vec::new(),
    }
}

/// The bodies of `insert` and `remove_at`, which keep the order of the rows.
/// Both read row `$row` first, so a wrong index fails before anything moves.
fn ordered_edits(columns: &[Expr], values: &[(TypeSyntax, String)]) -> (Vec<Stmt>, Vec<Stmt>) {
    let Some(first) = columns.first() else {
        return (Vec::new(), Vec::new());
    };
    let operation = |op: &str, left: Expr, right: Expr| {
        Expr::Binary(op.into(), Box::new(left), Box::new(right))
    };
    let beside = |op: &str| operation(op, local("$at"), Expr::Int(1));
    let at = |column: &Expr, index| Expr::Index(Box::new(column.clone()), Box::new(index));
    let bind = |name: &str, value| Stmt::Let(name.into(), None, value, BindingFlavor::Read);
    let size = || member(first.clone(), "size");
    // Each column moves on its own, one cell after the other.
    let shift = |column: &Expr, start: Expr, more: Expr, step: &str, source: &str| {
        Stmt::For(
            Box::new(Stmt::Let("$at".into(), None, start, BindingFlavor::Rebind)),
            more,
            vec![Stmt::Set(local("$at"), beside(step))],
            vec![invoke(
                column.clone(),
                "set",
                vec![local("$at"), at(column, beside(source))],
            )],
        )
    };
    let mut insert = vec![
        bind("$size", size()),
        Stmt::If(
            operation("!=", local("$row"), local("$size")),
            vec![bind("$found", at(first, local("$row")))],
            Vec::new(),
        ),
    ];
    let mut remove = vec![
        bind("$found", at(first, local("$row"))),
        bind("$last", operation("-", size(), Expr::Int(1))),
    ];
    for (column, (_, value)) in columns.iter().zip(values) {
        insert.push(invoke(column.clone(), "add", vec![local(value)]));
        let more = operation(">", local("$at"), local("$row"));
        insert.push(shift(column, local("$size"), more, "-", "-"));
        insert.push(invoke(
            column.clone(),
            "set",
            vec![local("$row"), local(value)],
        ));
        let more = operation("<", local("$at"), local("$last"));
        remove.push(shift(column, local("$row"), more, "+", "+"));
        remove.push(invoke(column.clone(), "pop", vec![]));
    }
    (insert, remove)
}

/// Adds one store for each inverted class and for each other class written
/// as `InvertedArray<T>`, beside the class it stores.
pub(super) fn add_store_classes(units: &mut [RawUnit]) -> Result<(), String> {
    let orders = if units.iter().any(|unit| unit.sorts) {
        sort::orders()?
    } else {
        Vec::new()
    };
    let mut stored: Vec<(usize, String)> = Vec::new();
    for (unit, raw) in units.iter().enumerate() {
        stored.extend(
            raw.classes
                .iter()
                .filter(|class| class.inverted)
                .map(|class| (unit, class.name.clone())),
        );
        stored.extend(raw.stores.iter().filter_map(|ty| {
            match ty.name.as_slice() {
                [name] => Some(namespace::type_home(units, unit, name)),
                [module, name] => {
                    let owner = raw.imports.get(module);
                    owner.and_then(|owner| namespace::member(units, *owner, name))
                }
                path => generics::placed_name(path)
                    .ok()
                    .flatten()
                    .map(|(unit, name)| namespace::type_home(units, unit, &name)),
            }
        }));
    }
    for (unit, name) in stored {
        let classes = &mut units[unit].classes;
        let store = format!("{STORE_PREFIX}{name}");
        if classes.iter().any(|class| class.name == store) {
            continue;
        }
        // An unknown name is reported where its type is resolved.
        if let Some(class) = classes.iter().find(|class| class.name == name) {
            let class = store_class(class, &orders);
            classes.push(class);
        }
    }
    Ok(())
}

impl Declarations {
    /// Joins each class with its store, before any type is resolved.
    pub(super) fn register_stores(&mut self) {
        for ((unit, name), store) in &self.class_names {
            if let Some(name) = name.strip_prefix(STORE_PREFIX) {
                let row = self.class_names[&(*unit, name.to_owned())];
                self.classes[row].store = Some(*store);
                self.classes[*store].rows = Some(row);
            }
        }
    }
    pub(super) fn store_type(&self, unit: usize, ty: &TypeSyntax) -> Result<Option<Ty>, String> {
        if ty.name.as_slice() != ["InvertedArray"] {
            return Ok(None);
        }
        let [row] = ty.args.as_slice() else {
            return Err(error("InvertedArray requires one class or struct"));
        };
        let row = self.resolve_type(unit, row)?;
        let store = match row {
            Ty::Class(class) => self.classes[class].store,
            _ => None,
        };
        store.map(|store| Some(Ty::Class(store))).ok_or_else(|| {
            error("E_INVERTED_ELEMENT: InvertedArray stores the fields of a class or struct")
        })
    }
    /// The class whose rows `ty` stores.
    pub(super) fn stored_rows(&self, ty: Ty) -> Option<usize> {
        match ty {
            Ty::Class(class) => self.classes[class].rows,
            _ => None,
        }
    }
    /// `Array<T>` keeps its own layout, so it cannot hold an inverted `T`.
    pub(super) fn check_array_element(&self, element: Ty) -> Result<(), String> {
        if let Ty::Class(class) = element
            && self.classes[class].inverted
        {
            let name = &self.classes[class].name;
            return Err(error(format!(
                "E_INVERTED_COLLECTION: {name} is stored in columns; write InvertedArray<{name}>, not Array<{name}>"
            )));
        }
        Ok(())
    }
    /// Every field of a stored class is one fixed-width column.
    pub(super) fn check_stored_fields(&self, class: usize, fields: &[Field]) -> Result<(), String> {
        if self.classes[class].store.is_none() {
            return Ok(());
        }
        let name = &self.classes[class].name;
        if fields.is_empty() {
            return Err(error(format!("E_INVERTED_FIELD: {name} has no fields")));
        }
        for field in fields {
            if !matches!(
                field.ty,
                Ty::Int | Ty::Double | Ty::Bool | Ty::Text | Ty::Enum(_)
            ) {
                return Err(error(format!(
                    "E_INVERTED_FIELD: field {} of {name} cannot be a column; columns hold int, double, bool, String or a plain enum",
                    field.name
                )));
            }
        }
        Ok(())
    }
    /// The declaration behind a callable index, also for its row variants.
    pub(super) fn callable(&self, index: usize) -> &Signature {
        let base = match index.checked_sub(self.functions.len()) {
            Some(at) => self.variants.0.borrow()[at].base,
            None => index,
        };
        &self.functions[base]
    }
    /// The signature of a row variant requested so far.
    pub(super) fn variant(&self, index: usize) -> Option<Rc<Signature>> {
        let at = index.checked_sub(self.functions.len())?;
        let variants = self.variants.0.borrow();
        variants.get(at).map(|variant| variant.signature.clone())
    }
    fn request_variant(&self, base: usize, mask: u64) -> Result<usize, String> {
        let mut variants = self.variants.0.borrow_mut();
        if let Some(at) = variants
            .iter()
            .position(|known| known.base == base && known.mask == mask)
        {
            return Ok(self.functions.len() + at);
        }
        let index = self.functions.len() + variants.len();
        if index >= MAX_FUNCTIONS {
            return Err(error("function graph limit"));
        }
        let signature = &self.functions[base];
        if signature.suspends || signature.routine {
            return Err(error(format!(
                "E_INVERTED_SUSPEND: {} may suspend, so it cannot borrow a stored row; pass snapshot()",
                signature.name
            )));
        }
        if signature.named_lifetime.is_some() || signature.actor.is_some() {
            return Err(error(format!(
                "E_INVERTED_ESCAPE: {} cannot take a stored row; pass snapshot()",
                signature.name
            )));
        }
        let mut params = signature.params.clone();
        for (at, param) in params.iter_mut().enumerate() {
            if mask >> at & 1 == 1 {
                let Ty::Class(class) = param.ty else {
                    return Err(error("row place for a parameter that is not an object"));
                };
                if param.rebind {
                    return Err(error(format!(
                        "E_INVERTED_ESCAPE: {} may replace {}, so it cannot take a stored row; pass snapshot()",
                        signature.name, param.name
                    )));
                }
                param.ty = Ty::Row(class);
            }
        }
        let mut result = signature.result;
        if mask & INTO_STORE != 0 {
            let class = signature
                .constructor
                .ok_or_else(|| error("row constructor"))?;
            let store = self.classes[class].store.expect("stored class");
            params.insert(
                0,
                Formal {
                    name: STORE_PARAMETER.into(),
                    ty: Ty::Class(store),
                    loan: Loan::BorrowMut,
                    declared: Loan::BorrowMut,
                    transfer: false,
                    rebind: false,
                },
            );
            result = Ty::Void;
        }
        variants.push(Variant {
            base,
            mask,
            signature: Rc::new(Signature {
                copy: signature.copy,
                checked_on_call: false,
                instance_receiver: signature.instance_receiver,
                implicit_receiver: false,
                name: format!("{} on stored rows", signature.name),
                unit: signature.unit,
                owner: signature.owner,
                constructor: signature.constructor,
                public: signature.public,
                routine: false,
                suspends: false,
                actor: None,
                params,
                result,
                named_lifetime: None,
                body: signature.body.clone(),
            }),
        });
        Ok(index)
    }
    /// A method of an inverted class always runs on rows, so each one is
    /// checked that way even when the program never calls it.
    pub(super) fn request_row_methods(&self) -> Result<(), String> {
        for (index, signature) in self.functions.iter().enumerate() {
            if let Some(class) = signature.owner
                && self.classes[class].inverted
                && !signature.checked_on_call
                && signature.constructor.is_none()
                && !signature.suspends
                && !signature.routine
                && signature
                    .params
                    .first()
                    .is_some_and(|param| param.name == "self")
            {
                self.request_variant(index, 1)?;
            }
        }
        Ok(())
    }
}

/// Whether evaluating `expr` twice could run guest code twice.
pub(super) fn calls(expr: &Expr) -> bool {
    match expr {
        Expr::Name(_) | Expr::Int(_) | Expr::Bool(_) | Expr::Text(_) => false,
        Expr::Member(inner, _) | Expr::Prefix(_, inner) => calls(inner),
        Expr::Index(left, right) | Expr::Binary(_, left, right) => calls(left) || calls(right),
        _ => true,
    }
}
impl Signature {
    /// Machine parameters; a row place takes two.
    pub(super) fn operands(&self) -> usize {
        let rows = self
            .params
            .iter()
            .filter(|param| matches!(param.ty, Ty::Row(_)));
        self.params.len() + rows.count()
    }
}

/// Splits each row place into the two arguments its callee declares.
fn flatten(values: Vec<Value>) -> Vec<Value> {
    let mut flat = Vec::with_capacity(values.len());
    for value in values {
        match value {
            Value::Row(store, index) => flat.extend([*store, *index]),
            value => flat.push(value),
        }
    }
    flat
}

impl Checker<'_> {
    fn cell(store: usize, field: usize, place: Value, index: Value) -> Value {
        Value::ArrayGet(
            Box::new(Value::Field(store, field, Box::new(place))),
            Box::new(index),
        )
    }
    fn store_of(&self, class: usize) -> usize {
        self.declarations.classes[class]
            .store
            .expect("row of a store")
    }
    /// The locals of a bound row are its store and, next to it, its index.
    pub(super) fn bound_row(index: usize) -> Value {
        Value::Row(
            Box::new(Value::Local(index)),
            Box::new(Value::Local(index + 1)),
        )
    }
    fn unwrap_row(value: Value) -> Result<(Value, Value), String> {
        match value {
            Value::Row(store, index) => Ok((*store, *index)),
            _ => Err(error("row place expected")),
        }
    }
    /// Evaluates a row place once and fails when the row does not exist.
    fn resolve_row(
        &mut self,
        class: usize,
        row: Value,
        code: &mut Vec<Instruction>,
    ) -> Result<(usize, usize), String> {
        let (place, index) = Self::unwrap_row(row)?;
        if let (Value::Local(place), Value::Local(index)) = (&place, &index)
            && *index == *place + 1
            && self.checked_rows.contains(place)
        {
            return Ok((*place, *index));
        }
        let store = self.store_of(class);
        let place_local = self.hidden_local(Ty::Class(store))?;
        let index_local = self.hidden_local(Ty::Int)?;
        code.push(Instruction::Let(place_local, place));
        code.push(Instruction::Let(index_local, index));
        code.push(Instruction::Eval(Self::cell(
            store,
            0,
            Value::Local(place_local),
            Value::Local(index_local),
        )));
        self.uses_arrays = true;
        self.checked_rows.insert(place_local);
        Ok((place_local, index_local))
    }
    pub(super) fn row_place(
        &mut self,
        store: TypedValue,
        class: usize,
        index: Value,
        projection: bool,
    ) -> Result<TypedValue, String> {
        if store.access == Access::Own {
            return Err(error("E_INVERTED_ESCAPE: row of a temporary InvertedArray"));
        }
        self.uses_arrays = true;
        Ok(TypedValue {
            ty: Ty::Row(class),
            access: Access::Read,
            writable: projection && store.writable,
            value: Value::Row(Box::new(store.value), Box::new(index)),
            ..store
        })
    }
    fn stored_field(&self, class: usize, name: &str) -> Result<(usize, Field), String> {
        let declared = &self.declarations.classes[class];
        let (index, field) = declared
            .fields
            .iter()
            .enumerate()
            .find(|(_, field)| field.name == name)
            .ok_or_else(|| error(format!("unknown field {name}")))?;
        if !self.sees_field(class, field) {
            return Err(error(format!("private field {name}")));
        }
        Ok((index, field.clone()))
    }
    /// A struct is plain data inside its own module.
    pub(super) fn sees_field(&self, class: usize, field: &Field) -> bool {
        let declared = &self.declarations.classes[class];
        self.opens(field.public, declared.unit)
            || self.signature.owner == Some(class)
            || (declared.value_type && declared.unit == self.signature.unit)
    }
    pub(super) fn row_field(
        &mut self,
        row: TypedValue,
        class: usize,
        name: &str,
    ) -> Result<TypedValue, String> {
        let (at, field) = self.stored_field(class, name)?;
        let (place, index) = Self::unwrap_row(row.value)?;
        Ok(TypedValue::plain(
            field.ty,
            Self::cell(self.store_of(class), at, place, index),
        ))
    }
    /// `set row.field <- value`. The row is evaluated first, then the value.
    pub(super) fn set_row_field(
        &mut self,
        scope: &mut Scope,
        row: TypedValue,
        name: &str,
        value: &Expr,
        before: &HashSet<usize>,
    ) -> Result<Instruction, String> {
        let Ty::Row(class) = row.ty else {
            return Err(error("row place expected"));
        };
        let (at, field) = self.stored_field(class, name)?;
        if !field.mutable {
            return Err(error(format!(
                "E_IMMUTABLE: field {name} is not declared `let`"
            )));
        }
        let suspensions = self.suspension_count;
        let value = self
            .expression_expected(scope, value, Some(field.ty))?
            .expect(field.ty, false)?;
        if suspensions != self.suspension_count {
            return Err(error(
                "E_INVERTED_SUSPEND: a row is not borrowed across a suspension; bind the awaited value first",
            ));
        }
        let row = self.acquire_write(scope, row, before)?;
        let (place, index) = Self::unwrap_row(row.value)?;
        self.uses_arrays = true;
        self.uses_array_set = true;
        Ok(Instruction::Eval(Value::ArraySet(
            Box::new(Value::Field(self.store_of(class), at, Box::new(place))),
            Box::new(index),
            Box::new(value),
            field.ty,
        )))
    }
    /// Gives the name just bound to `index` the second local of a row.
    pub(super) fn bind_row_index(&mut self, class: usize, index: usize) -> Result<(), String> {
        self.local_types[index] = Ty::Class(self.store_of(class));
        self.checked_rows.insert(index);
        if self.hidden_local(Ty::Int)? != index + 1 {
            return Err(error("row locals are not adjacent"));
        }
        Ok(())
    }
    /// Only an ordinary call can lend a stored row.
    pub(super) fn no_rows(values: &[Value]) -> Result<(), String> {
        if values.iter().any(|value| matches!(value, Value::Row(..))) {
            return Err(error(
                "E_INVERTED_ESCAPE: this call cannot take a stored row; pass snapshot()",
            ));
        }
        Ok(())
    }
    /// Binds a row to the two locals of a name bound by `bind`.
    pub(super) fn bind_row(
        &mut self,
        class: usize,
        bound: usize,
        row: Value,
        code: &mut Vec<Instruction>,
    ) -> Result<(), String> {
        let (place, index) = Self::unwrap_row(row)?;
        code.push(Instruction::Let(bound, place));
        code.push(Instruction::Let(bound + 1, index));
        code.push(Instruction::Eval(Self::cell(
            self.store_of(class),
            0,
            Value::Local(bound),
            Value::Local(bound + 1),
        )));
        Ok(())
    }
    pub(super) fn store_size(&mut self, store: TypedValue) -> Result<TypedValue, String> {
        let Ty::Class(class) = store.ty else {
            return Err(error("InvertedArray expected"));
        };
        self.uses_arrays = true;
        let first = Value::Field(class, 0, Box::new(store.value));
        Ok(TypedValue::plain(
            Ty::Int,
            Value::ArraySize(Box::new(first)),
        ))
    }
    /// `for (const row of rows)`: the name is a row place, so the body is
    /// ordinary object code over the columns. The loan of the store lasts for
    /// the whole loop, so its size cannot change. The store may be a field of
    /// a local: then only that field is lent.
    pub(super) fn row_statement(
        &mut self,
        scope: &mut Scope,
        name: &str,
        exclusive: bool,
        (store, lent_field): (TypedValue, Option<usize>),
        class: usize,
        body: &[Stmt],
    ) -> Result<Instruction, String> {
        if store.access == Access::Own || (exclusive && store.root.is_none()) {
            return Err(error(
                "E_INVERTED_ESCAPE: rows of a temporary InvertedArray",
            ));
        }
        let mut loop_scope = scope.clone();
        let (access, flavor) = if exclusive {
            (Access::Write, BindingFlavor::MutableValue)
        } else {
            (Access::Read, BindingFlavor::Read)
        };
        let bound = self.bind(
            &mut loop_scope,
            name.into(),
            Ty::Row(class),
            access,
            flavor,
            store.root,
        )?;
        if let Some(row) = loop_scope.get_mut(name) {
            row.loan_field = lent_field;
        }
        self.bind_row_index(class, bound)?;
        self.enter_loop_edges();
        let (mut body, terminates) = self.arm(&mut loop_scope, body)?;
        let edges = self.leave_loop_edges(terminates)?;
        if !terminates {
            body.extend(self.check_loop_backedge(scope, &loop_scope)?);
        }
        if let Some(continuing) = &edges.continues {
            self.check_loop_continue(scope, continuing)?;
        }
        if let Some(breaking) = &edges.breaks {
            Self::merge_moves(scope, breaking);
        }
        self.row_loop(class, bound, store.value, body)
    }
    /// The loop header that walks `store` with the locals of `bound`.
    fn row_loop(
        &mut self,
        class: usize,
        bound: usize,
        store: Value,
        body: Vec<Instruction>,
    ) -> Result<Instruction, String> {
        let count = self.hidden_local(Ty::Int)?;
        self.uses_arrays = true;
        let first = Value::Field(self.store_of(class), 0, Box::new(Value::Local(bound)));
        let row = || Box::new(Value::Local(bound + 1));
        Ok(Instruction::For(
            vec![
                Instruction::Let(bound, store),
                Instruction::Let(bound + 1, Value::Int(0)),
                Instruction::Let(count, Value::ArraySize(Box::new(first))),
            ],
            Value::Binary(Binary::Lt, row(), Box::new(Value::Local(count))),
            vec![Instruction::Set(
                bound + 1,
                Value::Binary(Binary::Add, row(), Box::new(Value::Int(1))),
            )],
            body,
            LoopScratch::None,
        ))
    }
    /// A detached object holding the fields of one row.
    pub(super) fn snapshot(&mut self, class: usize, row: Value) -> Result<TypedValue, String> {
        let mut code = Vec::new();
        let (place, index) = self.resolve_row(class, row, &mut code)?;
        let store = self.store_of(class);
        let fields = &self.declarations.classes[class].fields;
        let mut mask = 0;
        let values = fields
            .iter()
            .enumerate()
            .map(|(at, field)| {
                if field.mutable {
                    mask |= 1 << at;
                }
                Self::cell(store, at, Value::Local(place), Value::Local(index))
            })
            .collect();
        self.uses_text |= fields.iter().any(|field| field.ty == Ty::Text);
        self.uses_arrays = true;
        let object = Value::New(class, mask, values);
        Ok(TypedValue::owned(
            Ty::Class(class),
            if code.is_empty() {
                object
            } else {
                Value::Block(code, Box::new(object))
            },
        ))
    }
    /// Resolves a call whose arguments may be row places.
    pub(super) fn row_call(
        &mut self,
        base: usize,
        actuals: Vec<Value>,
        slots: Option<Vec<usize>>,
    ) -> Result<Value, String> {
        let slot = |at: usize| slots.as_ref().map_or(at, |slots| slots[at]);
        let mask = actuals.iter().enumerate().fold(0u64, |mask, (at, value)| {
            mask | u64::from(matches!(value, Value::Row(..))) << slot(at)
        });
        let index = if mask == 0 {
            base
        } else {
            self.declarations.request_variant(base, mask)?
        };
        let mut checked = Vec::with_capacity(actuals.len());
        for (at, value) in actuals.into_iter().enumerate() {
            checked.push(if matches!(value, Value::Row(..)) {
                let Ty::Class(class) = self.declarations.functions[base].params[slot(at)].ty else {
                    return Err(error("row place for a parameter that is not an object"));
                };
                let mut code = Vec::new();
                let (place, row) = self.resolve_row(class, value, &mut code)?;
                Value::Row(
                    Box::new(if code.is_empty() {
                        Value::Local(place)
                    } else {
                        Value::Block(code, Box::new(Value::Local(place)))
                    }),
                    Box::new(Value::Local(row)),
                )
            } else {
                value
            });
        }
        let Some(slots) = slots else {
            return Ok(Value::Call(index, flatten(checked)));
        };
        // A row takes two parameters, which moves every later slot.
        let position = |slot: usize| slot + (mask & ((1u64 << slot) - 1)).count_ones() as usize;
        let mut wide = Vec::new();
        for slot in slots {
            wide.push(position(slot));
            if mask >> slot & 1 == 1 {
                wide.push(position(slot) + 1);
            }
        }
        Ok(Value::CallOrdered(index, flatten(checked), wide))
    }
    /// `S { field: value }`, evaluated in the order written.
    pub(super) fn struct_literal(
        &mut self,
        scope: &mut Scope,
        expr: &Expr,
    ) -> Result<Option<TypedValue>, String> {
        let Expr::Variant(callee, _) = expr else {
            return Ok(None);
        };
        let named = |name| TypeSyntax {
            name,
            args: Vec::new(),
            lifetime: None,
        };
        let syntax = match callee.as_ref() {
            Expr::Type(ty) => ty.clone(),
            Expr::Name(name) => named(vec![name.clone()]),
            Expr::Member(module, name) => match module.as_ref() {
                Expr::Name(module)
                    if self.declarations.units[self.signature.unit]
                        .imports
                        .get(module)
                        .is_some_and(|unit| {
                            self.declarations
                                .class_names
                                .contains_key(&(*unit, name.clone()))
                        }) =>
                {
                    named(vec![module.clone(), name.clone()])
                }
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        let ty = self
            .declarations
            .resolve_type(self.signature.unit, &syntax)?;
        let Ty::Class(class) = ty else {
            return Err(error("a field literal builds a struct"));
        };
        let mut code = Vec::new();
        let values = self.literal_values(scope, class, expr, &mut code)?;
        let mask = self.mutable_mask(class);
        Ok(Some(TypedValue::owned(
            ty,
            Value::Block(code, Box::new(Value::New(class, mask, values))),
        )))
    }
    pub(super) fn mutable_mask(&self, class: usize) -> u64 {
        self.declarations.classes[class]
            .fields
            .iter()
            .enumerate()
            .fold(0, |mask, (at, field)| mask | u64::from(field.mutable) << at)
    }
    fn literal_values(
        &mut self,
        scope: &mut Scope,
        class: usize,
        literal: &Expr,
        code: &mut Vec<Instruction>,
    ) -> Result<Vec<Value>, String> {
        let Expr::Variant(_, written) = literal else {
            return Err(error("field literal expected"));
        };
        let declared = &self.declarations.classes[class];
        if !declared.value_type {
            return Err(error(format!(
                "{} is a class; build it with `new {}(...)`",
                declared.name, declared.name
            )));
        }
        let mut values = vec![None; declared.fields.len()];
        for (name, value) in written {
            let (at, field) = self.stored_field(class, name)?;
            let value = self
                .expression_expected(scope, value, Some(field.ty))?
                .expect(field.ty, field.ty.owner())?;
            let local = self.hidden_local(field.ty)?;
            code.push(Instruction::Let(local, value));
            values[at] = Some(Value::Local(local));
        }
        values
            .into_iter()
            .zip(&declared.fields)
            .map(|(value, field)| {
                value.ok_or_else(|| {
                    error(format!(
                        "field {} of {} has no value",
                        field.name, declared.name
                    ))
                })
            })
            .collect()
    }
    /// The field values of a new row. Only a finished object that already
    /// exists is read back; every other form goes straight to the columns.
    fn row_values(
        &mut self,
        scope: &mut Scope,
        class: usize,
        args: &[Expr],
        code: &mut Vec<Instruction>,
    ) -> Result<Vec<Value>, String> {
        let fields = self.declarations.classes[class].fields.clone();
        let explicit = self.declarations.constructors.contains_key(&class);
        let whole = args.len() == 1
            && match &args[0] {
                Expr::New(..) | Expr::Variant(..) => true,
                Expr::Prefix(op, _) => op == "take!",
                Expr::Int(_) | Expr::Bool(_) | Expr::Text(_) => false,
                _ => fields.len() != 1,
            };
        if !whole {
            // Positional fields, in declaration order.
            if explicit || args.len() != fields.len() {
                return Err(error(format!(
                    "E_INVERTED_ROW: {} expects one {} or its {} field values",
                    "InvertedArray",
                    self.declarations.classes[class].name,
                    fields.len()
                )));
            }
            for field in &fields {
                self.stored_field(class, &field.name)?;
            }
            return args
                .iter()
                .zip(&fields)
                .map(|(arg, field)| {
                    self.expression_expected(scope, arg, Some(field.ty))?
                        .expect(field.ty, false)
                })
                .collect();
        }
        if matches!(&args[0], Expr::Variant(..)) {
            // Resolve the written name before its fields are used.
            let literal = self
                .struct_literal(scope, &args[0])?
                .ok_or_else(|| error("a field literal builds a struct"))?;
            if literal.ty != Ty::Class(class) {
                return Err(error("E_INVERTED_ROW: literal of another type"));
            }
            let Value::Block(steps, object) = literal.value else {
                unreachable!("struct literal")
            };
            let Value::New(_, _, values) = *object else {
                unreachable!("struct literal")
            };
            code.extend(steps);
            return Ok(values);
        }
        let object = self
            .expression_expected(scope, &args[0], Some(Ty::Class(class)))?
            .expect(Ty::Class(class), true)?;
        if let Value::New(_, _, values) = object {
            return Ok(values);
        }
        let local = self.hidden_local(Ty::Class(class))?;
        code.push(Instruction::Let(local, object));
        self.uses_text |= fields.iter().any(|field| field.ty == Ty::Text);
        Ok(self.object_fields(class, local))
    }
    fn object_fields(&self, class: usize, object: usize) -> Vec<Value> {
        let object = || Box::new(Value::Local(object));
        self.declarations.classes[class]
            .fields
            .iter()
            .enumerate()
            .map(|(at, field)| match field.ty {
                Ty::Text => Value::TextField(class, at, object()),
                _ => Value::Field(class, at, object()),
            })
            .collect()
    }
    fn store_method(&self, store: usize, name: &str, arity: usize) -> usize {
        self.declarations.method_names[&(store, name.to_owned(), arity)]
    }
    /// Operations of `InvertedArray<class>`. `None` is an ordinary method.
    pub(super) fn store_call(
        &mut self,
        scope: &mut Scope,
        receiver: &mut TypedValue,
        name: &str,
        args: &[Expr],
        previous_reads: &HashSet<usize>,
    ) -> Result<Option<TypedValue>, String> {
        let Some(class) = self.declarations.stored_rows(receiver.ty) else {
            return Ok(None);
        };
        let store = self.store_of(class);
        let take = |receiver: &mut TypedValue| {
            std::mem::replace(receiver, TypedValue::plain(Ty::Void, Value::Int(0)))
        };
        let field_name = |expr: &Expr| match expr {
            Expr::Name(name) => Some(name.clone()),
            _ => None,
        };
        Ok(Some(match (name, args) {
            ("push" | "add", _) => {
                if let [arg @ Expr::New(ty, _)] = args
                    && self.declarations.constructors.contains_key(&class)
                    && self.declarations.resolve_type(self.signature.unit, ty)? == Ty::Class(class)
                {
                    let built = self.expression(scope, arg)?;
                    let receiver = self.acquire_write(scope, take(receiver), previous_reads)?;
                    let Value::Call(constructor, values) = built.value else {
                        return Err(error("row constructor"));
                    };
                    // The constructor may itself be a variant that reads rows.
                    let (base, mask) = self.variant_key(constructor);
                    let index = self.declarations.request_variant(base, mask | INTO_STORE)?;
                    let mut actuals = vec![receiver.value];
                    actuals.extend(values);
                    return Ok(Some(TypedValue::plain(
                        Ty::Void,
                        Value::Call(index, actuals),
                    )));
                }
                let mut code = Vec::new();
                let values = self.row_values(scope, class, args, &mut code)?;
                let receiver = self.acquire_write(scope, take(receiver), previous_reads)?;
                self.append_row(store, receiver.value, values, code)
            }
            ("get", [index]) => {
                let index = self.expression(scope, index)?.expect(Ty::Int, false)?;
                self.row_place(take(receiver), class, index, false)?
            }
            ("get", [index, field]) => {
                let field = field_name(field)
                    .ok_or_else(|| error("InvertedArray.get takes a field name"))?;
                let index = self.expression(scope, index)?.expect(Ty::Int, false)?;
                let row = self.row_place(take(receiver), class, index, false)?;
                self.row_field(row, class, &field)?
            }
            ("set", [index, field, value]) => {
                let field = field_name(field)
                    .ok_or_else(|| error("InvertedArray.set takes a field name"))?;
                let index = self.expression(scope, index)?.expect(Ty::Int, false)?;
                let row = self.row_place(take(receiver), class, index, true)?;
                let set = self.set_row_field(scope, row, &field, value, previous_reads)?;
                TypedValue::plain(Ty::Void, Value::Block(vec![set], Box::new(Value::Int(0))))
            }
            ("insert", [index, row @ ..]) if !row.is_empty() => {
                self.uses_arrays = true;
                self.store_row(scope, take(receiver), "$insert", index, row, previous_reads)?
            }
            ("set", [index, row]) => {
                let row = std::slice::from_ref(row);
                self.store_row(
                    scope,
                    take(receiver),
                    "$replace",
                    index,
                    row,
                    previous_reads,
                )?
            }
            ("snapshot", [index]) => {
                let index = self.expression(scope, index)?.expect(Ty::Int, false)?;
                let row = self.row_place(take(receiver), class, index, false)?;
                self.snapshot(class, row.value)?
            }
            ("sort_by_key", [_]) => {
                return Err(error(
                    "E_SORT_KEY: sort_by_key is a statement on a variable or a field that holds the rows",
                ));
            }
            (
                "erase_swap" | "remove_at" | "$reorder" | "$ordered_int" | "$ordered_bool"
                | "$ordered_double" | "$ordered_text",
                _,
            ) => {
                // An ordinary method; its bodies are declared with the store.
                self.uses_arrays = true;
                return Ok(None);
            }
            _ => {
                return Err(error(format!(
                    "unsupported InvertedArray operation {name} with {} arguments",
                    args.len()
                )));
            }
        }))
    }
    /// Calls `method` of the store with an index and the fields of one row.
    fn store_row(
        &mut self,
        scope: &mut Scope,
        receiver: TypedValue,
        method: &str,
        index: &Expr,
        row: &[Expr],
        previous_reads: &HashSet<usize>,
    ) -> Result<TypedValue, String> {
        let (Some(store), Some(class)) = (
            match receiver.ty {
                Ty::Class(store) => Some(store),
                _ => None,
            },
            self.declarations.stored_rows(receiver.ty),
        ) else {
            return Err(error("row store"));
        };
        let index = self.expression(scope, index)?.expect(Ty::Int, false)?;
        let at = self.hidden_local(Ty::Int)?;
        let mut code = vec![Instruction::Let(at, index)];
        let values = self.row_values(scope, class, row, &mut code)?;
        let receiver = self.acquire_write(scope, receiver, previous_reads)?;
        let method = self.store_method(store, method, values.len() + 1);
        let mut actuals = vec![receiver.value, Value::Local(at)];
        actuals.extend(values);
        Ok(TypedValue::plain(
            Ty::Void,
            Value::Block(code, Box::new(Value::Call(method, actuals))),
        ))
    }
    fn append_row(
        &mut self,
        store: usize,
        receiver: Value,
        values: Vec<Value>,
        code: Vec<Instruction>,
    ) -> TypedValue {
        self.uses_arrays = true;
        let push = self.store_method(store, "$push", values.len());
        let mut actuals = vec![receiver];
        actuals.extend(values);
        let call = Value::Call(push, actuals);
        TypedValue::plain(
            Ty::Void,
            if code.is_empty() {
                call
            } else {
                Value::Block(code, Box::new(call))
            },
        )
    }
    fn variant_key(&self, index: usize) -> (usize, u64) {
        match index.checked_sub(self.declarations.functions.len()) {
            Some(at) => {
                let variants = self.declarations.variants.0.borrow();
                (variants[at].base, variants[at].mask)
            }
            None => (index, 0),
        }
    }
    /// Ends a constructor: returns the object, or appends its fields to the
    /// store the caller passed.
    pub(super) fn finish_constructor(
        &mut self,
        scope: &Scope,
        class: usize,
        mask: u64,
        values: Vec<Value>,
        body: &mut Vec<Instruction>,
    ) {
        if let Some(target) = scope.get(STORE_PARAMETER) {
            let store = self.store_of(class);
            let push = self.append_row(store, Value::Local(target.index), values, Vec::new());
            body.push(Instruction::Eval(push.value));
            body.push(Instruction::Return(None));
        } else {
            body.push(Instruction::Return(Some(Value::New(class, mask, values))));
        }
    }
    /// Ends a constructor whose body used `self`, so the object exists.
    pub(super) fn finish_built(
        &mut self,
        scope: &Scope,
        class: usize,
        object: usize,
        body: &mut Vec<Instruction>,
    ) {
        if scope.contains_key(STORE_PARAMETER) {
            let values = self.object_fields(class, object);
            self.finish_constructor(scope, class, 0, values, body);
        } else {
            body.push(Instruction::Return(Some(Value::Local(object))));
        }
    }
    /// `InvertedArray<T>.with_capacity(n)`. The capacity is a hint; a
    /// negative one fails.
    pub(super) fn store_with_capacity(
        &mut self,
        scope: &mut Scope,
        callee: &Expr,
        args: &[Expr],
    ) -> Result<Option<TypedValue>, String> {
        let Expr::Member(receiver, name) = callee else {
            return Ok(None);
        };
        let Expr::Type(ty) = receiver.as_ref() else {
            return Ok(None);
        };
        if ty.name.as_slice() != ["InvertedArray"] {
            return Ok(None);
        }
        let ("with_capacity", [capacity]) = (name.as_str(), args) else {
            return Err(error("InvertedArray<T> is built by with_capacity(n)"));
        };
        let capacity = self.expression(scope, capacity)?.expect(Ty::Int, false)?;
        let store = self.expression(scope, &Expr::New(ty.clone(), Vec::new()))?;
        if matches!(capacity, Value::Int(0..)) {
            return Ok(Some(store));
        }
        if matches!(capacity, Value::Int(_) | Value::Unary(Unary::Negate, _)) {
            return Err(error("InvertedArray capacity is negative"));
        }
        self.uses_text = true;
        let hint = self.hidden_local(Ty::Int)?;
        let code = vec![
            Instruction::Let(hint, capacity),
            Instruction::If(
                Value::Binary(
                    Binary::Lt,
                    Box::new(Value::Local(hint)),
                    Box::new(Value::Int(0)),
                ),
                vec![Instruction::Panic(Value::Text(
                    "InvertedArray capacity is negative".into(),
                ))],
                Vec::new(),
            ),
        ];
        Ok(Some(TypedValue {
            value: Value::Block(code, Box::new(store.value)),
            ..store
        }))
    }
}
