//! Files of one namespace are one scope: a name that a file does not declare
//! can be a top-level declaration of another file, without an import
//! (atto-spec 2026-12-31-same-namespace-access). Each lookup table gets a second
//! entry for such a name, so a lookup by file and name needs no other step.
use super::*;

/// The declarations that a file imports one by one, by local name: the unit that
/// declares each and its name there.
#[derive(Clone, Default)]
pub(super) struct Named {
    pub(super) types: HashMap<String, (usize, String)>,
    pub(super) functions: HashMap<String, (usize, String)>,
    pub(super) consts: HashMap<String, (usize, String)>,
    /// One name may stand for extensions of several types.
    pub(super) extensions: Vec<(String, (usize, String))>,
    /// Every file that the imports name.
    pub(super) files: Vec<usize>,
}
impl Named {
    fn contains(&self, name: &str) -> bool {
        self.types.contains_key(name)
            || self.functions.contains_key(name)
            || self.consts.contains_key(name)
    }
}

/// Binds `import class Foo as Bar from ...` and the like in `user`.
pub(super) fn import_one(
    user: &mut RawUnit,
    other: &RawUnit,
    index: usize,
    import: &LinkedUnit,
) -> Result<(), String> {
    let (name, local) = (&import.exported_name, &import.local_name);
    // The keyword and visibility of each declaration with this name.
    let mut found: Vec<(&str, Visibility)> = Vec::new();
    if import.kind == LinkedImportKind::Function {
        let functions = other.functions.iter().filter(|f| f.name == *name);
        found.extend(functions.map(|function| ("fnc", function.public)));
    } else {
        found.extend(other.type_keyword(name));
    }
    let keyword = match import.kind {
        LinkedImportKind::Type(keyword) => keyword,
        _ => "fnc",
    };
    let from = Reach {
        scope: import.importer_scope.clone(),
        package: import.importer_package.clone(),
        ..Reach::default()
    };
    if import.kind == LinkedImportKind::Type("extension") {
        return extension::import(user, other, index, import, &from);
    }
    let mut target = (index, name.clone());
    let mut forwarded = false;
    if found.is_empty()
        && let Some(line) = other.reexport_for(name, keyword, &from)?
    {
        found.push((line.kind, Visibility::Public));
        target = line.target.clone().unwrap_or(target);
        forwarded = true;
    }
    // What the name is instead, for the message.
    if found.is_empty() {
        let extension = extension::symbol(name);
        let declares = |name: &str| other.functions.iter().any(|f| f.name == name);
        let function = declares(name).then_some("fnc");
        let extension = declares(&extension).then_some("extension");
        let other = other.type_keyword(name).map(|(keyword, _)| keyword);
        let other = other.or(function).or(extension);
        found.extend(other.map(|keyword| (keyword, Visibility::Private)));
    }
    match found.first() {
        Some((actual, _)) if *actual != keyword => {
            return Err(error(format!(
                "E_IMPORT_KIND: {name} is not a {keyword}; write `import {actual}`"
            )));
        }
        Some(_) => {}
        None => {
            return Err(error(format!(
                "E_UNBOUND: the file declares no {keyword} {name}"
            )));
        }
    }
    if !forwarded
        && !other.reach.shares(name, &from)
        && !found
            .iter()
            .any(|(_, public)| other.reach.opens(*public, &from))
    {
        return Err(error(format!("E_PRIVATE: private {keyword} {name}")));
    }
    let declared = user.type_keyword(local).is_some()
        || user
            .functions
            .iter()
            .any(|function| function.name == *local);
    if declared || local == "main" || generics::is_type_word(local) {
        return Err(error(format!(
            "E_DUPLICATE_NAME: the file cannot import {local}, which it already declares or which is reserved"
        )));
    }
    let constant = keyword == "const" || user.named.consts.contains_key(local);
    if constant && user.named.contains(local) {
        return Err(error(format!("E_DUPLICATE: const {local}")));
    }
    let names = match import.kind {
        LinkedImportKind::Function => &mut user.named.functions,
        LinkedImportKind::Type("const") => &mut user.named.consts,
        _ => &mut user.named.types,
    };
    match names.insert(local.clone(), target) {
        None => Ok(()),
        Some(_) => Err(error("duplicate import binding")),
    }
}

