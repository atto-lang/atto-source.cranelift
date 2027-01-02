//! `type Name = T;`, also written `define type Name as T;`: a second name for a
//! type (atto-spec opaque-newtypes-bounds-const-generics-v1). Every use is
//! replaced before generic declarations are copied, so later passes never see
//! an alias. The other files of its namespace can use it too.
use super::*;
use generics::{Node, walk_unit};

impl Parser {
    /// The declaration after `type`.
    pub(super) fn type_alias(
        &mut self,
        equals: &str,
        public: Visibility,
    ) -> Result<(String, TypeSyntax, Visibility), String> {
        let name = self.name()?;
        if self.peek() == "<" {
            return Err(error(
                "E_GENERIC: a generic type alias is not supported yet",
            ));
        }
        self.need(equals)?;
        let ty = self.ty(0)?;
        self.need(";")?;
        Ok((name, ty, public))
    }
}

/// The aliases of every file, and where each file finds the ones it can use.
struct Aliases {
    /// By the unit that declares it, as written there.
    written: HashMap<(usize, String), TypeSyntax>,
    /// The same types in a form that means the same in every unit.
    placed: HashMap<(usize, String), TypeSyntax>,
    /// The unit that declares `name` and its name there, by the unit that uses it.
    homes: Homes,
    /// The same for `module.name`, by the unit that uses it and the module.
    members: Members,
}
type Homes = HashMap<(usize, String), (usize, String)>;
type Members = HashMap<(usize, String, String), (usize, String)>;

/// Replaces every use of a type alias by the type it stands for.
pub(super) fn expand(units: &mut [RawUnit]) -> Result<(), String> {
    let mut written = HashMap::new();
    let mut visible = HashMap::new();
    for (index, unit) in units.iter_mut().enumerate() {
        for (name, ty, public) in std::mem::take(&mut unit.aliases) {
            let taken = unit.declares_type(&name) || generics::is_type_word(&name);
            if taken || written.contains_key(&(index, name.clone())) {
                return Err(error(format!("E_DUPLICATE: type {name}")));
            }
            visible.insert((index, name.clone()), public);
            written.insert((index, name), ty);
        }
    }
    if written.is_empty() {
        return Ok(());
    }
    let mut homes = HashMap::new();
    for (owner, name) in written.keys() {
        for user in 0..units.len() {
            let key = (user, name.clone());
            let other = units[user].declares_type(name) || written.contains_key(&key);
            if user == *owner || !other && namespace::sees(units, user, *owner, name) {
                homes.insert(key, (*owner, name.clone()));
            }
        }
    }
    for (user, unit) in units.iter().enumerate() {
        for (local, target) in &unit.named.types {
            if written.contains_key(target) && !unit.declares_type(local) {
                homes.entry((user, local.clone())).or_insert(target.clone());
            }
        }
    }
    // `module.Name`, where the module is an imported file or namespace.
    let mut members = HashMap::new();
    for (user, unit) in units.iter().enumerate() {
        for (module, owner) in &unit.imports {
            let key = |name: &String| (user, module.clone(), name.clone());
            let other = &units[*owner];
            let named = other.named.types.iter();
            let named = named.filter(|(_, target)| other.facade && written.contains_key(target));
            members.extend(named.map(|(name, target)| (key(name), target.clone())));
            let own = visible.iter().filter(|((home, name), public)| {
                home == owner && other.reach.admits(name, **public, &unit.reach)
            });
            members.extend(own.map(|(home, _)| (key(&home.1), home.clone())));
        }
    }
    let mut placed = HashMap::new();
    for ((owner, name), ty) in &written {
        // Only another file needs this form.
        if units.len() > 1 {
            let mut ty = ty.clone();
            place(&mut ty, units, (&homes, &members), *owner)?;
            placed.insert((*owner, name.clone()), ty);
        }
    }
    let aliases = Aliases {
        written,
        placed,
        homes,
        members,
    };
    // An alias that nothing uses must still name a type without a cycle.
    for ((unit, _), ty) in &aliases.written {
        aliases.replace(&mut ty.clone(), *unit, 0)?;
    }
    for (index, unit) in units.iter_mut().enumerate() {
        for ty in &mut unit.stores {
            aliases.replace(ty, index, 0)?;
        }
        walk_unit(unit, &mut |node| match node {
            Node::Type(ty) => aliases.replace(ty, index, 0),
            _ => Ok(()),
        })?;
    }
    Ok(())
}

impl Aliases {
    fn replace(&self, ty: &mut TypeSyntax, unit: usize, depth: usize) -> Result<(), String> {
        let key = match ty.name.as_slice() {
            [name] => Some((unit, name.clone())),
            _ => generics::placed_name(&ty.name)?,
        };
        let member = match ty.name.as_slice() {
            [module, name] => self.members.get(&(unit, module.clone(), name.clone())),
            _ => None,
        };
        let home = key.and_then(|key| self.homes.get(&key));
        if let Some(home) = member.or(home) {
            let name = &home.1;
            if depth == self.written.len() {
                return Err(error(format!("E_TYPE: type {name} refers to itself")));
            }
            if !ty.args.is_empty() {
                return Err(error(format!("E_GENERIC: {name} takes no type arguments")));
            }
            let from = if home.0 == unit {
                &self.written
            } else {
                &self.placed
            };
            *ty = from
                .get(home)
                .cloned()
                .ok_or_else(|| error("missing type alias"))?;
            return self.replace(ty, unit, depth + 1);
        }
        ty.args
            .iter_mut()
            .try_for_each(|ty| self.replace(ty, unit, depth))
    }
}

/// Rewrites a type written in `unit` so that it can be read in another file.
fn place(
    ty: &mut TypeSyntax,
    units: &[RawUnit],
    (homes, members): (&Homes, &Members),
    unit: usize,
) -> Result<(), String> {
    for argument in &mut ty.args {
        place(argument, units, (homes, members), unit)?;
    }
    let home;
    let (owner, name) = match ty.name.as_slice() {
        [name] => {
            let declared = units[unit].declares_type(name)
                || namespace::type_home(units, unit, name).0 != unit
                || homes.contains_key(&(unit, name.clone()));
            if !declared {
                return Ok(());
            }
            (unit, name)
        }
        [module, name] => {
            let Some(owner) = units[unit].imports.get(module) else {
                return Ok(());
            };
            let private = || error(format!("private type {module}.{name}"));
            if let Some(alias) = members.get(&(unit, module.clone(), name.clone())) {
                (alias.0, &alias.1)
            } else if units[*owner]
                .provider
                .is_some_and(|provider| !provider.has_source() || provider.ty(name).is_some())
            {
                (*owner, name)
            } else {
                home = namespace::member(units, *owner, name).ok_or_else(private)?;
                if !units[home.0].admits_type(&home.1, &units[unit].reach) {
                    return Err(private());
                }
                (home.0, &home.1)
            }
        }
        _ => return Ok(()),
    };
    ty.name = generics::placed(owner, name.clone()).name;
    Ok(())
}
