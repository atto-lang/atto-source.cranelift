//! Extension methods: functions with a receiver, which are called like methods
//! (atto-spec extension-methods-v1).
//!
//! `extension mtd (T self) f(...)` is a function of its file under a name that
//! no source text can spell, with the receiver as its first parameter. A call
//! `value.f(...)` finds it by the exact type of `value` among the extensions
//! that the calling file declares or imports by name. From there on it is an
//! ordinary direct call.
use super::*;

const PREFIX: &str = "$extension$";
/// Names that belong to the compiler, on every receiver.
const RESERVED: &[&str] = &["call", "apply", "init", "receive"];
/// The members of the built-in receivers, on any backend. A file that compiles
/// here must not meet another meaning of the same call elsewhere.
const SCALAR_MEMBERS: &[&str] = &["to_string", "size"];
const TEXT_MEMBERS: &[&str] = &[
    "to_string",
    "size",
    "length",
    "trim",
    "codepoints",
    "utf8_bytes",
    "starts_with",
    "ends_with",
    "contains_literal",
    "replace_literal",
    "split_literal",
    "is_identifier",
    "is_route_segment",
];

/// The name of the function behind the extension `name`.
pub(super) fn symbol(name: &str) -> String {
    format!("{PREFIX}{name}")
}
/// The name that the source writes for a function.
pub(super) fn written(name: &str) -> &str {
    name.strip_prefix(PREFIX).unwrap_or(name)
}
fn is_symbol(name: &str) -> bool {
    name.starts_with(PREFIX)
}

/// The extensions that each file can call, by file and name, with the type of
/// the receiver.
pub(super) type Active = HashMap<(usize, String), Vec<(Ty, usize)>>;

impl Parser {
    /// Whether `extension mtd` follows. Alone, `extension` is an ordinary name.
    pub(super) fn at_extension(&self) -> bool {
        self.peek() == "extension" && self.tokens.get(self.at + 1).is_some_and(|v| v == "mtd")
    }
    /// The name in `extension mtd (T self) name(...)`.
    pub(super) fn extension_name(&self) -> Option<&str> {
        let mut words = self.tokens[self.at..].iter().map(String::as_str);
        words.find(|word| *word == ")")?;
        words.next().filter(|name| *name != "<eof>")
    }
    pub(super) fn extension(&mut self, public: Visibility) -> Result<RawFunction, String> {
        const RECEIVER: &str =
            "write the receiver of an extension as `(T self)`, `(self: T)` or `(mut self: T)`";
        self.need("extension")?;
        self.need("mtd")?;
        self.need("(")?;
        let writes = self.eat("mut");
        let ty = if self.eat("self") {
            self.need(":")?;
            self.ty(0)?
        } else {
            let ty = self.ty(0)?;
            if writes || !self.eat("self") {
                return Err(error(RECEIVER));
            }
            ty
        };
        if !self.eat(")") {
            return Err(error(RECEIVER));
        }
        if !ty.args.is_empty() || ty.lifetime.is_some() {
            return Err(refused(&ty, "a generic type has no extensions"));
        }
        let name = self.name()?;
        if self.peek() == "<" {
            return Err(error(format!(
                "E_UNSUPPORTED: the extension {name} has type parameters"
            )));
        }
        let mut function = self.function(name, public, false, false)?;
        function.name = symbol(&function.name);
        let receiver = Parameter {
            name: "self".into(),
            ty,
            loan: if writes {
                Loan::BorrowMut
            } else {
                Loan::Default
            },
            rebind: false,
            take: false,
        };
        function.params.insert(0, receiver);
        Ok(function)
    }
}

fn refused(receiver: &TypeSyntax, reason: &str) -> String {
    let name = receiver.name.join(".");
    error(format!(
        "E_EXTENSION_RECEIVER: {name} cannot be extended; {reason}"
    ))
}

