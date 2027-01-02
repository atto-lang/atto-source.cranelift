//! Nominal enums: `define enum Msg { Run { id: int }, Stop }`, qualified
//! construction, equality by `eq`, and exhaustive `match ... over on ...`.
//!
//! An enum without fields is a scalar ordinal (`Ty::Enum`). Any other enum is
//! an immutable record of the ordinal followed by one cell per field
//! (`Ty::Data`). Variants share cells of the same kind and leave the others at
//! zero or "", so two values are equal exactly when all their cells are.
//!
//! An enum with a field that has an owner (`Ty::Owning`) is such a record too, but
//! it owns its fields: building a variant takes them, `match` on a name lends
//! them, and `match take! name` moves them into the arm. It is the only kind
//! that can contain itself, because the nested value is one cell, its handle.
use super::*;

const ENUM_SCHEMA: i64 = 1 << 27;
/// The ordinal, plus at most 31 cells after nested enums are flattened.
const MAX_CELLS: usize = 32;

/// One field of a variant: its name (none for `Count: int`) and its type.
pub(super) type RawField = (Option<String>, TypeSyntax);

#[derive(Clone)]
pub(super) struct RawEnum {
    pub(super) name: String,
    pub(super) public: Visibility,
    pub(super) type_parameters: Vec<generics::TypeParameter>,
    variants: Vec<(String, Vec<RawField>)>,
}
impl RawEnum {
    pub(super) fn export(&self) -> (&str, Visibility) {
        (&self.name, self.public)
    }
    pub(super) fn types_mut(&mut self) -> impl Iterator<Item = &mut TypeSyntax> {
        let fields = self.variants.iter_mut().flat_map(|(_, fields)| fields);
        fields.map(|(_, ty)| ty)
    }
    /// The fields of one variant.
    pub(super) fn fields(&self, variant: &str) -> Option<&[RawField]> {
        let mut variants = self.variants.iter();
        let (_, fields) = variants.find(|(name, _)| name == variant)?;
        Some(fields)
    }
}
struct Variant {
    name: String,
    /// Field name (none for `Count: int`), its type and its cells.
    fields: Vec<(Option<String>, Ty, Vec<usize>)>,
}
pub(super) struct Enum {
    public: Visibility,
    variants: Vec<Variant>,
    /// Kind of each cell; the first is the ordinal.
    cells: Vec<Ty>,
    /// A field has an owner, so the value has one as well.
    owning: bool,
}
impl Enum {
    pub(super) fn plain(names: &[&str]) -> Self {
        let variants = names.iter().map(|name| Variant {
            name: (*name).into(),
            fields: vec![],
        });
        Self {
            public: Visibility::Public,
            variants: variants.collect(),
            cells: vec![Ty::Int],
            owning: false,
        }
    }
    /// A record of one string that no source can construct or match.
    pub(super) fn text_record() -> Self {
        Self {
            public: Visibility::Private,
            variants: vec![Variant {
                name: "$record".into(),
                fields: vec![(Some("$text".into()), Ty::Text, vec![1])],
            }],
            cells: vec![Ty::Int, Ty::Text],
            owning: false,
        }
    }
}
#[derive(Clone, Debug)]
pub(super) struct Pattern {
    path: Vec<String>,
    payload: PatternPayload,
    alias: Option<String>,
    /// An int or bool literal instead of a variant.
    literal: Option<Literal>,
    guard: Option<Expr>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Literal {
    Int(i64),
    Bool(bool),
}
#[derive(Clone, Debug)]
enum PatternPayload {
    None,
    Named(Vec<String>),
    Single(String),
    /// `Ok(Some(v))`: the payload is a variant itself.
    Nested(Box<Pattern>),
}
type Arm<T> = (Pattern, T);

impl Pattern {
    pub(super) fn guard_mut(&mut self) -> Option<&mut Expr> {
        self.guard.as_mut()
    }
    pub(super) fn guard(&self) -> Option<&Expr> {
        self.guard.as_ref()
    }
    /// Every name this pattern binds.
    pub(super) fn names(&self) -> impl Iterator<Item = &String> {
        let mut last = &self.payload;
        while let PatternPayload::Nested(inner) = last {
            last = &inner.payload;
        }
        let payload = match last {
            PatternPayload::Named(names) => names.as_slice(),
            PatternPayload::Single(name) => std::slice::from_ref(name),
            PatternPayload::None | PatternPayload::Nested(_) => &[],
        };
        payload.iter().chain(&self.alias)
    }
    fn inner(&self) -> Option<&Self> {
        match &self.payload {
            PatternPayload::Nested(inner) => Some(inner),
            _ => None,
        }
    }
    /// The arms `Ok(v)` and `Full(v)` are also read for built-in outcomes.
    pub(super) fn single(name: &str, binding: Option<String>) -> Self {
        Self {
            path: vec![name.to_owned()],
            payload: binding.map_or(PatternPayload::None, PatternPayload::Single),
            alias: None,
            literal: None,
            guard: None,
        }
    }
}

/// One checked arm: its test, its bindings, its guard and its body.
type Lowered<'p, T> = (Value, Vec<(Ty, &'p str, Value)>, Option<&'p Expr>, &'p T);

/// Variants of an enum without fields, which is only a number.
const MAX_PLAIN_VARIANTS: usize = 256;
/// Variants inside variants in one pattern.
const MAX_PATTERN_DEPTH: usize = 16;

