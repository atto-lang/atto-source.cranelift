//! `--index-nominal-facts-v1`: atto-index facts-v1 of one nominal source.
//!
//! Functions, parameters, guards and statement sites, with the keys and
//! positions that coverage objects count (`frontend/nominal_coverage.rs`). The
//! ordinary checker accepts the program first. No code is generated. Every
//! function is partial: what is not exported is listed in its `gaps`.
use crate::{
    functional_pipelines::LinkedUnit,
    index_declarations_v1::logical_unit,
    module_link::{Reads, WholeProgram, absolute_entry, load_for_index},
    nominal_frontend as nominal,
};
use orescranelift::sha256::hex_digest;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    path::{Path, PathBuf},
};

/// As atto-source.rs words it.
const MATCH_GAP: &str = "match arms are guarded by the subject only";

fn quoted(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_control() => write!(out, "\\u{:04x}", c as u32).expect("a string"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
fn list(items: impl Iterator<Item = String>) -> String {
    let items: Vec<_> = items.map(|item| quoted(&item)).collect();
    format!("[{}]", items.join(","))
}
fn guard_key(function: &str, number: Option<usize>) -> String {
    number.map_or_else(|| "null".into(), |n| quoted(&format!("{function}/g{n}")))
}

/// The unit that the facts describe.
struct Header<'a> {
    source: &'a str,
    unit: &'a str,
    revision: Option<&'a str>,
    /// The other files that were read, by their path and their unit.
    files: BTreeMap<PathBuf, String>,
    reads: Reads,
}

pub(crate) fn emit(source: &str, unit: &str) -> Result<String, String> {
    admit(source, unit)?;
    // Facts never accept more than the ordinary compiler does.
    nominal::parse(source, &[])?;
    let (program, inventory) = nominal::parse_covered(source).map_err(unsupported)?;
    let calls = nominal::resolved_calls(&program, &inventory, &[]);
    let (files, reads) = Default::default();
    let header = Header {
        source,
        unit,
        revision: None,
        files,
        reads,
    };
    facts(&header, &inventory, &calls)
}

fn admit(source: &str, unit: &str) -> Result<(), String> {
    if !logical_unit(unit) || source.starts_with('\u{feff}') || source.contains('\0') {
        return Err("invalid source or logical unit identity".into());
    }
    Ok(())
}
fn unsupported(why: String) -> String {
    why.replace("E_COVERAGE_UNSUPPORTED", "E_INDEX_UNSUPPORTED")
}

/// A source that the ordinary compiler accepts, as it reads it.
struct Accepted {
    body: String,
    imports: Vec<LinkedUnit>,
    /// It has no `main`, so it is only for others to import.
    library: bool,
}

/// Loads the files that `source` imports and checks the program. As for every
/// other command, the files of a namespace come in only when it needs them.
fn accept(path: &Path, source: &str, reads: &mut Reads) -> Result<Accepted, String> {
    let checked = |program: WholeProgram| {
        let (body, imports) = (program.body, program.units);
        let library = match nominal::parse(&body, &imports) {
            Ok(_) => false,
            Err(_) => nominal::check(&body, &imports).map(|()| true)?,
        };
        Ok(Accepted {
            body,
            imports,
            library,
        })
    };
    let why = match checked(load_for_index(path, source, false, reads)?) {
        Ok(accepted) => return Ok(accepted),
        Err(why) => why,
    };
    let mut others = Reads::new();
    match load_for_index(path, source, true, &mut others) {
        Ok(program) if !program.siblings.is_empty() => {
            reads.append(&mut others);
            checked(program)
        }
        _ => Err(why),
    }
}

/// The units of the files that were read. `unit` says where the tree starts
/// that units are named in; a file outside of it has no name.
fn units_of(path: &Path, unit: &str, reads: &Reads) -> Result<BTreeMap<PathBuf, String>, String> {
    let entry = absolute_entry(path)?;
    let mut files = BTreeMap::new();
    for file in reads.keys().filter(|file| **file != entry) {
        let root = entry.ends_with(unit).then(|| {
            let parts = Path::new(unit).components().count();
            entry.ancestors().nth(parts)
        });
        let name = root.flatten().and_then(|root| file.strip_prefix(root).ok());
        let name = name
            .and_then(Path::to_str)
            .filter(|name| logical_unit(name));
        let Some(name) = name else {
            return Err(format!(
                "E_INDEX_DEPENDENCY_UNVERIFIED: {} has no unit name beside {unit}",
                file.display()
            ));
        };
        files.insert(file.clone(), name.to_owned());
    }
    Ok(files)
}

/// What `--check SOURCE --index FILE` writes: the facts, or for a source that
/// has none the unit as rejected, and why. Only a wrong `unit` is an error.
pub(crate) fn check(
    path: &Path,
    source: &str,
    unit: &str,
    revision: Option<&str>,
) -> Result<(String, Option<String>), String> {
    if !logical_unit(unit) {
        return Err("invalid logical unit identity".into());
    }
    let mut reads = Reads::new();
    let accepted = admit(source, unit).and_then(|()| accept(path, source, &mut reads));
    let mut header = Header {
        source,
        unit,
        revision,
        files: BTreeMap::new(),
        reads,
    };
    let named = units_of(path, unit, &header.reads).map(|files| header.files = files);
    let found = named.and(accepted).and_then(|accepted| {
        let Accepted { body, imports, .. } = &accepted;
        let (program, inventory) =
            nominal::parse_linked(body, source, imports, accepted.library).map_err(unsupported)?;
        let calls = nominal::resolved_calls(&program, &inventory, imports);
        facts(&header, &inventory, &calls)
    });
    let why = match found {
        Ok(facts) => return Ok((facts, None)),
        Err(why) => why,
    };
    // `E_NOMINAL_SOURCE: E_STATE: text` is E_STATE.
    let (mut code, mut message) = ("E_INDEX_SOURCE", why.as_str());
    while let Some((first, rest)) = message.split_once(": ") {
        if !first.starts_with("E_") || first.contains(' ') {
            break;
        }
        (code, message) = (first, rest);
    }
    let diagnostic = format!(
        r#"{{"code":{},"message":{}}}"#,
        quoted(code),
        quoted(message)
    );
    let facts = unit_record(&header, "rejected", &diagnostic);
    Ok((facts + "\n", Some(why)))
}

fn unit_record(header: &Header<'_>, outcome: &str, diagnostic: &str) -> String {
    let files = header.files.iter().map(|(path, unit)| {
        let hash = header.reads[path].as_deref();
        let hash = hash.map_or_else(|| "null".into(), quoted);
        (
            unit,
            format!(r#"{{"unit":{},"sha256":{hash}}}"#, quoted(unit)),
        )
    });
    let files: BTreeMap<_, _> = files.collect();
    let files: Vec<_> = files.into_values().collect();
    let dependencies = match files.is_empty() {
        true => String::new(),
        false => format!(r#","dependencies":[{}]"#, files.join(",")),
    };
    format!(
        r#"{{"kind":"unit","schema":"atto-index-facts-v1","unit":{},"source_sha256":"{}","compiler":"atto-source.cranelift","compiler_version":"cranelift-nominal-sites-v3","compiler_git_sha":{},"outcome":"{outcome}","diagnostic":{diagnostic},"precision":"start-pos","lines":{}{dependencies}}}"#,
        quoted(header.unit),
        hex_digest(header.source.as_bytes()),
        header.revision.map_or_else(|| "null".into(), quoted),
        header.source.lines().count(),
    )
}

/// What the source says about the names in one function.
#[derive(Default)]
struct Lists<'a> {
    locals: Vec<usize>,
    uses: Vec<&'a nominal::Use>,
    flows: Vec<&'a nominal::Flow>,
    missing: BTreeSet<&'static str>,
}

/// The key of a function, after the unit of the file that declares it.
/// What an argument says about one of its sources.
#[derive(Clone, Copy)]
enum Passed {
    /// The argument is the name of it.
    Name,
    /// The argument is a call that returns it.
    Result,
    /// The argument is computed from it.
    Part,
}

fn callee(header: &Header<'_>, (file, key): &(Option<PathBuf>, String)) -> String {
    match file {
        Some(file) => format!("{}::{key}", header.files[file]),
        None => key.clone(),
    }
}

/// The position of a parameter of a function of this source.
fn parameter(
    inventory: &nominal::Inventory,
    (file, key): &(Option<PathBuf>, String),
    name: &str,
) -> Option<usize> {
    let mut functions = inventory.signatures.iter();
    let function = functions.find(|one| file.is_none() && one.function == *key)?;
    (function.params.iter()).position(|(known, _)| known == name)
}

fn facts(
    header: &Header<'_>,
    inventory: &nominal::Inventory,
    reached: &[Option<nominal::CallTarget>],
) -> Result<String, String> {
    let mut sites: BTreeMap<&str, Vec<&nominal::CoverSite>> = BTreeMap::new();
    for site in &inventory.sites[..inventory.own] {
        sites.entry(&site.function).or_default().push(site);
    }
    let mut guards: BTreeMap<&str, Vec<&nominal::CoverGuard>> = BTreeMap::new();
    for guard in &inventory.guards {
        guards.entry(&guard.function).or_default().push(guard);
    }
    let names = &inventory.names;
    let mut lists: BTreeMap<&str, Lists> = BTreeMap::new();
    for (at, local) in names.locals.iter().enumerate() {
        lists.entry(&local.function).or_default().locals.push(at);
    }
    for one in &names.uses {
        lists.entry(&one.function).or_default().uses.push(one);
    }
    for flow in &names.flows {
        lists.entry(&flow.function).or_default().flows.push(flow);
    }
    for (function, what) in &names.missing {
        lists.entry(function).or_default().missing.insert(what);
    }
    // A local without a type has no record, so nothing may name it.
    let local_key = |at: usize| {
        let local = &names.locals[at];
        local.ty.as_ref()?;
        Some(format!(
            "{}#{}@{}",
            local.function, local.name, local.ordinal
        ))
    };
    let read_keys = |tokens| -> Vec<String> {
        let reads = names.reads(tokens).into_iter();
        reads.filter_map(local_key).collect()
    };
    let place_key = |place: &nominal::Place, function: &str| match place {
        nominal::Place::Local(local) => local_key(*local),
        nominal::Place::Result => Some(format!("{function}#return")),
        field => names.field(field).map(|field| format!("field:{field}")),
    };
    // What each call reaches, by the tokens it is written in.
    let mut whole: BTreeMap<nominal::Range, Vec<String>> = BTreeMap::new();
    let mut calls: BTreeMap<&str, Vec<_>> = BTreeMap::new();
    for (call, reached) in inventory.calls.iter().zip(reached) {
        // A file of the shared library comes with the compiler. It is no unit
        // of the project, so a call into it stays a gap.
        let named =
            |file: &Option<PathBuf>| file.as_ref().is_none_or(|f| header.files.contains_key(f));
        let reached = reached
            .as_ref()
            .filter(|targets| targets.reached.iter().all(|(file, _)| named(file)));
        if let Some(targets) = reached.filter(|targets| targets.kind == "call") {
            let keys = targets.reached.iter();
            whole.insert(call.tokens, keys.map(|key| callee(header, key)).collect());
        }
        calls
            .entry(&call.function)
            .or_default()
            .push((call, reached));
    }
    // The results that a larger value is computed from.
    let results = |value: nominal::Range| -> Vec<String> {
        let inside = whole.range((value.0, 0)..(value.1, 0));
        let inside = inside.filter(|(call, _)| **call != value && names.counts(value, **call));
        let mut found: Vec<_> = inside
            .flat_map(|(_, targets)| targets.iter().map(|target| format!("{target}#return")))
            .collect();
        found.sort_unstable();
        found.dedup();
        found
    };
    // The fields and results that a value is computed from.
    let parts = |value: nominal::Range| {
        let fields = names.own_fields(value).into_iter();
        let fields = fields.map(|field| format!("field:{field}"));
        fields.chain(results(value)).collect::<Vec<_>>()
    };
    let mut out = String::new();
    macro_rules! record {
        ($($part:tt)*) => {{
            out.push_str(&format!($($part)*));
            out.push('\n');
        }};
    }
    record!("{}", unit_record(header, "accepted", "null"));
    let mut known = BTreeSet::new();
    for signature in &inventory.signatures {
        let id = signature.function.as_str();
        if !known.insert(id) {
            return Err("E_INDEX_UNSUPPORTED: two functions share a name and arity".into());
        }
        let guards = guards.get(id).map_or(&[][..], Vec::as_slice);
        // The entry comes first. Arms are described by the guards.
        let Some((entry, sites)) = sites.get(id).and_then(|sites| sites.split_first()) else {
            return Err(format!(
                "E_INDEX_INVENTORY: {id} has no entry (compiler bug)"
            ));
        };
        let statements: Vec<_> = sites.iter().filter(|site| site.kind != "branch").collect();
        let calls = calls.get(id).map_or(&[][..], Vec::as_slice);
        let none = Lists::default();
        let lists = lists.get(id).unwrap_or(&none);
        let mut gaps: Vec<&str> = lists.missing.iter().copied().collect();
        if inventory.declarations {
            gaps.push("locals-and-references-not-exported");
            gaps.push("statements-and-guards-not-exported");
        }
        let named = |call: &nominal::CoverCall, targets: &nominal::CallTarget| {
            let labels = call.args.iter().filter_map(|(_, label)| label.as_deref());
            let mut labels = labels.filter(|_| targets.kind != "spawn");
            let reached = &targets.reached;
            labels
                .any(|label| (reached.iter()).any(|one| parameter(inventory, one, label).is_none()))
        };
        if calls
            .iter()
            .any(|(call, reached)| reached.is_some_and(|targets| named(call, targets)))
        {
            gaps.push("named-arguments-of-other-files-not-exported");
        }
        if calls.iter().any(|(_, reached)| reached.is_none()) {
            gaps.push("builtin-or-unresolved-calls-not-exported");
        }
        if inventory.declarations
            && calls
                .iter()
                .any(|(call, reached)| reached.is_some() && call.arity > 0)
        {
            gaps.push("call-argument-reads-not-exported");
        }
        if guards.iter().any(|guard| guard.form == "match") {
            gaps.push(MATCH_GAP);
        }
        let (line, column) = (entry.line, entry.column);
        record!(
            r#"{{"kind":"function","id":{},"qname":{},"arity":{},"owner":{},"ret":{},"suspends":{},"line":{line},"col":{column},"end_line":{},"coverage":"{}","gaps":{},"rejected":null}}"#,
            quoted(id),
            quoted(id.rsplit_once('/').map_or(id, |(name, _)| name)),
            signature.params.len(),
            signature.owner.as_ref().map_or_else(
                || quoted("top"),
                |(kind, name)| quoted(&format!("{kind}:{name}"))
            ),
            quoted(&signature.result),
            signature.suspends,
            if inventory.declarations {
                signature.end.max(line)
            } else {
                statements
                    .iter()
                    .map(|site| site.line)
                    .fold(line, usize::max)
            },
            if gaps.is_empty() { "full" } else { "partial" },
            list(gaps.into_iter().map(String::from)),
        );
        let receiver = signature.receiver.as_ref().zip(signature.owner.as_ref());
        let receiver =
            receiver.map(|(name, (_, ty))| (name, ty.as_str(), "self", "null".to_owned()));
        let params = signature.params.iter().enumerate();
        // The mail of an actor's `receive` is reported as its payload.
        let params = params.map(|(i, (name, ty))| {
            let payload = ty.strip_prefix("ActorMail<");
            match payload.and_then(|ty| ty.strip_suffix('>')) {
                Some(payload) if signature.receives() => (name, payload, "mail", i.to_string()),
                _ => (name, ty.as_str(), "param", i.to_string()),
            }
        });
        // `mutable` is about assigning the name again, which no formal allows.
        for (name, ty, role, index) in receiver.into_iter().chain(params) {
            record!(
                r#"{{"kind":"binding","id":{},"fn":{},"name":{},"type":{},"mutable":false,"role":"{role}","param_index":{index},"line":{line},"col":{column}}}"#,
                quoted(&format!("{id}#{name}@0")),
                quoted(id),
                quoted(name),
                quoted(ty),
            );
        }
        for &at in &lists.locals {
            let local = &names.locals[at];
            if local.declared {
                continue;
            }
            if let (Some(key), Some(ty)) = (local_key(at), &local.ty) {
                record!(
                    r#"{{"kind":"binding","id":{},"fn":{},"name":{},"type":{},"mutable":{},"role":"local","param_index":null,"line":{},"col":{}}}"#,
                    quoted(&key),
                    quoted(id),
                    quoted(&local.name),
                    quoted(ty),
                    local.mutable,
                    local.line,
                    local.column,
                );
            }
        }
        for guard in guards {
            record!(
                r#"{{"kind":"guard","id":{},"fn":{},"parent":{},"form":"{}","arm":{},"line":{},"col":{},"text":{},"reads":{},"negates":{}}}"#,
                guard_key(id, Some(guard.number)),
                quoted(id),
                guard_key(id, guard.parent),
                guard.form,
                guard.arm,
                guard.line,
                guard.column,
                quoted(&guard.text),
                list(read_keys(guard.tokens).into_iter()),
                list(guard.negates.iter().map(|n| format!("{id}/g{n}"))),
            );
        }
        for one in &lists.uses {
            let Some(key) = place_key(&one.place, id) else {
                continue;
            };
            let kind = match one.place {
                nominal::Place::Local(_) => ["ref", "binding"],
                _ => ["field_ref", "field"],
            };
            record!(
                r#"{{"kind":"{}","{}":{},"fn":{},"access":"{}","line":{},"col":{},"guard":{}}}"#,
                kind[0],
                kind[1],
                quoted(&key),
                quoted(id),
                if one.write { "write" } else { "read" },
                one.line,
                one.column,
                guard_key(id, one.guard),
            );
        }
        for flow in &lists.flows {
            let Some(to) = place_key(&flow.to, id) else {
                continue;
            };
            let sources: Vec<(String, &str)> = match whole.get(&flow.from) {
                Some(targets) => {
                    let results = targets.iter().map(|target| format!("{target}#return"));
                    results.map(|from| (from, "RETURNED_FROM")).collect()
                }
                None => {
                    let relation = names.relation(flow);
                    let locals = read_keys(flow.from).into_iter();
                    let parts = parts(flow.from).into_iter();
                    let parts = parts.map(|from| (from, "DERIVED_FROM"));
                    locals.map(|from| (from, relation)).chain(parts).collect()
                }
            };
            for (from, relation) in sources {
                record!(
                    r#"{{"kind":"flow","fn":{},"dst":{},"src":{},"rel":"{relation}","line":{},"col":{},"guard":{}}}"#,
                    quoted(id),
                    quoted(&to),
                    quoted(&from),
                    flow.line,
                    flow.column,
                    guard_key(id, flow.guard),
                );
            }
        }
        for (call, targets) in calls {
            let Some(targets) = targets else {
                continue;
            };
            let arguments = call.args.iter().map(|(tokens, label)| {
                let direct = names.only(*tokens).and_then(local_key).is_some();
                let reads = read_keys(*tokens);
                let how = if direct { Passed::Name } else { Passed::Part };
                let mut sources: Vec<_> = reads.iter().map(|from| (from.clone(), how)).collect();
                match whole.get(tokens) {
                    Some(targets) => sources.extend(
                        (targets.iter()).map(|one| (format!("{one}#return"), Passed::Result)),
                    ),
                    None => {
                        sources.extend(parts(*tokens).into_iter().map(|one| (one, Passed::Part)))
                    }
                }
                (sources, reads, direct, label.as_deref())
            });
            let arguments: Vec<_> = arguments.collect();
            let args = arguments.iter().map(|(_, reads, direct, _)| {
                let reads = list(reads.iter().cloned());
                format!(r#"{{"reads":{reads},"direct":{direct}}}"#)
            });
            let args = args.collect::<Vec<_>>().join(",");
            for reached in &targets.reached {
                let target = callee(header, reached);
                let actor = if targets.kind == "spawn" {
                    "actor:"
                } else {
                    ""
                };
                let passed = match targets.kind {
                    "call" => ["PASSED_DERIVED", "PASSED_AS"],
                    "send" => ["SENT_AS"; 2],
                    _ => [""; 2],
                };
                for (position, (sources, _, _, label)) in arguments.iter().enumerate() {
                    let position = match label {
                        Some(label) => parameter(inventory, reached, label),
                        None => Some(position),
                    };
                    let Some(position) = position.filter(|_| targets.kind != "spawn") else {
                        continue;
                    };
                    for (from, how) in sources {
                        let relation = match how {
                            Passed::Result if targets.kind == "call" => "RETURNED_FROM",
                            Passed::Name => passed[1],
                            _ => passed[0],
                        };
                        record!(
                            r#"{{"kind":"flow","fn":{},"dst":{},"src":{},"rel":"{}","line":{},"col":{},"guard":{}}}"#,
                            quoted(id),
                            quoted(&format!("{target}#param{position}")),
                            quoted(from),
                            relation,
                            call.line,
                            call.column,
                            guard_key(id, call.guard),
                        );
                    }
                }
                record!(
                    r#"{{"kind":"call","fn":{},"callee":{},"call_kind":"{}","certainty":"{}","line":{},"col":{},"guard":{},"args":[{args}]}}"#,
                    quoted(id),
                    quoted(&match target.rsplit_once("::") {
                        Some((file, target)) => format!("{file}::{actor}{target}"),
                        None => format!("{actor}{target}"),
                    }),
                    targets.kind,
                    if targets.reached.len() == 1 {
                        "EXACT"
                    } else {
                        "MAY"
                    },
                    call.line,
                    call.column,
                    guard_key(id, call.guard),
                );
            }
        }
        for site in statements {
            record!(
                r#"{{"kind":"site","id":{},"fn":{},"line":{},"col":{},"guard":{}}}"#,
                quoted(&site.key),
                quoted(id),
                site.line,
                site.column,
                guard_key(id, site.guard),
            );
        }
    }
    Ok(out)
}
