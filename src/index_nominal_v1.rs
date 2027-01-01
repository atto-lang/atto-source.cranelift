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
        r#"{{"kind":"unit","schema":"atto-index-facts-v1","unit":{},"source_sha256":"{}","compiler":"atto-source.cranelift","compiler_version":"cranelift-nominal-sites-v2","compiler_git_sha":{},"outcome":"{outcome}","diagnostic":{diagnostic},"precision":"start-pos","lines":{}{dependencies}}}"#,
        quoted(header.unit),
        hex_digest(header.source.as_bytes()),
        header.revision.map_or_else(|| "null".into(), quoted),
        header.source.lines().count(),
    )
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
    let mut calls: BTreeMap<&str, Vec<_>> = BTreeMap::new();
    for (call, reached) in inventory.calls.iter().zip(reached) {
        // A file of the shared library comes with the compiler. It is no unit
        // of the project, so a call into it stays a gap.
        let named =
            |file: &Option<PathBuf>| file.as_ref().is_none_or(|f| header.files.contains_key(f));
        let reached = reached
            .as_ref()
            .filter(|targets| targets.reached.iter().all(|(file, _)| named(file)));
        calls
            .entry(&call.function)
            .or_default()
            .push((call, reached));
    }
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
        let mut gaps = vec!["locals-and-references-not-exported"];
        if inventory.declarations {
            gaps.push("statements-and-guards-not-exported");
        }
        if calls.iter().any(|(_, reached)| reached.is_none()) {
            gaps.push("builtin-or-unresolved-calls-not-exported");
        }
        if calls
            .iter()
            .any(|(call, reached)| reached.is_some() && call.arity > 0)
        {
            gaps.push("call-argument-reads-not-exported");
        }
        if !guards.is_empty() {
            gaps.push("guard-reads-not-exported");
        }
        if guards.iter().any(|guard| guard.form == "match") {
            gaps.push(MATCH_GAP);
        }
        let (line, column) = (entry.line, entry.column);
        record!(
            r#"{{"kind":"function","id":{},"qname":{},"arity":{},"owner":{},"ret":{},"suspends":{},"line":{line},"col":{column},"end_line":{},"coverage":"partial","gaps":{},"rejected":null}}"#,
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
                statements.last().map_or(line, |site| site.line)
            },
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
        for guard in guards {
            record!(
                r#"{{"kind":"guard","id":{},"fn":{},"parent":{},"form":"{}","arm":{},"line":{},"col":{},"text":{},"reads":[],"negates":{}}}"#,
                guard_key(id, Some(guard.number)),
                quoted(id),
                guard_key(id, guard.parent),
                guard.form,
                guard.arm,
                guard.line,
                guard.column,
                quoted(&guard.text),
                list(guard.negates.iter().map(|n| format!("{id}/g{n}"))),
            );
        }
        for (call, targets) in calls {
            let Some(targets) = targets else {
                continue;
            };
            let args = vec![r#"{"reads":[],"direct":false}"#; call.arity].join(",");
            for (file, target) in &targets.reached {
                let file = file
                    .as_ref()
                    .map(|file| format!("{}::", header.files[file]));
                let file = file.unwrap_or_default();
                let actor = if targets.kind == "spawn" {
                    "actor:"
                } else {
                    ""
                };
                record!(
                    r#"{{"kind":"call","fn":{},"callee":{},"call_kind":"{}","certainty":"{}","line":{},"col":{},"guard":{},"args":[{args}]}}"#,
                    quoted(id),
                    quoted(&format!("{file}{actor}{target}")),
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
