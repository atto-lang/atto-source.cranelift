//! `define const int limit = 5;`, also with `as`, in a file or a module
//! (atto-spec file-module-const-v1). Each value is computed here and takes the
//! place of every use, so later passes only see literals. Only
//! `std.env.read_env("KEY")` has its value when the program starts. Each use of
//! such a constant looks in the runtime's copy of the environment, which never
//! changes, so all of them see one value.
use super::*;
use generics::{Node, walk_unit};

/// The longest text that a constant may hold, in bytes.
const MAX_TEXT: usize = 64 * 1024;
/// The module of the call that a constant from the environment stands for. No
/// program can spell it.
pub(super) const ENVIRONMENT: &str = "$environment";

#[derive(Clone)]
pub(super) struct Constant {
    pub(super) name: String,
    /// `define const limit = 5;` leaves it out.
    pub(super) ty: Option<TypeSyntax>,
    pub(super) value: Expr,
    pub(super) public: Visibility,
}
impl Parser {
    /// The declaration after `const`.
    pub(super) fn constant(&mut self, public: Visibility) -> Result<Constant, String> {
        if self.peek() == "mut" {
            return Err(error(
                "E_GLOBAL_MUTABLE: a top-level constant cannot be `mut`",
            ));
        }
        // Also `const limit: int = 5;` and `const limit = 5;`.
        let second = self.tokens.get(self.at + 1).map(String::as_str);
        let (ty, name) = if matches!(second, Some(":" | "=" | "as")) {
            let name = self.name()?;
            let typed = self.eat(":");
            (typed.then(|| self.ty(0)).transpose()?, name)
        } else {
            (Some(self.ty(0)?), self.name()?)
        };
        let taken = name.contains('.')
            || generics::is_type_word(&name)
            || matches!(name.as_str(), "main" | "self" | "state" | "stdio" | "None");
        if taken {
            return Err(error(format!("E_CONST: {name} cannot name a constant")));
        }
        if !self.eat("as") {
            self.need("=")?;
        }
        let value = self.expr(0, 0).map_err(|message| {
            // The only error of a number that is too large.
            if message.contains("integer literal") {
                return overflow();
            }
            message
        })?;
        self.need(";")?;
        Ok(Constant {
            name,
            ty,
            value,
            public,
        })
    }
}

/// The unit that declares a constant, and its name there.
type Key = (usize, String);

enum State {
    Written(Option<TypeSyntax>, Expr),
    Known(Expr),
}