impl RawUnit {
    /// Each type and function at the top level of a file, whether it is a
    /// function, and its visibility. A module has only members.
    fn declared(&self) -> Vec<(bool, &str, Visibility)> {
        if self.module.is_some() {
            return Vec::new();
        }
        let functions = self.functions.iter();
        let mut names: Vec<_> = functions
            .map(|function| (true, function.name.as_str(), function.public))
            .collect();
        let classes = self.classes.iter().map(|item| item.name.as_str());
        let interfaces = self.interfaces.iter().map(|item| item.name.as_str());
        let actors = self.actors.iter().map(|item| item.name.as_str());
        let enums = self.enums.iter().map(|item| item.export().0);
        let errors = self.errors.iter().map(errors::RawError::name);
        let aliases = self.aliases.iter().map(|(name, _, _)| name.as_str());
        let types = classes.chain(interfaces).chain(actors);
        let consts = self.consts.iter().map(|item| item.name.as_str());
        let types = types
            .chain(enums)
            .chain(errors)
            .chain(aliases)
            .chain(consts);
        names.extend(types.filter_map(|name| Some((false, name, self.type_keyword(name)?.1))));
        names
    }
    /// The keyword that declares the type `name`, and whether it is public.
    pub(super) fn type_keyword(&self, name: &str) -> Option<(&'static str, Visibility)> {
        let class = self.classes.iter().find(|class| class.name == name);
        let interface = self.interfaces.iter().find(|other| other.name == name);
        let actor = self.actors.iter().find(|actor| actor.name == name);
        let mut enums = self.enums.iter().map(enums::RawEnum::export);
        let failure = self.errors.iter().find(|class| class.name() == name);
        let alias = self.aliases.iter().find(|(alias, _, _)| alias == name);
        let constant = self.consts.iter().find(|item| item.name == name);
        class
            .map(|class| {
                (
                    if class.value_type { "struct" } else { "class" },
                    class.public,
                )
            })
            .or_else(|| interface.map(|interface| ("interface", interface.public)))
            .or_else(|| actor.map(|actor| ("actor", actor.public)))
            .or_else(|| failure.map(|class| ("class", class.public())))
            .or_else(|| {
                enums
                    .find(|item| item.0 == name)
                    .map(|(_, public)| ("enum", public))
            })
            .or_else(|| alias.map(|(_, _, public)| ("type", *public)))
            .or_else(|| constant.map(|item| ("const", item.public)))
    }
    /// Whether this is the module `name`.
    pub(super) fn is_module(&self, name: &str) -> bool {
        self.module.as_ref().is_some_and(|(own, _)| own == name)
    }
    /// Whether the file declares a class, interface, enum, actor or error `name`.
    pub(super) fn declares_type(&self, name: &str) -> bool {
        self.classes.iter().any(|class| class.name == name)
            || self.interfaces.iter().any(|other| other.name == name)
            || self.enums.iter().any(|other| other.export().0 == name)
            || self.actors.iter().any(|actor| actor.name == name)
            || self.errors.iter().any(|other| other.name() == name)
    }
    /// Whether `user` may use the type `name` of this file.
    pub(super) fn admits_type(&self, name: &str, user: &Reach) -> bool {
        let public = self.type_keyword(name).map(|(_, public)| public);
        self.reach
            .admits(name, public.unwrap_or(Visibility::Private), user)
    }
}