/// A file has one extension or function of each name, whatever its parameters,
/// so that the call through a namespace is never a choice.
pub(super) fn check_names(functions: &[RawFunction]) -> Result<(), String> {
    for (at, function) in functions.iter().enumerate() {
        let name = written(&function.name);
        let twice = |other: &RawFunction| written(&other.name) == name;
        if is_symbol(&function.name)
            && (functions[..at].iter().any(twice) || functions[at + 1..].iter().any(twice))
        {
            return Err(error(format!(
                "E_DUPLICATE: {name} is an extension, so the file can declare no other function or extension of that name"
            )));
        }
    }
    Ok(())
}

/// Binds `import extension f as g from ...` in `user`.
pub(super) fn import(
    user: &mut RawUnit,
    other: &RawUnit,
    index: usize,
    import: &LinkedUnit,
    from: &Reach,
) -> Result<(), String> {
    let name = &import.exported_name;
    let declared = symbol(name);
    let target = if let Some(function) = other.functions.iter().find(|f| f.name == declared) {
        if !other.reach.admits(&declared, function.public, from) {
            return Err(error(format!("E_PRIVATE: private extension {name}")));
        }
        (index, declared)
    } else if let Some(line) = other.reexport_for(name, "extension", from)? {
        line.target.clone().unwrap_or((index, declared))
    } else {
        let function = other.functions.iter().any(|f| f.name == *name);
        let kind = other.type_keyword(name).map(|(keyword, _)| keyword);
        return Err(error(match kind.or(function.then_some("fnc")) {
            Some(kind) => {
                format!("E_IMPORT_KIND: {name} is not an extension; write `import {kind}`")
            }
            None => format!("E_UNBOUND: the file declares no extension {name}"),
        }));
    };
    let binding = (import.local_name.clone(), target);
    user.named.extensions.push(binding);
    Ok(())
}

