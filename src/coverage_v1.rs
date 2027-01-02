//! `emit-coverage-object-v1` (closed scalar) and `emit-coverage-nominal-object-v1`
//! (classes, matches, loops): the ordinary AOT object with one counter per
//! atto.tool-hooks.v1 site, and the atto-coverage v1 map naming them.
use crate::functional_pipelines::{
    CoverSite, Fn, Raw, contains_tuple_for_aot, parse_cli_linked_native, parse_coverage_native,
};
use crate::{index_declarations_v1::logical_unit, linked_native, nominal_frontend, nominal_native};
use orescranelift::sha256::hex_digest;
use std::fmt::Write;

/// Visit every probe; `keep` renumbers it, or removes it by returning `None`.
fn probes(value: &mut Raw, keep: &mut impl FnMut(u32) -> Option<u32>) {
    while let Raw::Cover(site, inner) = value {
        match keep(*site) {
            Some(renumbered) => {
                *site = renumbered;
                return probes(inner, keep);
            }
            None => *value = std::mem::replace(inner.as_mut(), Raw::Bool(false)),
        }
    }
    match value {
        Raw::Literal(_) | Raw::Bool(_) | Raw::Text(_) | Raw::Name(_) | Raw::Cover(..) => {}
        Raw::Not(a) | Raw::NamedActual(_, a) | Raw::Typed(_, a) => probes(a, keep),
        Raw::Eq(a, b)
        | Raw::Ne(a, b)
        | Raw::BitAnd(a, b)
        | Raw::Shift(_, a, b)
        | Raw::Lt(a, b)
        | Raw::Le(a, b)
        | Raw::Gt(a, b)
        | Raw::Ge(a, b)
        | Raw::And(a, b)
        | Raw::Or(a, b)
        | Raw::Xor(a, b)
        | Raw::Add(a, b)
        | Raw::Sub(a, b)
        | Raw::Mul(a, b)
        | Raw::Div(a, b) => {
            probes(a, keep);
            probes(b, keep);
        }
        Raw::If(c, y, n) | Raw::ReplaceLiteral(c, y, n) => {
            probes(c, keep);
            probes(y, keep);
            probes(n, keep);
        }
        Raw::Call(_, args) | Raw::Tuple(args) => args.iter_mut().for_each(|a| probes(a, keep)),
        Raw::TuplePattern(values, _, body) => {
            values.iter_mut().for_each(|v| probes(v, keep));
            probes(body, keep);
        }
    }
}

fn each_probe(functions: &mut [Fn], mut keep: impl FnMut(u32) -> Option<u32>) {
    for f in functions {
        f.locals
            .iter_mut()
            .for_each(|(_, init)| probes(init, &mut keep));
        probes(&mut f.result, &mut keep);
    }
}

fn same(a: &[Fn], b: &[Fn]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a == b)
}

/// Parse with probes, prove that they are the only difference from the plain
/// program, and put the counters in map order (sorted by site key).
fn instrument(source: &str) -> Result<(Vec<Fn>, Vec<CoverSite>), String> {
    let (plain, named) = parse_cli_linked_native(source)
        .map_err(|e| format!("E_COVERAGE_UNSUPPORTED: outside the closed scalar profile: {e}"))?;
    if named && contains_tuple_for_aot(&plain) {
        return Err("E_COVERAGE_UNSUPPORTED: tuple AOT is not qualified".into());
    }
    let (mut functions, sites) = parse_coverage_native(source)?;
    let mut stripped = functions.clone();
    each_probe(&mut stripped, |_| None);
    if !same(&stripped, &plain) {
        return Err("E_COVERAGE_INVENTORY: probes changed the program (compiler bug)".into());
    }
    let mut order: Vec<usize> = (0..sites.len()).collect();
    order.sort_unstable_by(|&a, &b| sites[a].key.cmp(&sites[b].key));
    if order.windows(2).any(|w| sites[w[0]].key == sites[w[1]].key) {
        return Err("E_COVERAGE_INVENTORY: duplicate site identity (compiler bug)".into());
    }
    let mut rank = vec![0; sites.len()];
    let mut placed = vec![false; sites.len()];
    for (position, &site) in order.iter().enumerate() {
        rank[site] = position as u32;
    }
    each_probe(&mut functions, |site| {
        placed[site as usize] = true;
        Some(rank[site as usize])
    });
    // A site nobody counts would read as "never ran".
    if let Some(lost) = placed.iter().position(|placed| !placed) {
        return Err(format!(
            "E_COVERAGE_INVENTORY: no probe for {} (compiler bug)",
            sites[lost].key
        ));
    }
    Ok((
        functions,
        order.into_iter().map(|i| sites[i].clone()).collect(),
    ))
}