/// Whether `user` sees `name` of `owner` without an import. An import of the
/// same name is nearer. The entry of a program belongs to that program.
pub(super) fn sees(units: &[RawUnit], user: usize, owner: usize, name: &str) -> bool {
    user != owner
        && name != "main"
        && !name.starts_with('$')
        && units[owner].reach.shares(name, &units[user].reach)
        && !units[user].facade
        && !units[user].imports.contains_key(name)
        && !units[user].named.contains(name)
}

/// The unit that declares the type written `name` in `user`, and its name there;
/// `user` itself when no other file does.
pub(super) fn type_home(units: &[RawUnit], user: usize, name: &str) -> (usize, String) {
    if !units[user].declares_type(name) {
        if let Some(target) = units[user].named.types.get(name) {
            return target.clone();
        }
        let mut owners = 0..units.len();
        if let Some(owner) = owners
            .find(|owner| sees(units, user, *owner, name) && units[*owner].declares_type(name))
        {
            return (owner, name.to_owned());
        }
    }
    (user, name.to_owned())
}

/// The declaration that `name` means in the imported unit `owner`: the unit and
/// its name there. Everything that reads `alias.Name` before the lookup tables
/// are made has to ask this.
pub(super) fn member(units: &[RawUnit], owner: usize, name: &str) -> Option<(usize, String)> {
    if units[owner].facade {
        return units[owner].named.types.get(name).cloned();
    }
    Some((owner, name.to_owned()))
}

/// The words in the tokens of a file, also those in quoted text.
pub(super) fn words(tokens: &[String]) -> HashSet<String> {
    let words = tokens
        .iter()
        .flat_map(|token| token.split(|c: char| !c.is_ascii_alphanumeric() && c != '_'));
    words
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

/// `alias.module` for each module in an imported namespace. The parser reads it
/// as one word, like a dotted module name.
pub(super) fn members(imports: &[LinkedUnit]) -> Vec<String> {
    let mut found = Vec::new();
    let namespaces = imports.iter().filter(|unit| {
        unit.kind == LinkedImportKind::Namespace
            && !unit.local_name.starts_with('$')
            && !unit.compiler_owned
    });
    for import in namespaces {
        let files = if import.package_namespace() {
            import.imports.as_slice()
        } else {
            std::slice::from_ref(import)
        };
        for file in files.iter().filter(|file| file.source.contains("module")) {
            // The import itself reports a file that does not parse.
            let parsed = Parser::new(&file.source, &file.imports);
            let Ok(unit) = parsed.and_then(|parser| parser.unit(false, true)) else {
                continue;
            };
            let own = std::iter::once(&unit).chain(&unit.file_modules);
            let own = own.filter_map(|unit| unit.module.as_ref());
            let own = own.map(|(name, _)| name);
            let published = unit.module_lines().map(|line| &line.published);
            let names = own.chain(published);
            found.extend(names.map(|name| format!("{}.{name}", import.local_name)));
        }
    }
    found
}

/// The names a file offers to other packages, for a dotted module its first part.
pub(crate) fn published_names(source: &str) -> Result<Vec<String>, String> {
    let unit = Parser::new(source, &[])?.unit(false, true)?;
    let mut names: Vec<String> = unit
        .declared()
        .into_iter()
        .filter(|(_, _, public)| *public == Visibility::Public)
        .map(|(_, name, _)| extension::written(name).to_owned())
        .collect();
    let modules = std::iter::once(&unit).chain(&unit.file_modules);
    let modules = modules.filter_map(|unit| unit.module.as_ref());
    names.extend(
        modules
            .filter(|(_, public)| *public)
            .map(|(name, _)| name.clone()),
    );
    let lines = unit.reexports.iter();
    let lines = lines.filter(|line| line.visibility == Visibility::Public);
    names.extend(lines.map(|line| line.published.clone()));
    for name in &mut names {
        name.truncate(name.find('.').unwrap_or(name.len()));
    }
    Ok(names)
}

/// The names a file offers to its namespace, for a dotted module its first part.
pub(crate) fn shared_names(source: &str) -> Result<Vec<String>, String> {
    let unit = Parser::new(source, &[])?.unit(false, true)?;
    let module = |unit: &RawUnit| {
        let (name, _) = unit.module.as_ref().filter(|_| !unit.internal_module)?;
        name.split('.').next().map(str::to_owned)
    };
    // A file that holds only one module is that module.
    if unit.module.is_some() {
        return Ok(module(&unit).into_iter().collect());
    }
    let mut names: Vec<String> = unit.file_modules.iter().filter_map(module).collect();
    names.extend(unit.functions.into_iter().map(|f| f.name));
    names.extend(unit.classes.into_iter().map(|class| class.name));
    names.extend(unit.interfaces.into_iter().map(|interface| interface.name));
    names.extend(unit.actors.into_iter().map(|actor| actor.name));
    names.extend(unit.errors.iter().map(|class| class.name().to_owned()));
    names.extend(unit.enums.iter().map(|item| item.export().0.to_owned()));
    names.extend(unit.aliases.into_iter().map(|(name, _, _)| name));
    names.extend(unit.consts.into_iter().map(|item| item.name));
    // An extension is active only in its own file, or where it is imported.
    names.retain(|name| {
        name != "main" && extension::written(name) == name && !unit.reach.internal.contains(name)
    });
    Ok(names)
}

/// The dotted modules each namespace shares, of every linked file. The parser
/// reads such a name as one word, so it has to know them first.
#[derive(Default)]
pub(super) struct DottedModules(Vec<(String, String)>);

impl DottedModules {
    pub(super) fn of(units: &[LinkedUnit]) -> Result<Self, String> {
        let mut found = Self::default();
        let mut files = HashSet::new();
        found.add(units, &mut files)?;
        Ok(found)
    }
    fn add<'a>(
        &mut self,
        units: &'a [LinkedUnit],
        files: &mut HashSet<&'a PathBuf>,
    ) -> Result<(), String> {
        for unit in units {
            if let (Some(path), Some(scope)) = (&unit.source_identity, &unit.scope)
                && files.insert(path)
            {
                let names = crate::module_names::shared_dotted(&lex(&unit.source)?);
                self.0
                    .extend(names.into_iter().map(|name| (scope.clone(), name)));
            }
            self.add(&unit.imports, files)?;
        }
        Ok(())
    }
    pub(super) fn seen_from(&self, scope: Option<&str>) -> impl Iterator<Item = &str> {
        let seen = self.0.iter().filter(move |(own, _)| scope == Some(own));
        seen.map(|(_, name)| name.as_str())
    }
}