impl Parser {
    /// `define enum Name { A, B { x: int } }`, or `define enum Name as A = 1
    /// B: int = 2 end`.
    pub(super) fn enumeration(&mut self, public: Visibility) -> Result<RawEnum, String> {
        let name = self.name()?;
        let targets = self.targets.len();
        let type_parameters = self.type_parameters()?;
        let braces = self.eat("{");
        if !braces {
            self.need("as")?;
        }
        let close = if braces { "}" } else { "end" };
        let mut variants: Vec<(String, Vec<_>)> = Vec::new();
        let mut tags = HashSet::new();
        while !self.eat(close) {
            let variant = self.name()?;
            let mut fields = Vec::new();
            if self.eat("{") {
                while !self.eat("}") {
                    let field = self.name()?;
                    self.need(":")?;
                    if fields
                        .iter()
                        .any(|(known, _): &(Option<String>, _)| known.as_ref() == Some(&field))
                    {
                        return Err(error("E_DUPLICATE: duplicate enum field"));
                    }
                    fields.push((Some(field), self.ty(0)?));
                    if !self.eat(",") && self.peek() != "}" {
                        return Err(error("enum fields are separated by commas"));
                    }
                }
            } else if !braces && self.eat(":") {
                fields.push((None, self.ty(0)?));
            }
            if !braces && self.eat("=") {
                let Expr::Int(tag) = self.expr(8, 0)? else {
                    return Err(error("enum tag must be an integer literal"));
                };
                if !tags.insert(tag) {
                    return Err(error("E_DUPLICATE: duplicate enum tag"));
                }
            }
            if variants.iter().any(|(known, _)| *known == variant) {
                return Err(error("E_DUPLICATE: duplicate enum variant"));
            }
            variants.push((variant, fields));
            let plain = variants.iter().all(|(_, fields)| fields.is_empty());
            let limit = if plain {
                MAX_PLAIN_VARIANTS
            } else {
                MAX_FIELDS
            };
            if variants.len() > limit {
                return Err(error("enum variant limit"));
            }
            if !self.eat(",") && braces && self.peek() != close {
                return Err(error("enum variants are separated by commas"));
            }
        }
        if variants.is_empty() {
            return Err(error("enum requires a variant"));
        }
        if !type_parameters.is_empty() {
            self.no_targets_since(targets)?;
        }
        Ok(RawEnum {
            name,
            public,
            type_parameters,
            variants,
        })
    }
    /// Its names stay until `names_end`.
    pub(super) fn pattern(&mut self) -> Result<Pattern, String> {
        // `default ->` means `on _ ->`.
        if self.eat("default") {
            self.need("->")?;
            return Ok(Pattern {
                path: vec!["_".into()],
                payload: PatternPayload::None,
                alias: None,
                literal: None,
                guard: None,
            });
        }
        let arm = self.at;
        self.need("on")?;
        let literal = match self.peek() {
            "true" | "false" => Some(Literal::Bool(self.peek() == "true")),
            token if token == "-" || token.starts_with(|c: char| c.is_ascii_digit()) => {
                let negative = self.eat("-");
                let digits = crate::frontend::integer_digits(self.peek())?;
                let value: i64 = format!("{}{digits}", if negative { "-" } else { "" })
                    .parse()
                    .map_err(|_| error("integer literal"))?;
                Some(Literal::Int(value))
            }
            _ => None,
        };
        let (path, payload) = if literal.is_some() {
            self.at += 1;
            (Vec::new(), PatternPayload::None)
        } else {
            self.variant_pattern(0)?
        };
        let alias = if self.eat("as") {
            Some(self.name()?)
        } else {
            None
        };
        let mut pattern = Pattern {
            path,
            payload,
            alias,
            literal,
            guard: None,
        };
        self.names_pattern(arm, pattern.names().map(String::as_str));
        if self.eat("when") || self.eat("if") {
            pattern.guard = Some(self.expr(0, 0)?);
        }
        self.need("->")?;
        Ok(pattern)
    }
    /// Whether what stands in `Ok( )` is a variant and not a name for the value.
    pub(super) fn at_nested_pattern(&self) -> bool {
        self.peek() == "None"
            || self
                .tokens
                .get(self.at + 1)
                .is_some_and(|next| matches!(next.as_str(), "(" | "." | "{"))
    }
    /// `Some(v)`, `Color.red`, `Move { x, y }` or `Ok(Some(v))`.
    fn variant_pattern(&mut self, depth: usize) -> Result<(Vec<String>, PatternPayload), String> {
        if depth > MAX_PATTERN_DEPTH {
            return Err(error("pattern depth limit"));
        }
        let mut path = vec![self.name()?];
        while self.eat(".") {
            path.push(self.name()?);
        }
        let payload = if self.eat("{") {
            let mut names = Vec::new();
            while !self.eat("}") {
                let name = self.name()?;
                if names.contains(&name) {
                    return Err(error("E_DUPLICATE: duplicate pattern field"));
                }
                names.push(name);
                if !self.eat(",") && self.peek() != "}" {
                    return Err(error("pattern fields are separated by commas"));
                }
            }
            PatternPayload::Named(names)
        } else if self.eat("(") {
            let payload = if self.at_nested_pattern() {
                let (path, payload) = self.variant_pattern(depth + 1)?;
                PatternPayload::Nested(Box::new(Pattern {
                    path,
                    payload,
                    alias: None,
                    literal: None,
                    guard: None,
                }))
            } else {
                PatternPayload::Single(self.name()?)
            };
            self.need(")")?;
            payload
        } else {
            PatternPayload::None
        };
        Ok((path, payload))
    }
    /// The arms of a statement match, after `over`.
    pub(super) fn enum_arms(&mut self, depth: usize) -> Result<Vec<Arm<Vec<Stmt>>>, String> {
        let mut arms = Vec::new();
        while !self.eat("end") {
            let names = self.names_begin();
            let pattern = self.pattern()?;
            self.need("{")?;
            let body = self.statements(&["}"], depth + 1)?;
            self.names_end(names);
            self.need("}")?;
            self.eat(",");
            arms.push((pattern, body));
            if arms.len() > MAX_FIELDS {
                return Err(error("match arm limit"));
            }
        }
        self.eat(";");
        Ok(arms)
    }
    /// `match value over on A -> expression, ... end`.
    pub(super) fn value_match(&mut self, depth: usize) -> Result<Expr, String> {
        let head = self.at;
        self.need("match")?;
        let result = if self.eat("<") {
            let ty = self.ty(0)?;
            self.need(">")?;
            Some(ty)
        } else {
            None
        };
        let start = self.at;
        let reported = self.cover_binding(head);
        let returned = matches!(self.peek_at(head.saturating_sub(1)), "return" | "^");
        let subject = self.expr(0, depth + 1)?;
        self.cover_match(reported, start);
        self.need("over")?;
        let mut arms = Vec::new();
        while !self.eat("end") {
            let at = self.at;
            let names = self.names_begin();
            let pattern = self.pattern()?;
            let value = self.cover_value(at, returned, |parser| parser.expr(0, depth + 1))?;
            self.names_end(names);
            self.eat(",");
            arms.push((pattern, value));
            if arms.len() > MAX_FIELDS {
                return Err(error("match arm limit"));
            }
        }
        self.cover_close();
        Ok(Expr::Match(result, Box::new(subject), arms))
    }
    /// `Msg.Run({ id: 7 })`, which means `Msg.Run { id: 7 }`.
    pub(super) fn braced_case(&self, callee: &Expr) -> bool {
        let token = |at: usize| self.tokens.get(self.at + at).map_or("", String::as_str);
        matches!(callee, Expr::Member(_, name) if name.starts_with(char::is_uppercase))
            && token(0) == "("
            && token(1) == "{"
            && token(3) == ":"
    }
    /// `Msg.Run { id: 7 }`. A block never starts with `name :`.
    pub(super) fn variant_fields(
        &mut self,
        callee: Expr,
        depth: usize,
    ) -> Result<Result<Expr, Expr>, String> {
        let token = |at: usize| self.tokens.get(self.at + at).map_or("", String::as_str);
        let named = match &callee {
            Expr::Member(..) => true,
            Expr::Name(name) => name.starts_with(char::is_uppercase),
            Expr::Type(_) => true,
            _ => false,
        };
        if !named || token(0) != "{" || token(2) != ":" {
            return Ok(Err(callee));
        }
        self.at += 1;
        let mut fields: Vec<(String, Expr)> = Vec::new();
        while !self.eat("}") {
            let name = self.name()?;
            self.need(":")?;
            if fields.iter().any(|(known, _)| *known == name) {
                return Err(error("E_DUPLICATE: duplicate enum field"));
            }
            fields.push((name, self.expr(0, depth + 1)?));
            if !self.eat(",") && self.peek() != "}" {
                return Err(error("enum fields are separated by commas"));
            }
        }
        Ok(Ok(Expr::Variant(Box::new(callee), fields)))
    }
}