/// The instrumented object and its map. `admits` applies the plain
/// `emit-object` admission, so coverage never accepts more than that does.
pub(crate) fn emit(
    source: &str,
    unit: &str,
    admits: impl FnOnce(&[Fn], bool) -> Result<(), String>,
) -> Result<(Vec<u8>, String), String> {
    if !logical_unit(unit) {
        return Err("invalid logical unit".into());
    }
    let (functions, sites) = instrument(source)?;
    let (plain, named) = parse_cli_linked_native(source)?;
    admits(&plain, named)?;
    let object = linked_native::emit_coverage_object(&functions, sites.len())?;
    // The scalar parser keeps no positions: 0:0 is the map's "unknown".
    let rows = sites
        .iter()
        .map(|site| (site.key.as_str(), site.kind, site.function.as_str(), 0, 0));
    let map = map(source, unit, &object, COVERAGE_CONFIG, "scalar", rows)?;
    Ok((object, map))
}

/// The nominal program with its sites. Without counters it is exactly the
/// program that `emit-hosted-nominal-object-v1` compiles.
fn instrument_nominal(
    source: &str,
    unit: &str,
) -> Result<(nominal_frontend::Program, nominal_frontend::Inventory), String> {
    if !logical_unit(unit) {
        return Err("invalid logical unit".into());
    }
    // Coverage never accepts more than the ordinary command does.
    let plain = nominal_native::emit(&nominal_frontend::parse(source, &[])?)?;
    let (program, inventory) = nominal_frontend::parse_covered(source)?;
    if nominal_native::emit_uncounted(&program)? != plain {
        return Err("E_COVERAGE_INVENTORY: counters changed the program (compiler bug)".into());
    }
    Ok((program, inventory))
}

