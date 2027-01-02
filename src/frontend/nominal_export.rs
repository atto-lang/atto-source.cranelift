//! `export pub name;` and `export pub[pkg] class Name;` at the top level of a
//! file (atto-spec declarative-exports). The line may stand before or after
//! the declaration and gives it the visibility that a keyword would.
use super::*;

pub(super) struct Export {
    visibility: Visibility,
    kind: Option<&'static str>,
    name: String,
}

/// A name published from another file, like `export pub fnc f as g from "./x.atto";`
/// (atto-spec default-namespace-and-reexports-v1). The file itself cannot use it.
#[derive(Clone)]
pub(super) struct Reexport {
    pub(super) visibility: Visibility,
    pub(super) kind: &'static str,
    /// The name in the other file, and the published one.
    name: String,
    pub(super) published: String,
    /// The unit that declares it and its name there, once that file is read.
    pub(super) target: Option<(usize, String)>,
}

const KINDS: [&str; 10] = [
    "class",
    "struct",
    "interface",
    "actor",
    "enum",
    "type",
    "fnc",
    "module",
    "const",
    "extension",
];

/// Names of these groups do not meet: a type, a function, a module and an
/// extension may share one.
fn group(kind: &str) -> &str {
    match kind {
        "fnc" | "module" | "extension" => kind,
        _ => "type",
    }
}

impl Reexport {
    /// The published name as a lookup table spells it.
    pub(super) fn symbol(&self) -> String {
        match self.kind {
            "extension" => extension::symbol(&self.published),
            _ => self.published.clone(),
        }
    }
}

impl Parser {
    /// The rest of a line after `export`.
    pub(super) fn export(
        &mut self,
        exports: &mut Vec<Export>,
        reexports: &mut Vec<Reexport>,
    ) -> Result<(), String> {
        let visibility = self.visibility()?;
        if visibility == Visibility::Private {
            return Err(error(
                "E_EXPORT: write `export pub name;` or `export pub[pkg] name;`",
            ));
        }
        let kind = KINDS.into_iter().find(|kind| self.eat(kind));
        let name = self.path()?.join(".");
        if !matches!(self.peek(), "from" | "as" | ",") {
            self.need(";")?;
            exports.push(Export {
                visibility,
                kind,
                name,
            });
            return Ok(());
        }
        let kind = kind.ok_or_else(|| {
            error(format!(
                "E_EXPORT: write the kind, like `export pub fnc {name} from ...`"
            ))
        })?;
        let mut name = name;
        loop {
            let published = if self.eat("as") {
                self.name()?
            } else {
                name.clone()
            };
            reexports.push(Reexport {
                visibility,
                kind,
                name,
                published,
                target: None,
            });
            if !self.eat(",") {
                break;
            }
            name = self.path()?.join(".");
        }
        self.need("from")?;
        if !self.peek().starts_with(['"', '\'']) {
            return Err(error(
                "E_EXPORT: only a file of the same package can be re-exported",
            ));
        }
        self.at += 1;
        self.need(";")
    }
}