impl Declarations {
    pub(super) fn register_enums(&mut self) -> Result<(), String> {
        for unit in 0..self.units.len() {
            for raw in self.units[unit].enums.clone() {
                let key = (unit, raw.name.clone());
                if self.class_names.contains_key(&key)
                    || self.interface_names.contains_key(&key)
                    || self.actor_names.contains_key(&key)
                    || self.error_names.contains_key(&key)
                    || self.enum_names.insert(key, self.enums.len()).is_some()
                {
                    return Err(error("E_DUPLICATE: duplicate enum name"));
                }
                self.enums.push(Enum {
                    public: raw.public,
                    variants: vec![],
                    cells: vec![],
                    owning: false,
                });
            }
        }
        self.share_types();
        self.find_owning_enums()?;
        for unit in 0..self.units.len() {
            for raw in self.units[unit].enums.clone() {
                let id = self.enum_names[&(unit, raw.name.clone())];
                self.define_enum(unit, id, &raw, 0)?;
                let syntax = TypeSyntax {
                    name: vec![raw.name.clone()],
                    args: vec![],
                    lifetime: None,
                };
                if self.resolve_type(unit, &syntax)? != self.enum_type(id) {
                    return Err(error(format!("enum name {} is reserved", raw.name)));
                }
            }
        }
        Ok(())
    }
    /// The enum that a type written in `unit` names, if it names one.
    fn enum_named(&self, unit: usize, syntax: &TypeSyntax) -> Result<Option<usize>, String> {
        if !syntax.args.is_empty() {
            return Ok(None);
        }
        let key = match syntax.name.as_slice() {
            [name] => Some((unit, name.clone())),
            path => generics::placed_name(path)?,
        };
        Ok(match key {
            Some(key) => self.enum_names.get(&key).copied(),
            // `module.Color`
            None => match self.resolve_type(unit, syntax)? {
                Ty::Enum(id) | Ty::Data(id) | Ty::Owning(id) => Some(id),
                _ => None,
            },
        })
    }
    /// The declaration of an enum and its file. The built-in ones have none.
    fn raw_enum(&self, id: usize) -> Option<(usize, RawEnum)> {
        self.units.iter().enumerate().find_map(|(unit, file)| {
            let declares =
                |raw: &&RawEnum| self.enum_names.get(&(unit, raw.name.clone())) == Some(&id);
            file.enums
                .iter()
                .find(declares)
                .map(|raw| (unit, raw.clone()))
        })
    }
    /// Finds the enums that own something. This comes before any layout, because
    /// the type of a field that holds such an enum depends on it. An enum owns
    /// what its fields own, and one that contains itself owns the nested value.
    fn find_owning_enums(&mut self) -> Result<(), String> {
        let count = self.enums.len();
        let mut inside = vec![HashSet::new(); count];
        let declared: Vec<_> = (0..count).map(|id| self.raw_enum(id)).collect();
        for (id, raw) in declared.iter().enumerate() {
            let Some((unit, raw)) = raw else {
                continue;
            };
            for (_, syntax) in raw.variants.iter().flat_map(|(_, fields)| fields) {
                if !syntax.args.is_empty() {
                    // `ActorRef<A>` is an address. The others have an owner, or
                    // are refused when the enum is laid out.
                    self.enums[id].owning |= syntax.name.as_slice() != ["ActorRef"];
                } else if let Some(nested) = self.enum_named(*unit, syntax)? {
                    inside[id].insert(nested);
                } else {
                    self.enums[id].owning |= self.resolve_type(*unit, syntax)?.owner();
                }
            }
        }
        // Everything reachable through enum fields.
        loop {
            let next: Vec<HashSet<usize>> = inside
                .iter()
                .map(|direct| {
                    let further = direct.iter().flat_map(|id| &inside[*id]);
                    direct.iter().chain(further).copied().collect()
                })
                .collect();
            if next == inside {
                break;
            }
            inside = next;
        }
        let owning: Vec<bool> = (0..count)
            .map(|id| {
                let owns = |id: &usize| self.enums[*id].owning || inside[*id].contains(id);
                owns(&id) || inside[id].iter().any(owns)
            })
            .collect();
        // A value exists only if some variant needs no value of the enum itself.
        let mut exists = vec![false; count];
        loop {
            let mut changed = false;
            for (id, raw) in declared.iter().enumerate() {
                let Some((unit, raw)) = raw else {
                    continue;
                };
                let mut possible = false;
                for (_, fields) in &raw.variants {
                    let mut all = true;
                    for (_, syntax) in fields {
                        if let Some(nested) = self.enum_named(*unit, syntax)? {
                            all &= exists[nested] || declared[nested].is_none();
                        }
                    }
                    possible |= all;
                }
                changed |= possible && !exists[id];
                exists[id] |= possible;
            }
            if !changed {
                break;
            }
        }
        for (id, raw) in declared.iter().enumerate() {
            if let Some((_, raw)) = raw
                && !exists[id]
            {
                return Err(error(format!(
                    "E_TYPE: every variant of {} contains another {}, so no value of it can be made",
                    self.enum_label(raw),
                    self.enum_label(raw)
                )));
            }
        }
        for (declared, owning) in self.enums.iter_mut().zip(owning) {
            declared.owning = owning;
        }
        Ok(())
    }
    /// How a message names a declared enum: `Tree` for each copy of `Tree<T>`.
    fn enum_label(&self, raw: &RawEnum) -> String {
        raw.name.split('<').next().unwrap_or(&raw.name).to_owned()
    }
    /// Lays out the enums named anywhere in the type of a field.
    fn define_enums_in(
        &mut self,
        unit: usize,
        syntax: &TypeSyntax,
        depth: usize,
    ) -> Result<(), String> {
        for arg in &syntax.args {
            self.define_enums_in(unit, arg, depth)?;
        }
        if let Some(nested) = self.enum_named(unit, syntax)?
            && !self.enums[nested].owning
            && let Some((home, raw)) = self.raw_enum(nested)
        {
            self.define_enum(home, nested, &raw, depth + 1)?;
        }
        Ok(())
    }
    /// What an enum may own: objects, functions, arrays, `Option` and `Result`
    /// values and other enums. Handles that have to be closed, joined or awaited are not
    /// among them, because nothing would do so when the enum is dropped.
    pub(super) fn enum_owns(&self, ty: Ty) -> bool {
        match ty {
            Ty::Int | Ty::Double | Ty::Bool | Ty::Text | Ty::Enum(_) | Ty::Data(_) => true,
            Ty::Class(_) | Ty::Interface(_) | Ty::Owning(_) => true,
            Ty::Function(_) | Ty::Worker(_) | Ty::Product(_) => true,
            Ty::OwningProduct(id) => {
                let parts = self.product_types.borrow()[id].clone();
                parts.into_iter().all(|part| self.enum_owns(part))
            }
            Ty::Array(element) => self.enum_owns(self.array_element(element)),
            Ty::Option(id) => {
                let inner = self.option_types.borrow()[id];
                inner == Ty::Error || self.enum_owns(inner)
            }
            Ty::Result(id) => {
                let (ok, err) = self.result_types.borrow()[id];
                let side = |ty| matches!(ty, Ty::Void | Ty::Error) || self.enum_owns(ty);
                side(ok) && side(err)
            }
            _ => false,
        }
    }
    /// Lays out one enum after the enums its fields contain.
    fn define_enum(
        &mut self,
        unit: usize,
        id: usize,
        raw: &RawEnum,
        depth: usize,
    ) -> Result<(), String> {
        if !self.enums[id].cells.is_empty() {
            return Ok(());
        }
        if depth > MAX_DEPTH {
            return Err(error("E_TYPE: an enum cannot contain itself"));
        }
        let mut cells = vec![Ty::Int];
        let mut variants = Vec::new();
        for (name, raw_fields) in &raw.variants {
            let mut fields = Vec::new();
            let mut used = HashSet::from([0]);
            for (field, syntax) in raw_fields {
                self.define_enums_in(unit, syntax, depth)?;
                let ty = self.resolve_type(unit, syntax)?;
                let kinds = match ty {
                    Ty::Double => vec![Ty::Double],
                    Ty::Int | Ty::Bool | Ty::Enum(_) => vec![Ty::Int],
                    // The address of a general actor is one word.
                    Ty::ActorRef(actor) if self.is_mail_actor(actor) => vec![Ty::Int],
                    Ty::Text => vec![Ty::Text],
                    Ty::Data(nested) if !self.enums[nested].cells.is_empty() => {
                        self.enums[nested].cells.clone()
                    }
                    // An owned value is one handle, also when it is this enum.
                    owned if owned.owner() && self.enum_owns(owned) => vec![owned],
                    _ => {
                        return Err(error(
                            "E_TYPE: enum fields are int, double, bool, String, an enum, an object, an interface, a function, an Array, an Option, a Result or the ActorRef of a general actor",
                        ));
                    }
                };
                let mut places = Vec::new();
                for kind in kinds {
                    let free = (0..cells.len()).find(|at| cells[*at] == kind && !used.contains(at));
                    let place = free.unwrap_or_else(|| {
                        cells.push(kind);
                        cells.len() - 1
                    });
                    used.insert(place);
                    places.push(place);
                }
                fields.push((field.clone(), ty, places));
            }
            variants.push(Variant {
                name: name.clone(),
                fields,
            });
        }
        if cells.len() > MAX_CELLS {
            return Err(error("enum field limit"));
        }
        self.enums[id].variants = variants;
        self.enums[id].cells = cells;
        Ok(())
    }
    pub(super) fn enum_type(&self, id: usize) -> Ty {
        if self.enums[id].owning {
            Ty::Owning(id)
        } else if self.enums[id].cells.len() == 1 {
            Ty::Enum(id)
        } else {
            Ty::Data(id)
        }
    }
    /// Every variant in order, because a value stores its position.
    pub(super) fn enum_contract(&self, id: usize) -> String {
        let variants = self.enums[id].variants.iter().map(|variant| {
            let fields = variant.fields.iter().map(|(name, ty, _)| {
                let name = name.as_deref().unwrap_or_default();
                format!("{name}:{};", self.contract_type(*ty))
            });
            let fields: String = fields.collect();
            format!("{}{{{fields}}}", variant.name)
        });
        variants.collect::<Vec<_>>().join(",")
    }
    pub(super) fn enum_schema(id: usize) -> i64 {
        ENUM_SCHEMA + id as i64
    }
    /// How a value is stored: the ordinal alone, or every cell.
    pub(super) fn enum_cells(&self, ty: Ty) -> Option<&[Ty]> {
        match ty {
            Ty::Enum(id) | Ty::Data(id) => Some(&self.enums[id].cells),
            _ => None,
        }
    }
    /// For each variant, the type and the cells of each field.
    pub(super) fn enum_places(
        &self,
        id: usize,
    ) -> impl Iterator<Item = Vec<(Ty, Vec<usize>)>> + '_ {
        let fields = self.enums[id]
            .variants
            .iter()
            .map(|variant| &variant.fields);
        fields.map(|fields| {
            fields
                .iter()
                .map(|(_, ty, places)| (*ty, places.clone()))
                .collect()
        })
    }
    /// Every field of every variant, for a rule that the cells do not show.
    /// Reads one field of a value known to hold the variant.
    pub(super) fn enum_field(
        &self,
        id: usize,
        value: &dyn Fn() -> Value,
        ty: Ty,
        places: &[usize],
    ) -> Value {
        let count = self.enums[id].cells.len();
        match ty {
            Ty::Data(nested) => Value::Product(
                Declarations::enum_schema(nested),
                places
                    .iter()
                    .map(|place| cell(id, count, value(), *place))
                    .collect(),
            ),
            _ => cell(id, count, value(), places[0]),
        }
    }
    /// The name, type and cells of each field of a variant.
    pub(super) fn variant_fields(
        &self,
        id: usize,
        at: usize,
    ) -> Vec<(Option<String>, Ty, Vec<usize>)> {
        self.enums[id].variants[at].fields.clone()
    }
    /// Which variant a value with fields has.
    pub(super) fn enum_tag(&self, id: usize, value: Value) -> Value {
        cell(id, self.enums[id].cells.len(), value, 0)
    }
    /// `Colour.Red` and so on, in the order of the tags.
    pub(super) fn enum_texts(&self, ty: Ty) -> Vec<String> {
        let (Ty::Enum(id) | Ty::Data(id) | Ty::Owning(id)) = ty else {
            unreachable!("an enum")
        };
        let name = self.declared(ty).map(|(_, name)| name);
        let name = name.unwrap_or_else(|| {
            let own = ["TargetsError", "DeliveryStatus"].into_iter();
            let mut own = own.filter(|name| self.target_enum(name) == Some(ty));
            own.next().unwrap_or("enum").into()
        });
        let variants = self.enums[id].variants.iter();
        variants
            .map(|variant| format!("{name}.{}", variant.name))
            .collect()
    }
    pub(super) fn enum_fields(&self, id: usize) -> impl Iterator<Item = Ty> + '_ {
        let fields = self.enums[id]
            .variants
            .iter()
            .flat_map(|variant| &variant.fields);
        fields.map(|(_, ty, _)| *ty)
    }
    pub(super) fn named_enum(
        &self,
        unit: usize,
        name: &str,
        from: usize,
    ) -> Result<Option<Ty>, String> {
        let Some(id) = self.enum_names.get(&(unit, name.to_owned())).copied() else {
            return Ok(self.target_enum(name));
        };
        if !self.admits((unit, name, None), from, self.enums[id].public) {
            return Err(error(format!("private enum {name}")));
        }
        Ok(Some(self.enum_type(id)))
    }
    /// The enum that `expr` names in `unit`, unless a local hides the name.
    fn enum_at(
        &self,
        unit: usize,
        expr: &Expr,
        hidden: &dyn Fn(&str) -> bool,
    ) -> Result<Option<Ty>, String> {
        match expr {
            // `Poll<int>`, which stands for one copy of a generic enum.
            Expr::Type(ty) if ty.name.first().is_some_and(|name| name == generics::UNIT) => {
                self.resolve_type(unit, ty).map(Some)
            }
            Expr::Name(name) if !hidden(name) => self.named_enum(unit, name, unit),
            Expr::Member(module, name) => match module.as_ref() {
                Expr::Name(alias) if !hidden(alias) => match self.units[unit].imports.get(alias) {
                    Some(owner) => self.named_enum(*owner, name, unit),
                    None => Ok(None),
                },
                _ => Ok(None),
            },
            _ => Ok(None),
        }
    }
    /// The default of an enum field, such as `Tree.Leaf` or
    /// `Poll.Ready { value: 1 }`. The type of the field decides the type
    /// arguments. The result names the enum in a way that holds in every
    /// module, because a caller in another module may build the object.
    pub(super) fn default_variant(&self, unit: usize, init: &Expr, ty: Ty) -> Result<Expr, String> {
        let (Ty::Enum(id) | Ty::Data(id) | Ty::Owning(id)) = ty else {
            let fits = match init {
                Expr::Prefix(op, operand) if op == "-" => matches!(
                    (operand.as_ref(), ty),
                    (Expr::Int(_), Ty::Int) | (Expr::Double(_), Ty::Double)
                ),
                Expr::Name(name) => name == "None" && matches!(ty, Ty::Option(_)),
                init => matches!(
                    (init, ty),
                    (Expr::Int(_), Ty::Int)
                        | (Expr::Double(_), Ty::Double)
                        | (Expr::Bool(_), Ty::Bool)
                        | (Expr::Text(_), Ty::Text)
                ),
            };
            return if fits {
                Ok(init.clone())
            } else {
                Err(error(
                    "a field of a default variant is a literal, None or another variant of the declared type",
                ))
            };
        };
        let path = match init {
            Expr::Call(callee, _) | Expr::Variant(callee, _) => callee.as_ref(),
            init => init,
        };
        let Expr::Member(owner, name) = path else {
            return Err(error("unsupported field initializer"));
        };
        let same = match inference::open_site(owner) {
            Some((_, site)) => self.site_allows(site, ty)?,
            None => self.enum_at(unit, owner, &|_| false)? == Some(ty),
        };
        if !same {
            return Err(error("field initializer type mismatch"));
        }
        let fields = self.enums[id]
            .variants
            .iter()
            .find(|variant| variant.name == *name)
            .map(|variant| &variant.fields)
            .ok_or_else(|| error(format!("unknown enum variant {name}")))?;
        let owner = match self.written(ty) {
            Some(ty) => Expr::Type(ty),
            None => owner.as_ref().clone(),
        };
        let path = Box::new(Expr::Member(Box::new(owner), name.clone()));
        let count = || error(format!("E_TYPE: enum variant {name} field count"));
        Ok(match init {
            Expr::Call(_, args) => {
                if args.len() != fields.len() {
                    return Err(count());
                }
                let args = args.iter().zip(fields);
                let args = args.map(|(arg, (_, ty, _))| self.default_variant(unit, arg, *ty));
                Expr::Call(path, args.collect::<Result<_, _>>()?)
            }
            Expr::Variant(_, given) => {
                let given = given.iter().map(|(field, value)| {
                    let (_, ty, _) = fields
                        .iter()
                        .find(|(known, _, _)| known.as_ref() == Some(field))
                        .ok_or_else(|| error(format!("E_TYPE: enum variant {name} field")))?;
                    Ok((field.clone(), self.default_variant(unit, value, *ty)?))
                });
                Expr::Variant(path, given.collect::<Result<_, String>>()?)
            }
            _ if !fields.is_empty() => return Err(count()),
            _ => *path,
        })
    }
}