/// Call counters for `emit-profile-nominal-object-v1`: three for each source
/// function, in the order of the map (atto-profiler CALL_COUNTS_V1).
pub(crate) fn emit_calls(source: &str, unit: &str) -> Result<(Vec<u8>, String), String> {
    let (program, inventory) = instrument_nominal(source, unit)?;
    let (sites, signatures) = (inventory.sites, inventory.signatures);
    let mut order: Vec<usize> = (0..sites.len())
        .filter(|&i| sites[i].kind == "function")
        .collect();
    order.sort_unstable_by(|&a, &b| sites[a].key.cmp(&sites[b].key));
    if order.windows(2).any(|w| sites[w[0]].key == sites[w[1]].key) {
        return Err("E_PROFILE_UNSUPPORTED: two functions share a name and arity".into());
    }
    if order.len() > PROFILE_MAX_FUNCTIONS {
        return Err(format!(
            "E_PROFILE_UNSUPPORTED: more than {PROFILE_MAX_FUNCTIONS} functions"
        ));
    }
    let hook = |key: &str| {
        let hooks = [".receive/1", ".on_start/0", ".tear_down/0"];
        let named = key.contains(".init/") || hooks.iter().any(|name| key.ends_with(name));
        let mut same = signatures.iter().filter(|one| one.function == key);
        named && same.any(|one| matches!(one.owner, Some(("actor", _))))
    };
    let mut row_of = vec![nominal_native::CallSite::Other; sites.len()];
    for (row, &site) in order.iter().enumerate() {
        row_of[site] = match hook(&sites[site].key) {
            true => nominal_native::CallSite::Hook(row as u32),
            false => nominal_native::CallSite::Function(row as u32),
        };
    }
    // A function without counters reads as "never called". That is so for a
    // generic one without a copy and for an actor's member without a call, whose
    // code is part of its callers, and for no other.
    let placed = nominal_frontend::placed_sites(&program);
    let unused = |key: &str| {
        let mut named = signatures.iter().filter(|one| one.function == key);
        named.any(|one| {
            let member = matches!(one.owner, Some(("actor", _)));
            one.generic || member && !key.ends_with(".receive/1")
        })
    };
    let mut all = order.iter();
    if all.any(|&site| !placed.contains(&(site as u32)) && !unused(&sites[site].key)) {
        return Err("E_PROFILE_INVENTORY: a function has no counters (compiler bug)".into());
    }
    let object = nominal_native::emit_profiled(&program, order.len(), &row_of)?;
    let sites = order.iter().map(|&i| {
        let site = &sites[i];
        let key = site.key.as_str();
        (key, site.kind, key, site.line, site.column)
    });
    let map = map(source, unit, &object, PROFILE_CONFIG, "nominal", sites)?;
    Ok((object, map))
}

/// The object of `emit-debug-nominal-object-v1`: spawns, sends and failures tell
/// the runtime which row of the map they are, for the actor events of atto-debugger.
pub(crate) fn emit_actor_sites(source: &str, unit: &str) -> Result<(Vec<u8>, String), String> {
    let (program, inventory) = instrument_nominal(source, unit)?;
    let (sites, says) = (inventory.sites, inventory.says);
    let used = nominal_frontend::actor_sites(&program, &sites)?;
    if used.is_empty() {
        return Err("E_DEBUG_UNSUPPORTED: no spawn or send of a general actor".into());
    }
    let mut order: Vec<usize> = used.iter().map(|&site| site as usize).collect();
    order.sort_unstable_by(|&a, &b| sites[a].key.cmp(&sites[b].key));
    if order.windows(2).any(|w| sites[w[0]].key == sites[w[1]].key) {
        return Err("E_DEBUG_UNSUPPORTED: two functions share a name and arity".into());
    }
    let mut rows: Vec<_> = sites
        .iter()
        .map(|site| match site.is_catch() {
            true => nominal_native::SiteRow::Catch,
            false => nominal_native::SiteRow::None,
        })
        .collect();
    let mut list = format!("atto-actor-sites-v1\n{}\n", hex_digest(source.as_bytes()));
    for (row, &at) in order.iter().enumerate() {
        rows[at] = nominal_native::SiteRow::Statement(row as u32);
        let (site, unit) = (&sites[at], unit);
        list += &format!("{unit}::{}\t{}\t{}\n", site.key, site.line, site.column);
    }
    let digest = orescranelift::sha256::sha256(list.as_bytes());
    let object = nominal_native::emit_actor_sites(&program, digest, &rows, says)?;
    let sites = order.iter().map(|&at| {
        let site = &sites[at];
        let (key, function) = (site.key.as_str(), site.function.as_str());
        (key, site.kind, function, site.line, site.column)
    });
    let map = map(source, unit, &object, DEBUG_CONFIG, "nominal", sites)?;
    Ok((object, map))
}