impl LinkedUnit {
    /// Whether this is a namespace of another package. Its files are the
    /// imports, and it has no source of its own.
    pub(super) fn package_namespace(&self) -> bool {
        self.source_identity.is_none() && !self.compiler_owned
    }
}

/// What a name of an imported namespace means.
enum Member {
    Function,
    Type,
    Const,
    Module,
}

impl ModuleGraph {
    /// Whether a file has names that a lookup in the file itself does not find:
    /// those of other files that it publishes, and its modules.
    pub(super) fn needs_facade(&self, file: usize) -> bool {
        let unit = &self.units[file];
        !unit.reexports.is_empty() || unit.module.is_some() || !self.modules_of(file).is_empty()
    }
    /// The modules declared in a file, as units.
    fn modules_of(&self, file: usize) -> Vec<usize> {
        let Some((path, _)) = self.paths.iter().find(|(_, unit)| **unit == file) else {
            return Vec::new();
        };
        let modules = self.modules.iter().filter(|((own, _), _)| own == path);
        let mut modules: Vec<_> = modules.map(|(_, unit)| *unit).collect();
        modules.sort_unstable();
        modules
    }
    /// Binds the local name of `import` in `user` to a unit that holds the names
    /// of `files` that `user` may use, or a name it may not use as `internal`.
    /// Of these only the `words` of `user` are kept, so that the program does
    /// not get the files of the others.
    pub(super) fn bind_namespace(
        &mut self,
        user: &mut RawUnit,
        import: &LinkedUnit,
        files: &[usize],
        words: &HashSet<String>,
    ) -> Result<(), String> {
        let alias = &import.local_name;
        let reach = Reach {
            scope: import.importer_scope.clone(),
            package: import.importer_package.clone(),
            ..Reach::default()
        };
        let mut found: Vec<(Member, String, (usize, String), bool)> = Vec::new();
        for file in files {
            let unit = &self.units[*file];
            for (function, name, public) in unit.declared() {
                let kind = match unit.type_keyword(name) {
                    _ if function => Member::Function,
                    Some(("const", _)) => Member::Const,
                    _ => Member::Type,
                };
                let open = unit.reach.admits(name, public, &reach);
                found.push((kind, name.to_owned(), (*file, name.to_owned()), open));
            }
            let own = unit.module.is_some().then_some(*file);
            for module in own.into_iter().chain(self.modules_of(*file)) {
                let declared = &self.units[module];
                let Some((name, public)) = &declared.module else {
                    continue;
                };
                let open = !declared.internal_module && (*public || !import.package_namespace());
                found.push((Member::Module, name.clone(), (module, name.clone()), open));
            }
            for line in &unit.reexports {
                let Some(target) = line.target.clone() else {
                    continue;
                };
                let kind = match line.kind {
                    "fnc" | "extension" => Member::Function,
                    "module" => Member::Module,
                    "const" => Member::Const,
                    _ => Member::Type,
                };
                let open = unit.reach.opens(line.visibility, &reach);
                found.push((kind, line.symbol(), target, open));
            }
        }
        let mut facade = RawUnit {
            facade: true,
            reach,
            ..RawUnit::default()
        };
        let mut modules: HashMap<String, (usize, String)> = HashMap::new();
        found.retain(|(_, name, _, _)| {
            let name = extension::written(name);
            words.contains(name.split('.').next().unwrap_or(name))
        });
        for (kind, name, target, open) in found {
            if !open {
                facade.reach.internal.insert(name);
                continue;
            }
            let names = match kind {
                Member::Function => &mut facade.named.functions,
                Member::Type => &mut facade.named.types,
                Member::Const => &mut facade.named.consts,
                Member::Module => &mut modules,
            };
            let first = names.entry(name.clone()).or_insert_with(|| target.clone());
            if *first != target {
                return Err(error(format!(
                    "E_EXPORT: {alias}.{} has two declarations; import one of them by name",
                    extension::written(&name)
                )));
            }
        }
        // A name that is open in one file needs no message about another.
        let named = &facade.named;
        facade.reach.internal.retain(|name| !named.contains(name));
        let index = self.units.len();
        self.units.push(facade);
        let modules = modules.into_iter();
        let modules = modules.map(|(name, (unit, _))| (format!("{alias}.{name}"), unit));
        for (local, unit) in modules.chain([(alias.clone(), index)]) {
            if user.imports.insert(local, unit).is_some() {
                return Err(error("duplicate module binding"));
            }
        }
        Ok(())
    }
    /// Binds the modules of each namespace in all its files, like an import.
    pub(super) fn share_modules(&mut self) {
        let shared = |unit: &RawUnit| {
            let (name, _) = unit.module.as_ref()?;
            (!unit.internal_module).then(|| (unit.reach.scope.clone(), name.clone()))
        };
        let modules: Vec<_> = self.units.iter().map(shared).collect();
        for (at, user) in self.units.iter_mut().enumerate() {
            for (index, module) in modules.iter().enumerate() {
                if let Some((scope, name)) = module
                    && index != at
                    && scope.is_some()
                    && *scope == user.reach.scope
                    && !user.facade
                    && !user.declares_type(name)
                {
                    user.imports.entry(name.clone()).or_insert(index);
                }
            }
        }
    }
}

