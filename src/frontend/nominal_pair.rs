//! `Pair<V>`, `Pair.of(key, value)` and `key := value` (atto-spec
//! pair-literals-and-bindings-v3).
//!
//! A pair is an ordinary generic class that the compiler brings along, so it owns
//! and drops its value like any other class. A file that gives the name `Pair` to
//! something of its own keeps it, and `:=` still makes a built-in pair there.
use super::*;
use generics::{Node, Visit, walk_unit};

const NAME: &str = "Pair";
/// What `:=` calls. No program can write this name.
const MAKE: &str = "$pair";
pub(super) const ARROW: &str = ":=";
const SOURCE: &str = "
define pub class Pair<V> as
  pub final String key;
  pub final V value;
  constructor(rebind String key, rebind V value) { self.key = take! key; self.value = take! value; }
end
pub fnc make<V>(rebind String key, rebind V value): Pair<V> { return new Pair<V>(take! key, take! value); }
";

/// What a file has of pairs.
#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(super) enum Use {
    #[default]
    Nothing,
    /// The word `Pair`, which may mean something else.
    Name,
    Arrow,
}

impl Parser {
    pub(super) fn pair_use(&self) -> Use {
        let has = |word| self.tokens.iter().any(|token| token == word);
        if has(ARROW) {
            Use::Arrow
        } else if has(NAME) {
            Use::Name
        } else {
            Use::Nothing
        }
    }
    pub(super) fn at_pair(&self) -> bool {
        self.tokens
            .get(self.at + 1)
            .is_some_and(|next| next == ARROW)
    }
    /// `key := value`. The name on the left is the key itself and is not read.
    pub(super) fn pair(&mut self, depth: usize) -> Result<Expr, String> {
        let key = if self.peek().starts_with(['"', '\'']) {
            let text = crate::frontend::quoted_source::decode_ordinary(self.peek())?;
            self.at += 1;
            text
        } else {
            self.name()?
        };
        let root = self.at;
        let value = self.pair_value(key, depth)?;
        self.root = root;
        Ok(value)
    }
    /// The rest of a pair, from `:=` on.
    pub(super) fn pair_value(&mut self, key: String, depth: usize) -> Result<Expr, String> {
        self.need(ARROW)?;
        let chain =
            || error("E_PAIR_CHAIN: put parentheses around one of the pairs; `:=` does not chain");
        if self.at_pair() {
            return Err(chain());
        }
        let value = self.expr(0, depth + 1)?;
        if self.peek() == ARROW {
            return Err(chain());
        }
        let callee = Box::new(Expr::Name(MAKE.into()));
        Ok(Expr::Call(callee, vec![Expr::Text(key), value]))
    }
}

/// Resolve shorthand before overload and generic inference. Only the internal
/// constructor from `key := value` proves a Pair key here. A user class called
/// Pair or an explicit `label: variable` must retain the whole object.
pub(super) fn resolve_puns(unit: &mut RawUnit) -> Result<(), String> {
    let mut scopes = vec![HashMap::<String, Option<String>>::new()];
    let mut last = String::new();
    walk_unit(unit, &mut |node| {
        match node {
            Node::Open => scopes.push(HashMap::new()),
            Node::Close => {
                scopes.pop();
            }
            Node::Bind(name) => {
                last = name.to_owned();
                scopes.last_mut().unwrap().insert(last.clone(), None);
            }
            Node::Fixed(Expr::Call(callee, args)) if matches!(callee.as_ref(), Expr::Name(name) if name == MAKE) => {
                if let [Expr::Text(key), _] = args.as_slice() {
                    scopes
                        .last_mut()
                        .unwrap()
                        .insert(last.clone(), Some(key.clone()));
                }
            }
            Node::Expr(Expr::NamedArg(label, value)) if label.starts_with(':') => {
                label.remove(0);
                if let Some(Some(key)) = scopes.iter().rev().find_map(|scope| scope.get(label)) {
                    *label = key.clone();
                    **value = Expr::Member(value.clone(), "value".into());
                }
            }
            _ => {}
        }
        Ok(())
    })
}

impl ModuleGraph {
    /// Declares the built-in pairs, if a file may use them.
    pub(super) fn add_pairs(&mut self) -> Result<(), String> {
        if self.units.iter().all(|unit| unit.pairs == Use::Nothing) {
            return Ok(());
        }
        let library = self.units.len();
        let own: Vec<bool> = (0..library)
            .map(|user| {
                let unit = &self.units[user];
                let (home, _) = namespace::type_home(&self.units, user, NAME);
                home != user
                    || unit.declares_type(NAME)
                    || unit.imports.contains_key(NAME)
                    || unit.aliases.iter().any(|(name, _, _)| name == NAME)
            })
            .collect();
        let used = self
            .units
            .iter()
            .zip(&own)
            .any(|(unit, own)| match unit.pairs {
                Use::Nothing => false,
                Use::Name => !own,
                Use::Arrow => true,
            });
        if !used {
            return Ok(());
        }
        for (unit, own) in self.units.iter_mut().zip(own) {
            if unit.facade {
                continue;
            }
            let make = (library, "make".to_owned());
            unit.named.functions.insert(MAKE.into(), make);
            if !own {
                unit.named
                    .types
                    .insert(NAME.into(), (library, NAME.to_owned()));
                bind(unit)?;
            }
        }
        let mut built_in = Parser::new(SOURCE, &[])?.unit(false, true)?;
        built_in.built_in = true;
        self.units.push(built_in);
        Ok(())
    }
}

/// Reads `Pair.of(key, value)` and `Pair<String, V>` as their plain forms.
fn bind(unit: &mut RawUnit) -> Result<(), String> {
    let function = unit.functions.iter().any(|function| function.name == NAME);
    for (_, ty, _) in &mut unit.aliases {
        plain_type(ty)?;
    }
    // The names that are bound now. `None` starts a block.
    let mut bound: Vec<Option<String>> = Vec::new();
    let visit: &mut Visit<'_> = &mut |node| {
        match node {
            Node::Open => bound.push(None),
            Node::Bind(name) => bound.push(Some(name.to_owned())),
            Node::Close => while let Some(Some(_)) = bound.pop() {},
            Node::Type(ty) => plain_type(ty)?,
            Node::Expr(Expr::Call(callee, arguments)) => {
                if function || bound.iter().flatten().any(|name| name == NAME) {
                    return Ok(());
                }
                let callee = match callee.as_mut() {
                    Expr::Generic(callee, _) => callee.as_mut(),
                    callee => callee,
                };
                let makes = match callee {
                    Expr::Name(name) => name == NAME,
                    Expr::Member(owner, member) => {
                        member == "of" && matches!(owner.as_ref(), Expr::Name(name) if name == NAME)
                    }
                    _ => false,
                };
                if makes && arguments.len() != 2 {
                    return Err(error(format!(
                        "E_ARITY: Pair.of takes a key and a value, found {} arguments",
                        arguments.len()
                    )));
                }
                if makes {
                    *callee = Expr::Name(MAKE.into());
                }
            }
            _ => {}
        }
        Ok(())
    };
    walk_unit(unit, visit)
}

/// `Pair<String, V>` is an older spelling of `Pair<V>`.
fn plain_type(ty: &mut TypeSyntax) -> Result<(), String> {
    if ty.name == [NAME] && ty.args.len() == 2 {
        let key = ty.args.remove(0);
        let text = matches!(key.name.as_slice(), [name] if primitive_type(name) == Some(Ty::Text));
        if !text {
            return Err(error("E_TYPE: the key of a Pair is a String"));
        }
    }
    ty.args.iter_mut().try_for_each(plain_type)
}