struct Constants {
    states: HashMap<Key, State>,
    /// What a name means in each unit that can use it without a module.
    homes: HashMap<Key, Key>,
    /// The same for `module.name`, by unit, module and name; `None` is private.
    members: HashMap<(usize, String, String), Option<Key>>,
    used: HashSet<String>,
    /// The units in which `os` or `std` is something of the program.
    shadowed: HashSet<(usize, &'static str)>,
}

/// Replaces every use of a constant by its value. Returns the uses as they are
/// written.
pub(super) fn expand(units: &mut [RawUnit]) -> Result<HashSet<String>, String> {
    if units.iter().all(|unit| unit.consts.is_empty()) {
        return Ok(HashSet::new());
    }
    let mut constants = Constants::of(units)?;
    let mut keys: Vec<_> = constants.states.keys().cloned().collect();
    keys.sort();
    // A constant that nothing uses must be right as well.
    for key in &keys {
        constants.value(key)?;
    }
    for (index, unit) in units.iter_mut().enumerate() {
        unit.consts.clear();
        // The names that are bound now. `None` starts a block.
        let mut bound: Vec<Option<String>> = Vec::new();
        walk_unit(unit, &mut |node| {
            match node {
                Node::Open => bound.push(None),
                Node::Bind(name) => bound.push(Some(name.to_owned())),
                Node::Close => while let Some(Some(_)) = bound.pop() {},
                Node::Place(place) => {
                    if let Some((_, name)) = constants.target(index, place, &bound)? {
                        return Err(error(format!(
                            "E_ASSIGN_CONST: {name} is a constant, so it cannot be assigned"
                        )));
                    }
                }
                Node::Expr(expr) => constants.replace(index, expr, &bound)?,
                _ => {}
            }
            Ok(())
        })?;
    }
    Ok(constants.used)
}

impl Constants {
    fn of(units: &[RawUnit]) -> Result<Self, String> {
        let mut states = HashMap::new();
        let mut visible = HashMap::new();
        for (index, unit) in units.iter().enumerate() {
            for item in &unit.consts {
                let name = &item.name;
                let function = unit.functions.iter().any(|function| function.name == *name);
                let taken = function
                    || unit.declares_type(name)
                    || unit.imports.contains_key(name)
                    || unit.named.types.contains_key(name)
                    || unit.named.functions.contains_key(name);
                let state = State::Written(item.ty.clone(), item.value.clone());
                let key = (index, name.clone());
                if taken || states.insert(key.clone(), state).is_some() {
                    return Err(error(format!("E_DUPLICATE: const {name}")));
                }
                visible.insert(key, item.public);
            }
        }
        let mut homes = HashMap::new();
        for key @ (owner, name) in states.keys() {
            for (user, unit) in units.iter().enumerate() {
                let here = (user, name.clone());
                let other = states.contains_key(&here)
                    || unit.declares_type(name)
                    || unit.functions.iter().any(|function| function.name == *name);
                if user == *owner || !other && namespace::sees(units, user, *owner, name) {
                    homes.insert(here, key.clone());
                }
            }
        }
        let mut members = HashMap::new();
        for (user, unit) in units.iter().enumerate() {
            for (local, target) in &unit.named.consts {
                if states.contains_key(target) {
                    homes.entry((user, local.clone())).or_insert(target.clone());
                }
            }
            for (module, owner) in &unit.imports {
                let key = |name: &String| (user, module.clone(), name.clone());
                let other = &units[*owner];
                if other.facade {
                    let named = other.named.consts.iter();
                    let named = named.filter(|(_, target)| states.contains_key(target));
                    members.extend(named.map(|(name, target)| (key(name), Some(target.clone()))));
                }
                let own = visible.iter().filter(|((home, _), _)| home == owner);
                members.extend(own.map(|(home, public)| {
                    let open = other.reach.admits(&home.1, *public, &unit.reach);
                    (key(&home.1), open.then(|| home.clone()))
                }));
            }
        }
        let mut shadowed = HashSet::new();
        for (user, unit) in units.iter().enumerate() {
            for root in ["os", "std"] {
                let here = (user, root.to_owned());
                if unit.imports.contains_key(root)
                    || unit.declares_type(root)
                    || homes.contains_key(&here)
                {
                    shadowed.insert((user, root));
                }
            }
        }
        Ok(Self {
            states,
            homes,
            members,
            used: HashSet::new(),
            shadowed,
        })
    }
    fn named(&self, unit: usize, name: &str, bound: &[Option<String>]) -> Option<&Key> {
        if bound.iter().flatten().any(|local| local == name) {
            return None;
        }
        self.homes.get(&(unit, name.to_owned()))
    }
    /// The constant that an expression names.
    fn target(
        &self,
        unit: usize,
        expr: &Expr,
        bound: &[Option<String>],
    ) -> Result<Option<Key>, String> {
        match expr {
            Expr::Name(name) => Ok(self.named(unit, name, bound).cloned()),
            Expr::Member(owner, name) => {
                // A local cannot have the name of an import.
                let Expr::Name(module) = owner.as_ref() else {
                    return Ok(None);
                };
                match self.members.get(&(unit, module.clone(), name.clone())) {
                    Some(None) => Err(error(format!("E_PRIVATE: private const {module}.{name}"))),
                    found => Ok(found.cloned().flatten()),
                }
            }
            _ => Ok(None),
        }
    }
    fn replace(
        &mut self,
        unit: usize,
        expr: &mut Expr,
        bound: &[Option<String>],
    ) -> Result<(), String> {
        if let Expr::Prefix(op, operand) = expr
            && matches!(op.as_str(), "take!" | "borrow! mut")
            && let Some((_, name)) = self.target(unit, operand, bound)?
        {
            return Err(error(format!(
                "E_CONST: {name} is a constant, so {op} cannot be used on it"
            )));
        }
        if let Expr::Call(callee, _) = expr
            && let Some((_, name)) = self.target(unit, callee, bound)?
        {
            return Err(error(format!("E_CONST: {name} is not a function")));
        }
        if let Some(key) = self.target(unit, expr, bound)? {
            self.used.extend(names::written(expr));
            *expr = self.value(&key)?;
        }
        Ok(())
    }
    /// The value of a constant. Those it depends on are computed first, one by
    /// one, so a long chain needs no deep recursion.
    fn value(&mut self, key: &Key) -> Result<Expr, String> {
        let mut pending = vec![key.clone()];
        while let Some(next) = pending.last().cloned() {
            let (ty, mut written) = match self.states.get(&next) {
                Some(State::Written(ty, value)) => (ty.clone(), value.clone()),
                Some(State::Known(_)) => {
                    pending.pop();
                    continue;
                }
                None => return Err(error("missing constant")),
            };
            let mut needed = None;
            generics::walk_expr(&mut written, &mut |node| {
                if let Node::Expr(expr) = node
                    && needed.is_none()
                    && let Some(other) = self.target(next.0, expr, &[])?
                    && !matches!(self.states.get(&other), Some(State::Known(_)))
                {
                    needed = Some(other);
                }
                Ok(())
            })?;
            match needed {
                Some(other) if pending.contains(&other) => {
                    return Err(error(format!(
                        "E_CONST_CYCLE: the value of {} depends on itself",
                        other.1
                    )));
                }
                Some(other) => pending.push(other),
                None => {
                    let value = self.checked(&next, ty.as_ref(), &written)?;
                    self.states.insert(next, State::Known(value));
                }
            }
        }
        self.known(key)
    }
    fn known(&self, key: &Key) -> Result<Expr, String> {
        match self.states.get(key) {
            Some(State::Known(value)) => Ok(value.clone()),
            _ => Err(error("missing constant")),
        }
    }
    fn checked(&self, key: &Key, ty: Option<&TypeSyntax>, written: &Expr) -> Result<Expr, String> {
        let name = &key.1;
        let declared = ty.map(|ty| match ty.name.as_slice() {
            [word] if ty.args.is_empty() => primitive_type(word).and_then(described),
            _ => None,
        });
        if declared == Some(None) {
            return Err(error(format!(
                "E_CONST_TYPE: {name} must be an int, a double, a bool or a String"
            )));
        }
        let declared = declared.flatten();
        if let Some(args) = self.environment(key.0, written) {
            return self.at_startup(key, declared, args);
        }
        let value = self.fold(key.0, written, true)?;
        if let Some(declared) = declared
            && declared != kind(&value)
        {
            return Err(error(format!(
                "E_CONST_TYPE: {name} is declared {declared}, but its value is {}",
                kind(&value)
            )));
        }
        if matches!(&value, Expr::Text(text) if text.len() > MAX_TEXT) {
            return Err(error(format!("E_CONST: the text of {name} is too long")));
        }
        Ok(value)
    }
    /// What `std.env.read_env` is given, if `expr` is a call of it.
    fn environment<'a>(&self, unit: usize, expr: &'a Expr) -> Option<&'a [Expr]> {
        let Expr::Call(callee, args) = expr else {
            return None;
        };
        let Expr::Member(owner, name) = callee.as_ref() else {
            return None;
        };
        let root = match owner.as_ref() {
            Expr::Name(module) if module == "os" => "os",
            Expr::Member(root, module)
                if module == "env"
                    && matches!(root.as_ref(), Expr::Name(root) if root == "std") =>
            {
                "std"
            }
            _ => return None,
        };
        (name == "read_env" && !self.shadowed.contains(&(unit, root))).then_some(args)
    }
    /// The call that reads the variable from the runtime's copy.
    fn at_startup(&self, key: &Key, declared: Option<&str>, args: &[Expr]) -> Result<Expr, String> {
        let name = &key.1;
        if let Some(declared) = declared.filter(|ty| *ty != "a String") {
            return Err(error(format!(
                "E_CONST_TYPE: {name} is declared {declared}, but an environment variable is a String"
            )));
        }
        let [variable] = args else {
            return Err(error(
                "E_CONST: read_env takes the name of one environment variable",
            ));
        };
        let variable = self.fold(key.0, variable, true)?;
        if !matches!(variable, Expr::Text(_)) {
            return Err(error(format!(
                "E_CONST_TYPE: the name of an environment variable is a String, not {}",
                kind(&variable)
            )));
        }
        let module = Box::new(Expr::Name(ENVIRONMENT.into()));
        let callee = Box::new(Expr::Member(module, "text".into()));
        Ok(Expr::Call(callee, vec![variable]))
    }
    /// The literal that `expr`, written in `unit`, stands for. A part that does
    /// not run gives some literal of the right type.
    fn fold(&self, unit: usize, expr: &Expr, runs: bool) -> Result<Expr, String> {
        if let Some(key) = self.target(unit, expr, &[])? {
            let value = self.known(&key)?;
            if matches!(value, Expr::Call(..)) {
                return Err(error(format!(
                    "E_CONST: {} has its value when the program starts, so no other constant can use it",
                    key.1
                )));
            }
            return Ok(if runs { value } else { sample(&value) });
        }
        let value = match expr {
            Expr::Int(_) | Expr::Double(_) | Expr::Bool(_) | Expr::Text(_) => Ok(expr.clone()),
            _ if self.environment(unit, expr).is_some() => Err(error(
                "E_CONST: read_env can only be the whole value of a constant",
            )),
            Expr::Name(name) => Err(error(format!("E_UNBOUND: no constant {name}"))),
            Expr::Prefix(op, operand) => {
                let value = self.fold(unit, operand, runs)?;
                Ok(match (op.as_str(), value) {
                    ("-", Expr::Int(value)) => Expr::Int(value.checked_neg().ok_or_else(overflow)?),
                    ("-", Expr::Double(bits)) => double(-number(bits)),
                    ("~", Expr::Int(value)) => Expr::Int(!value),
                    ("!" | "not", Expr::Bool(value)) => Expr::Bool(!value),
                    (_, value) => {
                        return Err(error(format!(
                            "E_CONST_TYPE: {op} cannot be used on {} in a constant",
                            kind(&value)
                        )));
                    }
                })
            }
            Expr::Binary(op, left, right) => {
                let left = self.fold(unit, left, runs)?;
                let decided = match op.as_str() {
                    "&&" | "and" => matches!(left, Expr::Bool(false)),
                    "||" | "or" => matches!(left, Expr::Bool(true)),
                    _ => false,
                };
                let right = self.fold(unit, right, runs && !decided)?;
                binary(op, left, right)
            }
            Expr::Choose(test, yes, no) => {
                let test = self.fold(unit, test, runs)?;
                let chosen = matches!(test, Expr::Bool(true));
                let yes = self.fold(unit, yes, runs && chosen)?;
                let no = self.fold(unit, no, runs && !chosen)?;
                if kind(&yes) != kind(&no) {
                    return Err(error(
                        "E_CONST_TYPE: both values of an `if` have the same type",
                    ));
                }
                match test {
                    Expr::Bool(test) => Ok(if test { yes } else { no }),
                    _ => Err(error("E_CONST_TYPE: the test of an `if` is a bool")),
                }
            }
            _ => Err(error(
                "E_CONST: the value of a constant is made of literals, other constants and operators",
            )),
        }?;
        Ok(if runs { value } else { sample(&value) })
    }
}