impl Checker<'_> {
    /// Whether a member of a declaration in `owner` is open to this function.
    /// Code of the declaring class does not need to ask.
    pub(super) fn opens(&self, public: Visibility, owner: usize) -> bool {
        let units = &self.declarations.units;
        units[owner]
            .reach
            .opens(public, &units[self.signature.unit].reach)
    }
    pub(super) fn opens_function(&self, index: usize) -> bool {
        let function = &self.declarations.functions[index];
        self.opens(function.public, function.unit)
    }
}

impl Declarations {
    /// Call once every class, interface, actor and enum has its number.
    pub(super) fn share_types(&mut self) {
        let Self {
            units,
            lent,
            class_names,
            interface_names,
            actor_names,
            enum_names,
            ..
        } = self;
        for names in [class_names, interface_names, actor_names, enum_names] {
            share(units, lent, names);
        }
    }
    /// Call once every error class has its number.
    pub(super) fn share_errors(&mut self) {
        share(&self.units, &mut self.lent, &mut self.error_names);
    }
    /// Call once every function has its number.
    pub(super) fn share_functions(&mut self) {
        // `None` when two files have such a function with other parameter types.
        // Like in one file, a call cannot choose between those yet.
        let mut found: HashMap<(usize, String, usize), Option<usize>> = HashMap::new();
        for ((owner, name, arity), id) in &self.function_names {
            for user in 0..self.units.len() {
                let key = (user, name.clone(), *arity);
                if sees(&self.units, user, *owner, name) && !self.function_names.contains_key(&key)
                {
                    found
                        .entry(key)
                        .and_modify(|known| *known = None)
                        .or_insert(Some(*id));
                }
            }
        }
        for (user, unit) in self.units.iter().enumerate() {
            for (local, (owner, name)) in &unit.named.functions {
                for ((unit, declared, arity), id) in &self.function_names {
                    let key = (user, local.clone(), *arity);
                    let function = &self.functions[*id];
                    if unit == owner
                        && declared == name
                        && !self.function_names.contains_key(&key)
                        && self.admits((*owner, name, Some(*arity)), user, function.public)
                    {
                        found.insert(key, Some(*id));
                    }
                }
            }
        }
        for (key, id) in found {
            let Some(id) = id else { continue };
            if self.units[key.0].reach.module {
                self.lent.insert((key.0, key.1.clone(), Some(key.2)));
            }
            self.function_names.insert(key, id);
        }
    }
    /// Whether `unit` may use the declaration that `owner.name` finds; `arity`
    /// is for a function. A module does not pass on the names it only sees.
    pub(super) fn admits(
        &self,
        (owner, name, arity): (usize, &str, Option<usize>),
        unit: usize,
        public: Visibility,
    ) -> bool {
        owner == unit
            || !self.lent.contains(&(owner, name.to_owned(), arity))
                && self.units[owner]
                    .reach
                    .admits(name, public, &self.units[unit].reach)
    }
}

/// Gives every file that sees a type of `names` its own entry for it.
fn share(
    units: &[RawUnit],
    lent: &mut HashSet<(usize, String, Option<usize>)>,
    names: &mut HashMap<(usize, String), usize>,
) {
    let declared: Vec<_> = names.iter().map(|(key, id)| (key.clone(), *id)).collect();
    for (user, unit) in units.iter().enumerate() {
        for (local, target) in &unit.named.types {
            if let Some(id) = names.get(target).copied()
                && !unit.declares_type(local)
            {
                names.insert((user, local.clone()), id);
                if unit.reach.module {
                    lent.insert((user, local.clone(), None));
                }
            }
        }
    }
    for ((owner, name), id) in declared {
        for user in 0..units.len() {
            if sees(units, user, owner, &name) && !units[user].declares_type(&name) {
                names.insert((user, name.clone()), id);
                if units[user].reach.module {
                    lent.insert((user, name.clone(), None));
                }
            }
        }
    }
}