impl RawUnit {
    /// What the file publishes under `name`: its visibility, and the unit that
    /// declares it with the name there. `own` is the number of this unit.
    fn published(&self, own: usize, kind: &str, name: &str) -> Option<(Visibility, usize, String)> {
        let symbol = match kind {
            "extension" => extension::symbol(name),
            _ => name.to_owned(),
        };
        let declared = match kind {
            "fnc" | "extension" => {
                // An overload set is published as a whole.
                let functions = self.functions.iter().filter(|f| f.name == symbol);
                functions.map(|function| function.public).min()
            }
            "module" => {
                self.module
                    .as_ref()
                    .filter(|(own, _)| own == name)
                    .map(|(_, public)| match (public, self.internal_module) {
                        (true, _) => Visibility::Public,
                        (false, false) => Visibility::Package,
                        (false, true) => Visibility::Private,
                    })
            }
            _ => self
                .type_keyword(name)
                .filter(|(keyword, _)| *keyword == kind)
                .map(|(_, public)| public),
        };
        if let Some(visibility) = declared {
            return Some((visibility, own, symbol));
        }
        let found = self.reexported(name, |other| other == kind)?;
        let (unit, name) = found.target.clone()?;
        Some((found.visibility, unit, name))
    }
    /// Why `alias.name` finds no function of this file.
    pub(super) fn no_member(&self, alias: &str, name: &str) -> String {
        let extension = extension::symbol(name);
        if self.reach.internal.contains(name) || self.reach.internal.contains(&extension) {
            return error(format!(
                "E_PRIVATE: private imported function {alias}.{name}"
            ));
        }
        if self.facade && !self.named.functions.contains_key(name) {
            return error(format!("E_IMPORT: {alias} has no fnc {name}"));
        }
        error("unknown imported member or arity")
    }
    /// The modules published from other files, by their published name.
    pub(super) fn module_lines(&self) -> impl Iterator<Item = &Reexport> {
        self.reexports.iter().filter(|line| line.kind == "module")
    }
    fn reexported(&self, name: &str, kind: impl Fn(&str) -> bool) -> Option<&Reexport> {
        let mut lines = self.reexports.iter();
        lines.find(|line| line.published == name && kind(line.kind))
    }
    /// The declaration of this kind that an import of `name` by `user` reaches
    /// through a re-export.
    pub(super) fn reexport_for(
        &self,
        name: &str,
        kind: &str,
        user: &Reach,
    ) -> Result<Option<&Reexport>, String> {
        let Some(line) = self.reexported(name, |other| group(other) == group(kind)) else {
            return Ok(None);
        };
        if !self.reach.opens(line.visibility, user) {
            return Err(error(format!("private {} {name}", line.kind)));
        }
        Ok(Some(line))
    }
    /// Whether `import` names a module that this file publishes from another.
    pub(super) fn forwards_module(&self, import: &LinkedUnit) -> bool {
        import.kind == LinkedImportKind::Module
            && !import.local_name.starts_with('$')
            && self
                .reexported(&import.exported_name, |kind| kind == "module")
                .is_some()
    }
    pub(super) fn forwarded_module(&self, import: &LinkedUnit) -> Result<Option<usize>, String> {
        if !self.forwards_module(import) {
            return Ok(None);
        }
        let line = self.reexported(&import.exported_name, |kind| kind == "module");
        let Some(line) = line else { return Ok(None) };
        if let Some(expected) = &import.expected_namespace {
            if line.visibility != Visibility::Public {
                return Err(error("module is missing or private"));
            }
            ModuleGraph::check_namespace(self, expected)?;
        }
        Ok(line.target.as_ref().map(|(unit, _)| *unit))
    }
    /// Binds the re-export number `line` to what `other`, the unit `index`,
    /// publishes.
    pub(super) fn bind_reexport(
        &mut self,
        line: usize,
        other: &RawUnit,
        index: usize,
    ) -> Result<(), String> {
        let at = line;
        let line = self
            .reexports
            .get(at)
            .ok_or_else(|| error("invalid re-export"))?;
        let Reexport {
            kind,
            name,
            published,
            ..
        } = line;
        let Some((visibility, unit, declared)) = other.published(index, kind, name) else {
            let other = other.type_keyword(name).map(|(keyword, _)| keyword);
            return Err(error(match other {
                Some(actual) => format!(
                    "E_EXPORT: {name} is not a {kind}; write `export pub {actual} {name} from ...`"
                ),
                None => format!("E_EXPORT: the other file has no {kind} {name}"),
            }));
        };
        if visibility < line.visibility {
            return Err(error(format!(
                "E_VISIBILITY: the re-export would make {name} more visible than its declaration does"
            )));
        }
        let declares = match *kind {
            "fnc" | "extension" => {
                let symbol = line.symbol();
                self.functions.iter().any(|f| f.name == symbol)
            }
            "module" => self
                .file_modules
                .iter()
                .any(|unit| unit.is_module(published)),
            _ => self.type_keyword(published).is_some(),
        };
        if declares {
            return Err(error(format!(
                "E_EXPORT: the file declares {published} itself"
            )));
        }
        self.reexports[at].target = Some((unit, declared));
        Ok(())
    }
    /// Call once the imports are bound: every re-export has its target, and one
    /// name has one meaning.
    pub(super) fn check_reexports(&self) -> Result<(), String> {
        let mut seen = HashMap::new();
        for line in &self.reexports {
            let Some(target) = &line.target else {
                return Err(error("E_EXPORT: a re-export needs the file it names"));
            };
            let meaning = (target, line.visibility);
            let first = *seen
                .entry((group(line.kind), &line.published))
                .or_insert(meaning);
            if first != meaning {
                return Err(error(format!(
                    "E_EXPORT: {} is published twice with different meanings",
                    line.published
                )));
            }
        }
        Ok(())
    }
    /// Gives the exported declarations of the file their visibility.
    pub(super) fn apply(&mut self, exports: &[Export]) -> Result<(), String> {
        let mut applied: HashMap<(&str, &str), Visibility> = HashMap::new();
        for export in exports {
            let name = export.name.as_str();
            let mut kinds = Vec::new();
            kinds.extend(self.type_keyword(name).map(|(kind, _)| kind));
            if self.functions.iter().any(|function| function.name == name) {
                kinds.push("fnc");
            }
            let extension = extension::symbol(name);
            if self
                .functions
                .iter()
                .any(|function| function.name == extension)
            {
                kinds.push("extension");
            }
            if self
                .file_modules
                .iter()
                .any(|module| module.is_module(name))
            {
                kinds.push("module");
            }
            let kind = match (export.kind, kinds.as_slice()) {
                (_, []) => {
                    return Err(error(format!("E_EXPORT: the file declares no {name}")));
                }
                (None, [kind]) => *kind,
                (None, _) => {
                    return Err(error(format!(
                        "E_EXPORT: the file declares several things named {name}; write `export pub {} {name};`",
                        kinds[0]
                    )));
                }
                (Some(kind), found) if found.contains(&kind) => kind,
                (Some(kind), found) => {
                    return Err(error(format!(
                        "E_EXPORT: {name} is not a {kind}; write `export pub {} {name};`",
                        found[0]
                    )));
                }
            };
            if self.reach.internal.contains(name)
                || kind == "extension" && self.reach.internal.contains(&extension)
                || self.internal_modules().any(|module| module == name)
            {
                return Err(error(format!(
                    "E_VISIBILITY: {name} is `internal`, so it cannot be exported"
                )));
            }
            let conflict = || {
                error(format!(
                    "E_EXPORT: {name} is given two different visibilities"
                ))
            };
            if *applied.entry((kind, name)).or_insert(export.visibility) != export.visibility {
                return Err(conflict());
            }
            for public in self.visibilities(kind, name) {
                if *public != Visibility::Private && *public != export.visibility {
                    return Err(conflict());
                }
                *public = export.visibility;
            }
            for module in &mut self.file_modules {
                if kind == "module"
                    && let Some((own, public)) = &mut module.module
                    && own == name
                {
                    if *public && export.visibility != Visibility::Public {
                        return Err(conflict());
                    }
                    *public = export.visibility == Visibility::Public;
                }
            }
        }
        Ok(())
    }
    fn internal_modules(&self) -> impl Iterator<Item = &str> {
        let modules = self.file_modules.iter().filter(|unit| unit.internal_module);
        modules.filter_map(|unit| unit.module.as_ref().map(|(name, _)| name.as_str()))
    }
    /// Where the visibility of `name` is kept. A function has one for each
    /// number of parameters.
    fn visibilities(&mut self, kind: &str, name: &str) -> Vec<&mut Visibility> {
        if matches!(kind, "fnc" | "extension") {
            let name = match kind {
                "extension" => extension::symbol(name),
                _ => name.to_owned(),
            };
            let functions = self.functions.iter_mut();
            return functions
                .filter(|function| function.name == name)
                .map(|function| &mut function.public)
                .collect();
        }
        if kind == "module" {
            return Vec::new();
        }
        let classes = self.classes.iter_mut().filter(|item| item.name == name);
        let classes = classes.map(|item| &mut item.public);
        let interfaces = self.interfaces.iter_mut().filter(|item| item.name == name);
        let interfaces = interfaces.map(|item| &mut item.public);
        let actors = self.actors.iter_mut().filter(|item| item.name == name);
        let actors = actors.map(|item| &mut item.public);
        let enums = self.enums.iter_mut().filter(|item| item.name == name);
        let enums = enums.map(|item| &mut item.public);
        let errors = self.errors.iter_mut().filter(|item| item.name() == name);
        let errors = errors.map(errors::RawError::public_mut);
        let aliases = self.aliases.iter_mut().filter(|item| item.0 == name);
        let aliases = aliases.map(|item| &mut item.2);
        let consts = self.consts.iter_mut().filter(|item| item.name == name);
        let consts = consts.map(|item| &mut item.public);
        classes
            .chain(interfaces)
            .chain(actors)
            .chain(enums)
            .chain(errors)
            .chain(aliases)
            .chain(consts)
            .collect()
    }
}