fn described(ty: Ty) -> Option<&'static str> {
    Some(match ty {
        Ty::Int => "an int",
        Ty::Double => "a double",
        Ty::Bool => "a bool",
        Ty::Text => "a String",
        _ => return None,
    })
}
/// A literal of the same type on which no operator fails.
fn sample(value: &Expr) -> Expr {
    match value {
        Expr::Int(_) => Expr::Int(1),
        Expr::Double(_) => double(1.0),
        Expr::Bool(_) => Expr::Bool(true),
        _ => Expr::Text(String::new()),
    }
}
fn overflow() -> String {
    error("E_CONST_OVERFLOW: the value does not fit in an int")
}
fn number(bits: i64) -> f64 {
    f64::from_bits(bits as u64)
}
fn double(value: f64) -> Expr {
    Expr::Double(value.to_bits() as i64)
}
fn kind(value: &Expr) -> &'static str {
    match value {
        Expr::Int(_) => "an int",
        Expr::Double(_) => "a double",
        Expr::Bool(_) => "a bool",
        _ => "a String",
    }
}

/// An operator on two literals, with the meaning it has in a function.
fn binary(op: &str, left: Expr, right: Expr) -> Result<Expr, String> {
    let wrong = |left: &Expr, right: &Expr| {
        error(format!(
            "E_CONST_TYPE: {op} cannot be used on {} and {} in a constant",
            kind(left),
            kind(right)
        ))
    };
    let (a, b) = match (&left, &right) {
        (Expr::Int(a), Expr::Int(b)) if op != "/" => return integer(op, *a, *b),
        (Expr::Bool(a), Expr::Bool(b)) => {
            return Ok(Expr::Bool(match op {
                "&&" | "and" => *a && *b,
                "||" | "or" => *a || *b,
                "==" | "eq" => a == b,
                "!=" | "neq" | "^^" | "xor" => a != b,
                _ => return Err(wrong(&left, &right)),
            }));
        }
        (Expr::Text(a), Expr::Text(b)) => {
            return Ok(match op {
                "+" if a.len() + b.len() > MAX_TEXT => {
                    return Err(error("E_CONST: the text of a constant is too long"));
                }
                "+" => Expr::Text(format!("{a}{b}")),
                "==" | "eq" => Expr::Bool(a == b),
                "!=" | "neq" => Expr::Bool(a != b),
                _ => return Err(wrong(&left, &right)),
            });
        }
        (Expr::Int(a), Expr::Int(b)) => (*a as f64, *b as f64),
        (Expr::Int(a), Expr::Double(b)) => (*a as f64, number(*b)),
        (Expr::Double(a), Expr::Int(b)) => (number(*a), *b as f64),
        (Expr::Double(a), Expr::Double(b)) => (number(*a), number(*b)),
        _ => return Err(wrong(&left, &right)),
    };
    let result = match op {
        "+" => return Ok(double(a + b)),
        "-" => return Ok(double(a - b)),
        "*" => return Ok(double(a * b)),
        "/" => return Ok(double(a / b)),
        "==" | "eq" => a == b,
        "!=" | "neq" => a != b,
        "<" => a < b,
        "<=" => a <= b,
        ">" => a > b,
        ">=" => a >= b,
        _ => return Err(wrong(&left, &right)),
    };
    // The conversion of a large int could change the answer.
    let exact = |side: &Expr| !matches!(side, Expr::Int(n) if n.unsigned_abs() > 1 << 53);
    if !exact(&left) || !exact(&right) {
        return Err(error(
            "E_CONST_TYPE: this int is too large to compare with a double",
        ));
    }
    Ok(Expr::Bool(result))
}
fn integer(op: &str, a: i64, b: i64) -> Result<Expr, String> {
    let shift = || {
        u32::try_from(b)
            .ok()
            .filter(|by| *by < 64)
            .ok_or_else(|| error("E_CONST_OVERFLOW: a shift is by 0 to 63 bits"))
    };
    Ok(match op {
        "+" => Expr::Int(a.checked_add(b).ok_or_else(overflow)?),
        "-" => Expr::Int(a.checked_sub(b).ok_or_else(overflow)?),
        "*" => Expr::Int(a.checked_mul(b).ok_or_else(overflow)?),
        "&" => Expr::Int(a & b),
        "|" => Expr::Int(a | b),
        "^^" => Expr::Int(a ^ b),
        "<<<" => Expr::Int(a << shift()?),
        ">>>" => Expr::Int(((a as u64) >> shift()?) as i64),
        "ashr" => Expr::Int(a >> shift()?),
        "==" | "eq" => Expr::Bool(a == b),
        "!=" | "neq" => Expr::Bool(a != b),
        "<" => Expr::Bool(a < b),
        "<=" => Expr::Bool(a <= b),
        ">" => Expr::Bool(a > b),
        ">=" => Expr::Bool(a >= b),
        _ => {
            return Err(error(format!(
                "E_CONST_TYPE: {op} cannot be used on two ints in a constant"
            )));
        }
    })
}