/// The object of `emit-breakpoint-nominal-object-v1`: a debugger can stop it at each
/// statement while it runs. Its table of sites is inside (docs/LIVE_BREAKPOINTS.md).
pub(crate) fn emit_breakpoints(source: &str, unit: &str) -> Result<Vec<u8>, String> {
    let (program, inventory) = instrument_nominal(source, unit)?;
    let (sites, signatures) = (inventory.sites, inventory.signatures);
    let entry = |site: &nominal_frontend::CoverSite| site.kind == "function";
    // In the order of the source, so that a line stops at its first statement.
    let mut placed = nominal_frontend::readable_sites(&program);
    placed.retain(|&site, _| entry(&sites[site as usize]) || sites[site as usize].is_statement());
    let mut keys = std::collections::HashSet::new();
    if !placed
        .keys()
        .all(|&site| keys.insert(&sites[site as usize].key))
    {
        return Err("E_DEBUG_UNSUPPORTED: two functions share a name and arity".into());
    }
    let entries: std::collections::HashMap<_, _> = (0..)
        .zip(placed.keys().map(|&site| &sites[site as usize]))
        .filter(|(_, site)| entry(site))
        .map(|(at, site)| (site.function.as_str(), at))
        .collect();
    let receives: std::collections::HashSet<_> = signatures
        .iter()
        .filter(|one| one.receives())
        .map(|one| one.function.as_str())
        .collect();
    let unit = unit.replace('"', "\\\"");
    let mut manifest = format!(
        r#"{{"format":"atto-debug-image-v1","compiler":"atto-source.cranelift","file":"{unit}","source_sha256":"{}","sites":["#,
        hex_digest(source.as_bytes()),
    );
    let mut rows: Vec<_> = sites.iter().map(|_| None).collect();
    for (at, (&number, readable)) in placed.iter().enumerate() {
        let site = &sites[number as usize];
        let kind = match (entry(site), receives.contains(site.function.as_str())) {
            (true, true) => "actor_receive",
            (true, false) => "fn_entry",
            (false, _) => "statement",
        };
        let readable = &readable[..readable.len().min(nominal_native::MAX_FIELDS)];
        let fields: Vec<_> = readable
            .iter()
            .map(|(name, bool)| {
                let ty = if *bool { "bool" } else { "int" };
                format!(r#"{{"name":"{name}","ty":"{ty}"}}"#)
            })
            .collect();
        let symbol = site.function.rsplit_once('/');
        write!(
            manifest,
            r#"{}{{"ordinal":{at},"semantic_id":"{}","kind":"{kind}","symbol":"{}","file":"{unit}","line":{},"fields":[{}]}}"#,
            if at == 0 { "" } else { "," },
            site.key,
            symbol.map_or(site.function.as_str(), |(name, _)| name),
            site.begins,
            fields.join(","),
        )
        .map_err(|e| e.to_string())?;
        rows[number as usize] = Some(nominal_native::ProbeRow {
            ordinal: at as u32,
            function: entries
                .get(site.function.as_str())
                .copied()
                .unwrap_or(at as u32),
            entry: entry(site),
            fields: readable.iter().map(|(name, _)| name.clone()).collect(),
        });
    }
    manifest.push_str("]}");
    let count = placed.len();
    let table = nominal_native::ProbeTable {
        rows,
        count,
        manifest,
    };
    nominal_native::emit_probed(&program, &table)
}

/// As `emit`, for the nominal lane (`emit-hosted-nominal-object-v1`).
pub(crate) fn emit_nominal(source: &str, unit: &str) -> Result<(Vec<u8>, String), String> {
    let (program, inventory) = instrument_nominal(source, unit)?;
    let sites = inventory.sites;
    let mut order: Vec<usize> = (0..sites.len()).collect();
    order.sort_unstable_by(|&a, &b| sites[a].key.cmp(&sites[b].key));
    if order.windows(2).any(|w| sites[w[0]].key == sites[w[1]].key) {
        return Err("E_COVERAGE_UNSUPPORTED: two functions share a name and arity".into());
    }
    let mut rank = vec![0; sites.len()];
    for (position, &site) in order.iter().enumerate() {
        rank[site] = position as u32;
    }
    let object = nominal_native::emit_covered(&program, &rank)?;
    let rows = order.iter().map(|&i| {
        let site = &sites[i];
        (
            site.key.as_str(),
            site.kind,
            site.function.as_str(),
            site.line,
            site.column,
        )
    });
    let map = map(source, unit, &object, COVERAGE_CONFIG, "nominal", rows)?;
    Ok((object, map))
}

/// The most rows of one CALL_COUNTS_V1 snapshot.
const PROFILE_MAX_FUNCTIONS: usize = 512;
/// The configuration that a map is bound to, before and after the target.
type Config = (&'static str, &'static str);
const COVERAGE_CONFIG: Config = (
    "atto-coverage-config-v1;mode=full",
    "counter-abi=atto_cov_counters_v1",
);
const DEBUG_CONFIG: Config = (
    "atto-debug-config-v1;mode=actor-sites",
    "site-abi=atto_source_mail_site_v1,atto_source_mail_fault_v1,atto_source_mail_caught_v1,atto_source_mail_wait_v1",
);
const PROFILE_CONFIG: Config = (
    "atto-profile-config-v1;mode=calls",
    "counter-abi=atto_prof_calls_v1",
);

/// The atto-coverage v1 map. Row `i` names counter `i`, or for call counts
/// the counters `3 * i` (entered), `3 * i + 1` (normal) and `3 * i + 2`
/// (exceptional).
fn map<'a>(
    source: &str,
    unit: &str,
    object: &[u8],
    (mode, abi): Config,
    lane: &str,
    rows: impl Iterator<Item = (&'a str, &'a str, &'a str, usize, usize)>,
) -> Result<String, String> {
    let config = format!(
        "{mode};backend=atto-source.cranelift;target=native-{lane}-object;site-keys=checked-ordinal-v1;{abi}"
    );
    let compiler = std::env::current_exe()
        .and_then(std::fs::read)
        .map_err(|e| format!("cannot bind coverage to the compiler executable: {e}"))?;
    let unit = unit.replace('"', "\\\"");
    let mut map = format!(
        r#"{{"version":1,"build":{{"source_tree":"sha256:{}","artifact_sha256":"{}","compiler_sha256":"{}","config_sha256":"{}","backend":"atto-source.cranelift","target":"{}-{lane}-object"}},"sites":["#,
        hex_digest(source.as_bytes()),
        hex_digest(object),
        hex_digest(&compiler),
        hex_digest(config.as_bytes()),
        std::env::consts::ARCH,
    );
    for (i, (key, kind, function, line, column)) in rows.enumerate() {
        let comma = if i == 0 { "" } else { "," };
        write!(
            map,
            r#"{comma}{{"semantic_id":"{unit}::{key}","kind":"{kind}","symbol":"{function}","file":"{unit}","line":{line},"column":{column}}}"#
        )
        .map_err(|e| e.to_string())?;
    }
    map.push_str("]}\n");
    Ok(map)
}

/// `--instrument-capabilities` (schema atto.tool-hooks.capabilities.v1).
pub(crate) fn capabilities() -> String {
    const UNSUPPORTED: [&str; 9] = [
        "fn.exit.raise",
        "fn.exit.cancel",
        "alloc",
        "free",
        "error.recover",
        "boundary.http",
        "boundary.tcp",
        "boundary.file",
        "boundary.db",
    ];
    let mut hooks = String::from(
        r#"    "fn.enter": {"index": "partial", "coverage": "supported", "profiler": "supported", "debugger": "supported", "*": "unsupported"},
    "fn.exit.normal": {"profiler": "supported", "*": "unsupported"},
    "fn.exit.throw": {"profiler": "partial", "*": "unsupported"},
    "fn.exit.panic": {"profiler": "partial", "debugger": "partial", "*": "unsupported"},
    "stmt": {"index": "partial", "coverage": "supported", "debugger": "supported", "*": "unsupported"},
    "branch.arm": {"index": "partial", "coverage": "supported", "*": "unsupported"},
    "branch.else_implicit": {"coverage": "supported", "*": "unsupported"},
    "call": {"index": "partial", "*": "unsupported"},
    "actor.spawn": {"index": "partial", "debugger": "supported", "*": "unsupported"},
    "actor.send": {"index": "partial", "debugger": "supported", "*": "unsupported"},
    "actor.receive": {"debugger": "partial", "*": "unsupported"},
    "actor.exit": {"debugger": "partial", "*": "unsupported"},
    "actor.restart": {"debugger": "partial", "*": "unsupported"},
    "task.suspend": {"debugger": "partial", "*": "unsupported"},
    "task.resume": {"debugger": "partial", "*": "unsupported"},
    "error.throw": {"coverage": "supported", "debugger": "partial", "*": "unsupported"},
    "error.raise": {"coverage": "supported", "debugger": "partial", "*": "unsupported"},
    "error.catch": {"coverage": "supported", "debugger": "supported", "*": "unsupported"},
    "cleanup.defer": {"coverage": "supported", "*": "unsupported"},
    "cleanup.finally": {"coverage": "supported", "*": "unsupported"}"#,
    );
    for hook in UNSUPPORTED {
        hooks.push_str(&format!(",\n    \"{hook}\": \"unsupported\""));
    }
    format!(
        r#"{{
  "schema": "atto.tool-hooks.capabilities.v1",
  "backend": "atto-source.cranelift",
  "compiler_version": "{}",
  "contract": "atto.tool-hooks.v1",
  "scope": "native scalar and nominal objects; index facts of closed scalar programs (--index-facts-v1) hold declarations and calls without positions; those of nominal programs (--index-nominal-facts-v1) hold functions and actor members, parameters, locals, references, value flows, guards, statement sites and resolved calls, spawns, sends and built-in calls with positions (--check SOURCE --index FILE --index-unit UNIT also takes sources with imports, modules or no main, and gives functions and calls without statements where a statement has no counter yet); coverage compiles counters into the AOT object of one closed source: int/bool programs (emit-coverage-object-v1), and nominal programs with classes, actors, enums, options, loops, match, tasks, channels, lambdas, try and generic declarations (emit-coverage-nominal-object-v1); it refuses imports, modules and recover with E_COVERAGE_UNSUPPORTED; the profiler counts calls, normal exits and failing exits of the functions, methods, actor hooks and actor members of the same nominal programs (emit-profile-nominal-object-v1), without telling a throw from a checked failure or a panic; an object for debugging (emit-debug-nominal-object-v1) names the statement of each spawn and send, and the statement and reason of each failure of an actor or of main, where such a failure is caught, and where an actor or main waits, in the actor events that the native runtime records on request, and atto-debugger adds the identity of the build; receives, restarts and ends name the actor but no site, and the waits of a task are not recorded; an object with live breakpoints (emit-breakpoint-nominal-object-v1) can be stopped at each statement of the same programs while it runs, with the int and bool variables and the call stack (docs/LIVE_BREAKPOINTS.md); no tracer probes are emitted",
  "flags": {{"index": "--check SOURCE.atto --index FILE --index-unit UNIT", "coverage": "emit-coverage-nominal-object-v1 SOURCE.atto UNIT MAP.json", "profiler": "emit-profile-nominal-object-v1 SOURCE.atto UNIT MAP.json", "debugger": "emit-debug-nominal-object-v1 SOURCE.atto UNIT MAP.json"}},
  "tools": {{
    "index": {{"modes": ["aot"], "level": "L1"}},
    "coverage": {{"modes": ["aot"], "level": "L1"}},
    "profiler": {{"modes": ["aot"], "level": "L1"}},
    "debugger": {{"modes": ["aot_dormant"], "level": "L1"}},
    "tracer": {{"modes": [], "level": "L0"}}
  }},
  "hooks": {{
{hooks}
  }}
}}
"#,
        env!("CARGO_PKG_VERSION")
    )
}