pub(super) fn cell_of(ty: Ty, count: usize, value: Value, at: usize) -> Value {
    let (Ty::Enum(id) | Ty::Data(id) | Ty::Owning(id)) = ty else {
        unreachable!("enum record");
    };
    cell(id, count, value, at)
}
/// `second` is only evaluated when `first` holds.
fn both(first: Value, second: Value) -> Value {
    Value::Choose(Box::new(first), Box::new(second), Box::new(Value::Int(0)))
}
fn cell(id: usize, count: usize, value: Value, at: usize) -> Value {
    Value::ProductIndex(
        Declarations::enum_schema(id),
        count,
        Box::new(value),
        Box::new(Value::Int(at as i64)),
    )
}

impl Checker<'_> {
    pub(super) fn hidden_local(&mut self, ty: Ty) -> Result<usize, String> {
        let name = format!("$enum{}", self.locals);
        self.bind(
            &mut Scope::new(),
            name,
            ty,
            Access::Copy,
            BindingFlavor::Read,
            None,
        )
    }
    /// A local that each way through the code gives its value once, to read at the end.
    pub(super) fn chosen_local(&mut self, ty: Ty) -> Result<usize, String> {
        let chosen = self.bind(
            &mut Scope::new(),
            format!("$match{}", self.locals),
            ty,
            if ty.owner() {
                Access::Own
            } else {
                Access::Copy
            },
            BindingFlavor::Read,
            None,
        )?;
        if let Some(audit) = self.audit.as_mut().filter(|_| ty.owner()) {
            audit.hand_over(chosen);
        }
        Ok(chosen)
    }
    pub(super) fn enum_of(&self, scope: &Scope, expr: &Expr) -> Result<Option<usize>, String> {
        let hidden = |name: &str| scope.contains_key(name);
        let ty = self
            .declarations
            .enum_at(self.signature.unit, expr, &hidden)?;
        Ok(match ty {
            Some(Ty::Enum(id) | Ty::Data(id) | Ty::Owning(id)) => Some(id),
            _ => None,
        })
    }
    /// `Msg.Stop`, `Msg.Stop()`, `Msg.Count(7)` or `Msg.Run { id: 7 }`.
    pub(super) fn enum_literal(
        &mut self,
        scope: &mut Scope,
        expr: &Expr,
    ) -> Result<Option<TypedValue>, String> {
        let (path, args): (&Expr, Vec<(Option<&str>, &Expr)>) = match expr {
            Expr::Member(..) => (expr, vec![]),
            Expr::Call(callee, args) => (callee, args.iter().map(|arg| (None, arg)).collect()),
            Expr::Variant(callee, fields) => (
                callee,
                fields
                    .iter()
                    .map(|(name, value)| (Some(name.as_str()), value))
                    .collect(),
            ),
            _ => return Ok(None),
        };
        let owner = match path {
            Expr::Member(owner, name) => self.enum_of(scope, owner)?.map(|id| (id, name)),
            _ => None,
        };
        let Some((id, name)) = owner else {
            return match expr {
                Expr::Variant(..) => Err(error("unknown enum")),
                _ => Ok(None),
            };
        };
        let declared = &self.declarations.enums[id];
        let count = declared.cells.len();
        let ordinal = declared
            .variants
            .iter()
            .position(|variant| variant.name == *name)
            .ok_or_else(|| error(format!("unknown enum variant {name}")))?;
        let fields = declared.variants[ordinal].fields.clone();
        if fields.len() != args.len() {
            return Err(error(format!("E_TYPE: enum variant {name} field count")));
        }
        if count == 1 {
            return Ok(Some(TypedValue::plain(
                Ty::Enum(id),
                Value::Int(ordinal as i64),
            )));
        }
        let mut cells: Vec<Value> = declared
            .cells
            .iter()
            .map(|kind| match kind {
                Ty::Text => Value::Text(String::new()),
                _ => Value::Int(0),
            })
            .collect();
        cells[0] = Value::Int(ordinal as i64);
        self.uses_text = true;
        // Fields are evaluated once, in source order.
        let mut code = Vec::new();
        for (field, value) in args {
            let (_, ty, places) = fields
                .iter()
                .find(|(known, _, _)| known.as_deref() == field)
                .ok_or_else(|| error(format!("E_TYPE: enum variant {name} field")))?;
            let value = self
                .expression_expected(scope, value, Some(*ty))
                .map(|value| self.share_copy_sum(value))?
                .expect(*ty, ty.owner())?;
            let simple = matches!(value, Value::Int(_) | Value::Text(_) | Value::Local(_));
            if let ([place], true) = (places.as_slice(), simple) {
                cells[*place] = value;
                continue;
            }
            let local = self.hidden_local(*ty)?;
            code.push(Instruction::Let(local, value));
            for (at, place) in places.iter().enumerate() {
                cells[*place] = match ty {
                    Ty::Data(nested) => cell(*nested, places.len(), Value::Local(local), at),
                    _ => Value::Local(local),
                };
            }
        }
        let value = Value::Product(Declarations::enum_schema(id), cells);
        let value = if code.is_empty() {
            value
        } else {
            Value::Block(code, Box::new(value))
        };
        Ok(Some(match self.declarations.enum_type(id) {
            ty @ Ty::Owning(_) => TypedValue::owned(ty, value),
            ty => TypedValue::plain(ty, value),
        }))
    }
    /// A local for an enum record and the reads of all its cells.
    pub(super) fn enum_projection(&mut self, ty: Ty) -> Result<(usize, Vec<Value>), String> {
        let Ty::Data(id) = ty else {
            return Err(error("enum record"));
        };
        let local = self.hidden_local(ty)?;
        let count = self.declarations.enums[id].cells.len();
        let cells = (0..count)
            .map(|at| cell(id, count, Value::Local(local), at))
            .collect();
        Ok((local, cells))
    }
    /// Arms named like a channel or `Result` outcome, matched on an enum.
    pub(super) fn outcome_enum(
        &mut self,
        scope: &mut Scope,
        subject: TypedValue,
        arms: &[(i64, Option<String>, Vec<Stmt>)],
    ) -> Result<(Vec<Instruction>, bool), String> {
        let arms = arms
            .iter()
            .map(|(tag, binding, body)| {
                let name = match *tag {
                    1 => "Accepted",
                    2 => "Full",
                    3 => "Closed",
                    mail::RESULT_OK => "Ok",
                    _ => "Err",
                };
                (Pattern::single(name, binding.clone()), body.clone())
            })
            .collect::<Vec<_>>();
        self.enum_match_value(scope, subject, &arms)
    }
    /// `r.id` where `r` names a matched variant.
    pub(super) fn enum_case_member(
        &self,
        id: usize,
        ordinal: usize,
        case: &Binding,
        name: &str,
    ) -> Result<TypedValue, String> {
        let (_, ty, places) = self.declarations.enums[id].variants[ordinal]
            .fields
            .iter()
            .find(|(field, _, _)| field.as_deref() == Some(name))
            .ok_or_else(|| error(format!("unknown enum field {name}")))?;
        let value = self
            .declarations
            .enum_field(id, &|| Value::Local(case.index), *ty, places);
        let mut value = TypedValue::borrowed(*ty, value);
        if ty.owner() {
            // The view reads the field through the lender of the whole value.
            value.root = Some(case.loan_root.ok_or_else(|| error("missing enum lender"))?);
        }
        Ok(value)
    }
    pub(super) fn enum_equality(
        &mut self,
        id: usize,
        equal: bool,
        left: Value,
        right: Value,
    ) -> Result<TypedValue, String> {
        let sides = [
            self.hidden_local(Ty::Data(id))?,
            self.hidden_local(Ty::Data(id))?,
        ];
        let cells = self.declarations.enums[id].cells.clone();
        self.uses_text = true;
        let mut same: Option<Value> = None;
        for (at, kind) in cells.iter().enumerate().rev() {
            let [left, right] =
                sides.map(|side| Box::new(cell(id, cells.len(), Value::Local(side), at)));
            let test = Value::Binary(
                match kind {
                    Ty::Text => Binary::TextEq,
                    Ty::Double => Binary::Double(DoubleOp::Eq),
                    _ => Binary::Eq,
                },
                left,
                right,
            );
            same = Some(match same {
                None => test,
                Some(rest) => Value::Binary(Binary::And, Box::new(test), Box::new(rest)),
            });
        }
        let same = same.expect("ordinal cell");
        let value = if equal {
            same
        } else {
            Value::Unary(Unary::Not, Box::new(same))
        };
        Ok(TypedValue::plain(
            Ty::Bool,
            Value::Block(
                vec![
                    Instruction::Let(sides[0], left),
                    Instruction::Let(sides[1], right),
                ],
                Box::new(value),
            ),
        ))
    }
    /// Checks the arms and returns, for each, its condition and bindings.
    fn enum_patterns<'p, T>(
        &self,
        ty: Ty,
        subject: usize,
        arms: &'p [Arm<T>],
        lender: Option<usize>,
    ) -> Result<Vec<Lowered<'p, T>>, String> {
        if !self.has_variants(ty) {
            return Self::literal_patterns(ty, subject, arms);
        }
        // The arms so far that run whenever their pattern fits.
        let mut before: Vec<&Pattern> = Vec::new();
        let mut lowered = Vec::new();
        for (position, (pattern, body)) in arms.iter().enumerate() {
            if pattern.path.as_slice() == ["_"] {
                if position + 1 != arms.len()
                    || pattern.guard.is_some()
                    || pattern.alias.is_some()
                    || !matches!(pattern.payload, PatternPayload::None)
                {
                    return Err(error(
                        "the arm `on _` or `default` must come last and binds nothing",
                    ));
                }
                if self.covers(ty, &before) {
                    return Err(error("the arm `on _` or `default` can never run"));
                }
                lowered.push((Value::Int(1), vec![], None, body));
                return Ok(lowered);
            }
            let mut bindings = Vec::new();
            let read = || Value::Local(subject);
            let test = self.variant_test(ty, &read, pattern, &mut bindings)?;
            if let Some(alias) = &pattern.alias {
                let (Ty::Enum(id) | Ty::Data(id) | Ty::Owning(id)) = ty else {
                    return Err(error("E_TYPE: an Option or Result pattern names a variant"));
                };
                if matches!(ty, Ty::Owning(_)) && lender.is_none() {
                    return Err(error(
                        "E_BORROW: `as` reads a value that is lent, and this match takes it; name the fields instead",
                    ));
                }
                let ordinal = self.variant_ordinal(ty, pattern)?;
                bindings.push((Ty::EnumCase(id, ordinal), alias, Value::Local(subject)));
            }
            if self.covered(ty, &before, pattern) {
                return Err(error("E_DUPLICATE: duplicate match arm"));
            }
            // A guarded arm may not run, so it covers nothing.
            if pattern.guard.is_none() {
                before.push(pattern);
            }
            lowered.push((test, bindings, pattern.guard.as_ref(), body));
        }
        if !self.covers(ty, &before) {
            return Err(error("E_EXHAUSTIVE: match does not cover every variant"));
        }
        Ok(lowered)
    }
    fn has_variants(&self, ty: Ty) -> bool {
        matches!(
            ty,
            Ty::Option(_) | Ty::Result(_) | Ty::Enum(_) | Ty::Data(_) | Ty::Owning(_)
        )
    }
    /// Which variant a pattern names. `Some` and `Ok` are 1, `None` and `Err` 0.
    fn variant_ordinal(&self, ty: Ty, pattern: &Pattern) -> Result<usize, String> {
        let (name, owner) = pattern.path.split_last().ok_or_else(|| {
            error(if Declarations::sum_schema(ty).is_some() {
                "E_TYPE: an Option or Result pattern names a variant"
            } else {
                "E_TYPE: a literal cannot match an enum"
            })
        })?;
        let (Ty::Enum(id) | Ty::Data(id) | Ty::Owning(id)) = ty else {
            if !owner.is_empty() {
                return Err(error("E_TYPE: an Option or Result pattern names a variant"));
            }
            return match (name.as_str(), ty) {
                ("Some", Ty::Option(_)) | ("Ok", Ty::Result(_)) => Ok(1),
                ("None", Ty::Option(_)) | ("Err", Ty::Result(_)) => Ok(0),
                _ => Err(error(format!("unknown variant {name} in pattern"))),
            };
        };
        if !owner.is_empty()
            && !self
                .declarations
                .copies_enum(ty, self.signature.unit, owner)
        {
            let mut path = Expr::Name(owner[0].clone());
            for part in &owner[1..] {
                path = Expr::Member(Box::new(path), part.clone());
            }
            if self.enum_of(&Scope::new(), &path)? != Some(id) {
                return Err(error("E_TYPE: pattern names another enum"));
            }
        }
        self.declarations.enums[id]
            .variants
            .iter()
            .position(|variant| variant.name == *name)
            .ok_or_else(|| error(format!("unknown enum variant {name}")))
    }
    /// The type of the one value in `Ok(v)` or `Circle(v)`.
    fn variant_payload(&self, ty: Ty, ordinal: usize) -> Option<Ty> {
        let (Ty::Enum(id) | Ty::Data(id) | Ty::Owning(id)) = ty else {
            return self.declarations.sum_payload(ty, ordinal == 1).ok();
        };
        let fields = &self.declarations.enums[id].variants[ordinal].fields;
        fields
            .iter()
            .find(|(name, _, _)| name.is_none())
            .map(|(_, ty, _)| *ty)
    }
    /// Whether `value` has the variant that the pattern names, also inside its
    /// payload, and what the pattern binds.
    fn variant_test<'p>(
        &self,
        ty: Ty,
        value: &dyn Fn() -> Value,
        pattern: &'p Pattern,
        bindings: &mut Vec<(Ty, &'p str, Value)>,
    ) -> Result<Value, String> {
        if !self.has_variants(ty) {
            return Err(error(
                "E_TYPE: a pattern inside a pattern needs an Option, Result or enum there",
            ));
        }
        let ordinal = self.variant_ordinal(ty, pattern)?;
        let name = pattern.path.last().expect("pattern path");
        if let Some(schema) = Declarations::sum_schema(ty) {
            let tag = ordinal as i64;
            let test = Value::SumTest(schema, tag, Box::new(value()));
            let payload = || Value::SumUnwrap(schema, tag, Box::new(value()));
            return match (&pattern.payload, self.variant_payload(ty, ordinal)) {
                (PatternPayload::None, None) => Ok(test),
                (PatternPayload::Single(name), Some(ty)) => {
                    bindings.push((ty, name, payload()));
                    Ok(test)
                }
                (PatternPayload::Nested(inner), Some(ty)) => {
                    let inner = self.variant_test(ty, &payload, inner, bindings)?;
                    Ok(both(test, inner))
                }
                _ => Err(error(format!("malformed payload in pattern {name}"))),
            };
        }
        let (Ty::Enum(id) | Ty::Data(id) | Ty::Owning(id)) = ty else {
            unreachable!("a type with variants")
        };
        let declared = &self.declarations.enums[id];
        let tag = match ty {
            Ty::Enum(_) => value(),
            _ => cell(id, declared.cells.len(), value(), 0),
        };
        let test = Value::Binary(
            Binary::Eq,
            Box::new(tag),
            Box::new(Value::Int(ordinal as i64)),
        );
        let fields = &declared.variants[ordinal].fields;
        let find = |field: Option<&str>, name: &str| {
            fields
                .iter()
                .find(|(known, _, _)| known.as_deref() == field)
                .ok_or_else(|| error(format!("unknown field in pattern {name}")))
        };
        match &pattern.payload {
            PatternPayload::None => {}
            PatternPayload::Named(names) => {
                for name in names {
                    let (_, ty, places) = find(Some(name), name)?;
                    bindings.push((
                        *ty,
                        name,
                        self.declarations.enum_field(id, value, *ty, places),
                    ));
                }
            }
            PatternPayload::Single(name) => {
                let (_, ty, places) = find(None, name)?;
                bindings.push((
                    *ty,
                    name,
                    self.declarations.enum_field(id, value, *ty, places),
                ));
            }
            PatternPayload::Nested(inner) => {
                let (_, ty, places) = find(None, name)?;
                let payload = || self.declarations.enum_field(id, value, *ty, places);
                let inner = self.variant_test(*ty, &payload, inner, bindings)?;
                return Ok(both(test, inner));
            }
        }
        Ok(test)
    }
    /// Whether every value of `ty` fits one of these patterns, whose names are
    /// already checked.
    fn covers(&self, ty: Ty, patterns: &[&Pattern]) -> bool {
        let count = match ty {
            Ty::Enum(id) | Ty::Data(id) | Ty::Owning(id) => {
                self.declarations.enums[id].variants.len()
            }
            _ => 2,
        };
        (0..count).all(|ordinal| self.covers_variant(ty, ordinal, patterns))
    }
    fn covers_variant(&self, ty: Ty, ordinal: usize, patterns: &[&Pattern]) -> bool {
        let same = self.same_variant(ty, ordinal, patterns);
        let inner: Vec<_> = same.iter().filter_map(|pattern| pattern.inner()).collect();
        inner.len() != same.len()
            || !inner.is_empty()
                && self
                    .variant_payload(ty, ordinal)
                    .is_some_and(|ty| self.covers(ty, &inner))
    }
    /// Whether everything that fits `pattern` already fits an earlier one.
    fn covered(&self, ty: Ty, before: &[&Pattern], pattern: &Pattern) -> bool {
        let Ok(ordinal) = self.variant_ordinal(ty, pattern) else {
            return false;
        };
        if self.covers_variant(ty, ordinal, before) {
            return true;
        }
        let same = self.same_variant(ty, ordinal, before);
        let inner: Vec<_> = same.iter().filter_map(|pattern| pattern.inner()).collect();
        match (pattern.inner(), self.variant_payload(ty, ordinal)) {
            (Some(pattern), Some(ty)) => self.covered(ty, &inner, pattern),
            _ => false,
        }
    }
    fn same_variant<'p>(
        &self,
        ty: Ty,
        ordinal: usize,
        patterns: &[&'p Pattern],
    ) -> Vec<&'p Pattern> {
        let named = |pattern: &&&Pattern| self.variant_ordinal(ty, pattern) == Ok(ordinal);
        patterns.iter().filter(named).copied().collect()
    }
    /// The value a match reads. Reading an `Option` or `Result` of plain
    /// values holds no loan, so its arms may use the same name.
    pub(super) fn match_subject(
        &mut self,
        scope: &mut Scope,
        target: &Expr,
    ) -> Result<TypedValue, String> {
        let loans = self.temporary_loans.clone();
        let subject = self.expression(scope, target)?;
        if self.declarations.copy_sum(subject.ty) {
            self.temporary_loans = loans;
        }
        Ok(subject)
    }
    /// The owner that a match reads an `Option` or `Result` of owned payloads
    /// from. The arms may read the payload while that owner stays lent.
    pub(super) fn match_lender(&self, subject: &TypedValue) -> Option<usize> {
        (self.owns_payload(subject.ty) && matches!(subject.access, Access::Read | Access::Write))
            .then_some(subject.root)
            .flatten()
    }
    /// A sum or enum whose payload has an owner. One of plain values never
    /// changes, so matching it lends nothing.
    fn owns_payload(&self, ty: Ty) -> bool {
        matches!(ty, Ty::Option(_) | Ty::Result(_)) && !self.declarations.copy_sum(ty)
            || matches!(ty, Ty::Owning(_))
    }
    /// Whether the match takes the value, as in `match take! tree` or a match on
    /// the result of a call. Its arms then own what they bind.
    fn match_takes(&self, subject: &TypedValue) -> Result<bool, String> {
        if !self.owns_payload(subject.ty) {
            return Ok(false);
        }
        let takes = subject.access == Access::Own;
        // A payload that has to be awaited, joined or closed would be dropped by
        // an arm that does not name it.
        let optional_error = matches!(subject.ty, Ty::Option(_))
            && matches!(
                self.declarations.sum_payload(subject.ty, true)?,
                Ty::Error | Ty::ErrorClass(_)
            );
        if takes && !optional_error && !self.declarations.enum_owns(subject.ty) {
            return Err(error(
                "E_TYPE: this match requires int, bool, String, enum, or nested Option and Result payloads, or ones that an arm can own",
            ));
        }
        if !takes && self.match_lender(subject).is_none() {
            return Err(error("E_BORROW: this match reads a value without an owner"));
        }
        Ok(takes)
    }
    /// Whether a name for `ty` keeps the lender of the matched value lent.
    pub(super) fn lends(&self, ty: Ty) -> bool {
        ty.owner() || matches!(ty, Ty::EnumCase(id, _) if self.declarations.enums[id].owning)
    }
    /// How an arm holds its payload. An owned payload is read through its lender.
    /// A nested `Option` or `Result` of plain values has none and never changes,
    /// so the arm owns it and may pass it on with `take!`.
    /// It also owns a value that it has to use, such as a thread handle, and
    /// what it finds in a value that the match takes.
    pub(super) fn payload_access(&self, ty: Ty, lender: Option<usize>, taken: bool) -> Access {
        if !ty.owner() {
            Access::Copy
        } else if lender.is_none()
            && (taken && self.declarations.enum_owns(ty)
                || self.declarations.copy_sum(ty)
                || self.declarations.must_use(ty).is_some())
        {
            Access::Own
        } else {
            Access::Read
        }
    }
    /// An `Option` or `Result` of plain values is a value itself (atto-spec decision
    /// 2026-12-31 on plain-data enums), so using its name where an owner is needed copies
    /// it. It never changes, so both may share the memory.
    pub(super) fn share_copy_sum(&self, value: TypedValue) -> TypedValue {
        if value.access == Access::Read && self.declarations.copy_sum(value.ty) {
            return TypedValue::owned(value.ty, value.value);
        }
        value
    }
    /// Arms such as `on 0 -> ...` over an int or bool.
    fn literal_patterns<T>(
        ty: Ty,
        subject: usize,
        arms: &[Arm<T>],
    ) -> Result<Vec<Lowered<'_, T>>, String> {
        if !matches!(ty, Ty::Int | Ty::Bool) {
            return Err(error("E_TYPE: match requires an enum, int or bool value"));
        }
        let mut seen = HashSet::new();
        let mut lowered = Vec::new();
        for (position, (pattern, body)) in arms.iter().enumerate() {
            let guard = pattern.guard.as_ref();
            if pattern.alias.is_some() || !matches!(pattern.payload, PatternPayload::None) {
                return Err(error("E_TYPE: a literal pattern binds nothing"));
            }
            if pattern.path.as_slice() == ["_"] {
                if position + 1 != arms.len() || guard.is_some() {
                    return Err(error(
                        "the arm `on _` or `default` must come last and binds nothing",
                    ));
                }
                if ty == Ty::Bool && seen.len() == 2 {
                    return Err(error("the arm `on _` or `default` can never run"));
                }
                lowered.push((Value::Int(1), vec![], None, body));
                return Ok(lowered);
            }
            let value = match (pattern.literal, ty) {
                (Some(Literal::Int(value)), Ty::Int) => value,
                (Some(Literal::Bool(value)), Ty::Bool) => i64::from(value),
                _ => return Err(error("E_TYPE: pattern does not match the value's type")),
            };
            if seen.contains(&value) || guard.is_none() && !seen.insert(value) {
                return Err(error("E_DUPLICATE: duplicate match arm"));
            }
            let test = Value::Binary(
                Binary::Eq,
                Box::new(Value::Local(subject)),
                Box::new(Value::Int(value)),
            );
            lowered.push((test, vec![], guard, body));
        }
        if ty != Ty::Bool || seen.len() != 2 {
            return Err(error(
                "E_EXHAUSTIVE: match needs an arm `on _` or `default`",
            ));
        }
        Ok(lowered)
    }
    /// The arm's test followed by its guard, which sees the arm's bindings.
    fn guarded(
        &mut self,
        scope: &Scope,
        test: Value,
        bindings: &[(Ty, &str, Value)],
        guard: Option<&Expr>,
        lender: Option<usize>,
    ) -> Result<Value, String> {
        let Some(guard) = guard else {
            return Ok(test);
        };
        if !Self::guard_expression_allowed(guard) {
            return Err(error("a match guard compares values without calls"));
        }
        let mut arm = scope.clone();
        // A guard only looks, also when the arm will own the value.
        let code = self.bind_pattern(&mut arm, bindings, lender, false)?;
        let guard = self.expression(&mut arm, guard)?.expect(Ty::Bool, false)?;
        Ok(Value::Choose(
            Box::new(test),
            Box::new(Value::Block(code, Box::new(guard))),
            Box::new(Value::Int(0)),
        ))
    }
    fn bind_pattern(
        &mut self,
        arm: &mut Scope,
        bindings: &[(Ty, &str, Value)],
        lender: Option<usize>,
        taken: bool,
    ) -> Result<Vec<Instruction>, String> {
        let mut code = Vec::new();
        for (ty, name, value) in bindings {
            if *name != "_" {
                let index = self.bind(
                    arm,
                    (*name).to_owned(),
                    *ty,
                    self.payload_access(*ty, lender, taken),
                    BindingFlavor::Read,
                    lender.filter(|_| self.lends(*ty)),
                )?;
                code.push(Instruction::Let(index, value.clone()));
            }
        }
        Ok(code)
    }
    pub(super) fn enum_match(
        &mut self,
        scope: &mut Scope,
        target: &Expr,
        arms: &[Arm<Vec<Stmt>>],
    ) -> Result<(Vec<Instruction>, bool), String> {
        let subject = self.match_subject(scope, target)?;
        self.enum_match_value(scope, subject, arms)
    }
    pub(super) fn enum_match_value(
        &mut self,
        scope: &mut Scope,
        subject: TypedValue,
        arms: &[Arm<Vec<Stmt>>],
    ) -> Result<(Vec<Instruction>, bool), String> {
        let ty = subject.ty;
        let lender = self.match_lender(&subject);
        let taken = self.match_takes(&subject)?;
        let local = self.hidden_local(ty)?;
        let mut lowered = Vec::new();
        for (test, bindings, guard, body) in self.enum_patterns(ty, local, arms, lender)? {
            let condition = self.guarded(scope, test, &bindings, guard, lender)?;
            lowered.push((condition, bindings, body.as_slice()));
        }
        self.exclusive_arms(
            scope,
            vec![Instruction::Let(local, subject.value)],
            lowered,
            taken,
            lender,
        )
    }
    pub(super) fn enum_value_match(
        &mut self,
        scope: &mut Scope,
        target: &Expr,
        arms: &[Arm<Expr>],
        expected: Option<Ty>,
    ) -> Result<TypedValue, String> {
        let after = self.value_needs.take();
        let subject = self.match_subject(scope, target)?;
        let lender = self.match_lender(&subject);
        let takes = self.match_takes(&subject)?;
        let local = self.hidden_local(subject.ty)?;
        let mut result = expected;
        let mut lowered = Vec::new();
        let mut moved = scope.clone();
        let taken = self.state_taken.clone();
        let patterns = self.enum_patterns(subject.ty, local, arms, lender)?;
        let moves = self.audit.as_ref().map_or(0, borrow_audit::Audit::pending);
        let (mut left, mut audit_ends) = (patterns.len(), Vec::new());
        let mut loans = ArmLoans::before(self);
        for (test, bindings, guard, body) in patterns {
            let condition = self.guarded(scope, test, &bindings, guard, lender)?;
            left -= 1;
            // One of the arms runs, so the last one needs no branch of its own.
            let other = self.audit.as_mut().filter(|_| left > 0).map(|audit| {
                let (arm, other) = audit.split();
                audit.enter(arm);
                other
            });
            let mut arm = scope.clone();
            let first = self.locals;
            let mut code = self.bind_pattern(&mut arm, &bindings, lender, takes)?;
            if let Some(audit) = &mut self.audit
                && arm
                    .values()
                    .any(|part| part.index >= first && part.ty.owner())
            {
                audit.unsupported("match on an owned part outside bounded ownership observation");
            }
            let enclosing = self.site;
            let body = if let Expr::Cover(site, body) = body {
                code.insert(0, Instruction::Cover(*site));
                self.site = Some(*site);
                body.as_ref()
            } else {
                body
            };
            let value = self.value_arm(&mut arm, body, result, &after)?;
            self.site = enclosing;
            loans.next_arm(self);
            if let Some(audit) = &mut self.audit {
                audit_ends.push(audit.leave_value(moves));
                if let Some(other) = other {
                    audit.enter(other);
                }
            }
            if self.state_taken != taken {
                return Err(error("critical state take inside a match expression"));
            }
            if value.ty == Ty::Void || result.is_some_and(|ty| ty != value.ty) {
                return Err(error("E_TYPE: match arms have different types"));
            }
            result = Some(value.ty);
            let value = self
                .share_copy_sum(value)
                .expect(value_type(result), value_type(result).owner())?;
            let value = if code.is_empty() {
                value
            } else {
                Value::Block(code, Box::new(value))
            };
            self.check_request_join(scope, &moved, &arm)?;
            Self::merge_moves(&mut moved, &arm);
            lowered.push((condition, value));
        }
        if let Some(audit) = &mut self.audit {
            audit.join_all(&audit_ends);
        }
        Self::merge_moves(scope, &moved);
        let ty = value_type(result);
        loans.after(self, ty);
        // Only the selected arm runs, so an arm may read state or send.
        let chosen = self.chosen_local(ty)?;
        // Every variant is covered, so the last arm needs no test.
        let (_, last) = lowered
            .pop()
            .ok_or_else(|| error("match requires an arm"))?;
        let chain = lowered.into_iter().rev().fold(
            Instruction::Let(chosen, last),
            |rest, (test, value)| {
                Instruction::If(test, vec![Instruction::Let(chosen, value)], vec![rest])
            },
        );
        let value = Value::Block(
            vec![Instruction::Let(local, subject.value), chain],
            Box::new(Value::Local(chosen)),
        );
        Ok(if ty.owner() {
            TypedValue::owned(ty, value)
        } else {
            TypedValue::plain(ty, value)
        })
    }
}
fn value_type(ty: Option<Ty>) -> Ty {
    ty.expect("checked arm type")
}