impl Declarations {
    /// Checks the receiver type of an extension before its signature is kept.
    pub(super) fn check_receiver(&self, unit: usize, function: &RawFunction) -> Result<(), String> {
        let Some(receiver) = function
            .params
            .first()
            .filter(|_| is_symbol(&function.name))
        else {
            return Ok(());
        };
        const KINDS: &str = "a receiver is a scalar, a String or a plain struct, class or enum";
        let actor = match receiver.ty.name.as_slice() {
            [name] => self.actor_names.contains_key(&(unit, name.clone())),
            [alias, name] => self.units[unit]
                .imports
                .get(alias)
                .is_some_and(|other| self.actor_names.contains_key(&(*other, name.clone()))),
            _ => false,
        };
        if actor {
            return Err(refused(&receiver.ty, KINDS));
        }
        let ty = self.resolve_type(unit, &receiver.ty)?;
        let home = match ty {
            Ty::Int | Ty::Double | Ty::Bool | Ty::Text => None,
            Ty::Class(id) => {
                let class = &self.classes[id];
                let raw = self.units[class.unit].classes.iter();
                let copy = |raw: &RawClass| raw.name == class.name && raw.copy;
                if raw.into_iter().any(copy) {
                    return Err(refused(&receiver.ty, "a generic type has no extensions"));
                }
                Some(class.unit)
            }
            Ty::Enum(id) | Ty::Data(id) | Ty::Owning(id) => {
                let mut names = self.enum_names.iter();
                let declares = |unit: usize, name: &str| {
                    let mut enums = self.units[unit].enums.iter();
                    enums.any(|item| item.export().0 == name)
                };
                let home =
                    names.find(|((unit, name), found)| **found == id && declares(*unit, name));
                let Some(((home, name), _)) = home else {
                    return Err(refused(&receiver.ty, KINDS));
                };
                if name.contains('<') {
                    return Err(refused(&receiver.ty, "a generic type has no extensions"));
                }
                Some(*home)
            }
            _ => return Err(refused(&receiver.ty, KINDS)),
        };
        if receiver.loan == Loan::BorrowMut && !matches!(ty, Ty::Class(_)) {
            return Err(refused(
                &receiver.ty,
                "only the receiver of a struct or class may be `mut self`",
            ));
        }
        if let Some(home) = home {
            let (own, other) = (&self.units[unit].reach, &self.units[home].reach);
            if home == unit || own.scope.is_some() && own.scope == other.scope {
                return Err(error(format!(
                    "E_EXTENSION_OWNED: {} is declared in this namespace; write an ordinary `mtd`",
                    receiver.ty.name.join(".")
                )));
            }
        }
        Ok(())
    }
    /// Lists the extensions of each file. Call once every function has its number.
    pub(super) fn activate_extensions(&mut self) -> Result<(), String> {
        let mut found = Vec::new();
        for ((unit, name, _), id) in &self.function_names {
            if is_symbol(name) && self.functions[*id].unit == *unit {
                found.push((*unit, written(name).to_owned(), *id));
            }
            for (user, file) in self.units.iter().enumerate() {
                let imports = file.named.extensions.iter();
                let imports =
                    imports.filter(|(_, (owner, declared))| owner == unit && declared == name);
                found.extend(imports.map(|(local, _)| (user, local.clone(), *id)));
            }
        }
        // The first message must not depend on the order of a hash table.
        found.sort_unstable();
        for (user, name, id) in found {
            let ty = self.functions[id].params[0].ty;
            self.check_free_name(user, ty, &name)?;
            let active = self.extensions.entry((user, name.clone())).or_default();
            if active.iter().any(|(other, _)| *other == ty) {
                return Err(error(format!(
                    "E_DUPLICATE: two extensions {name} for the same type are active in one file"
                )));
            }
            active.push((ty, id));
        }
        Ok(())
    }
    /// A member always wins, so an extension that one hides is refused.
    fn check_free_name(&self, user: usize, receiver: Ty, name: &str) -> Result<(), String> {
        let member = match receiver {
            Ty::Text => TEXT_MEMBERS.contains(&name),
            Ty::Class(id) => {
                let class = &self.classes[id];
                let (home, user) = (&self.units[class.unit].reach, &self.units[user].reach);
                let mut fields = class.fields.iter();
                let mut methods = self
                    .method_names
                    .iter()
                    .filter(|((owner, _, _), _)| *owner == id);
                fields.any(|field| field.name == name && home.opens(field.public, user))
                    || methods.any(|((_, method, _), index)| {
                        method == name && home.opens(self.functions[*index].public, user)
                    })
            }
            Ty::Int | Ty::Double | Ty::Bool => SCALAR_MEMBERS.contains(&name),
            _ => false,
        };
        let reason = if RESERVED.contains(&name) {
            "that name belongs to the compiler"
        } else if member {
            "the receiver has a member of that name"
        } else {
            return Ok(());
        };
        Err(error(format!(
            "E_EXTENSION_SHADOWS_MEMBER: an extension cannot be named {name} here; {reason}"
        )))
    }
    /// The extension that `alias.name(receiver, ...)` calls.
    pub(super) fn qualified_extension(
        &self,
        unit: usize,
        name: &str,
        arity: usize,
    ) -> Option<usize> {
        let key = (unit, symbol(name), arity);
        self.function_names.get(&key).copied()
    }
    /// Why `name(...)` calls nothing, when only an extension has that name.
    pub(super) fn unbound_extension(&self, unit: usize, name: &str) -> Option<String> {
        let key = (unit, name.to_owned());
        self.extensions.contains_key(&key).then(|| {
            error(format!(
                "E_UNBOUND: {name} is an extension; call it on a value, like `value.{name}(...)`"
            ))
        })
    }
}

impl Checker<'_> {
    /// The extension `name` that this file can call on a value of `receiver`.
    /// A row of a column store is read and written like the object it stands for.
    pub(super) fn extension(&self, receiver: Ty, name: &str) -> Option<usize> {
        let receiver = match receiver {
            Ty::Row(class) => Ty::Class(class),
            other => other,
        };
        let key = (self.signature.unit, name.to_owned());
        let active = self.declarations.extensions.get(&key)?;
        let mut active = active.iter();
        active
            .find(|(ty, _)| *ty == receiver)
            .map(|(_, index)| *index)
    }
}