impl ModuleGraph {
    /// Empties the files that only an unused re-export names. They are read and
    /// their names checked, but a program does not grow with what a library
    /// publishes. A file that the program needs for its namespace is loaded for
    /// that, when the program does not compile without it.
    pub(super) fn leave_out_unused(&mut self, root: usize) {
        if self.units.iter().all(|unit| unit.reexports.is_empty()) {
            return;
        }
        let mut file_of = HashMap::new();
        for ((path, _), module) in &self.modules {
            file_of.extend(self.paths.get(path).map(|file| (*module, *file)));
        }
        let mut used = HashSet::new();
        let mut pending = vec![root];
        while let Some(at) = pending.pop() {
            if !used.insert(at) {
                continue;
            }
            let unit = &self.units[at];
            pending.extend(unit.imports.values());
            pending.extend(&unit.named.files);
            let extensions = unit.named.extensions.iter().map(|(_, target)| target);
            let named = unit
                .named
                .types
                .values()
                .chain(unit.named.functions.values())
                .chain(unit.named.consts.values())
                .chain(extensions);
            pending.extend(named.map(|(unit, _)| *unit));
            // A module sees the other declarations of its file.
            pending.extend(file_of.get(&at));
        }
        for (at, unit) in self.units.iter_mut().enumerate() {
            if !used.contains(&at) {
                *unit = RawUnit {
                    reach: unit.reach.clone(),
                    ..RawUnit::default()
                };
            }
        }
    }
}
