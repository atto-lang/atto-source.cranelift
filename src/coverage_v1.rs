//! `emit-coverage-object-v1`: the closed scalar AOT object with one counter
//! per atto.tool-hooks.v1 site, and the atto-coverage v1 map naming them.
use crate::functional_pipelines::{
    CoverSite, Fn, Raw, contains_tuple_for_aot, parse_cli_linked_native, parse_coverage_native,
};
use crate::{index_declarations_v1::logical_unit, linked_native};
use orescranelift::sha256::hex_digest;
use std::fmt::Write;

const CONFIG: &str = "atto-coverage-config-v1;mode=full;backend=atto-source.cranelift;target=native-scalar-object;site-keys=checked-ordinal-v1;counter-abi=atto_cov_counters_v1";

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
        f.locals.iter_mut().for_each(|(_, init)| probes(init, &mut keep));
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
        return Err(format!("E_COVERAGE_INVENTORY: no probe for {} (compiler bug)", sites[lost].key));
    }
    Ok((functions, order.into_iter().map(|i| sites[i].clone()).collect()))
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
    let compiler = std::env::current_exe()
        .and_then(std::fs::read)
        .map_err(|e| format!("cannot bind coverage to the compiler executable: {e}"))?;
    let unit = unit.replace('"', "\\\"");
    let mut map = format!(
        r#"{{"version":1,"build":{{"source_tree":"sha256:{}","artifact_sha256":"{}","compiler_sha256":"{}","config_sha256":"{}","backend":"atto-source.cranelift","target":"{}-scalar-object"}},"sites":["#,
        hex_digest(source.as_bytes()),
        hex_digest(&object),
        hex_digest(&compiler),
        hex_digest(CONFIG.as_bytes()),
        std::env::consts::ARCH,
    );
    // The scalar parser keeps no positions: 0:0 is the map's "unknown".
    for (i, site) in sites.iter().enumerate() {
        let comma = if i == 0 { "" } else { "," };
        write!(
            map,
            r#"{comma}{{"semantic_id":"{unit}::{}","kind":"{}","symbol":"{}","file":"{unit}","line":0,"column":0}}"#,
            site.key, site.kind, site.function
        )
        .map_err(|e| e.to_string())?;
    }
    map.push_str("]}\n");
    Ok((object, map))
}

/// `--instrument-capabilities` (schema atto.tool-hooks.capabilities.v1).
pub(crate) fn capabilities() -> String {
    const UNSUPPORTED: [&str; 24] = [
        "fn.exit.normal", "fn.exit.throw", "fn.exit.raise", "fn.exit.panic", "fn.exit.cancel",
        "alloc", "free", "actor.spawn", "actor.send", "actor.receive", "actor.exit",
        "actor.restart", "task.suspend", "task.resume", "error.throw", "error.raise",
        "error.catch", "error.recover", "cleanup.defer", "cleanup.finally", "boundary.http",
        "boundary.tcp", "boundary.file", "boundary.db",
    ];
    let mut hooks = String::from(
        r#"    "fn.enter": {"index": "partial", "coverage": "supported", "*": "unsupported"},
    "stmt": {"coverage": "supported", "*": "unsupported"},
    "branch.arm": {"coverage": "supported", "*": "unsupported"},
    "branch.else_implicit": {"coverage": "supported", "*": "unsupported"},
    "call": {"index": "partial", "*": "unsupported"}"#,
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
  "scope": "native scalar objects; index facts cover closed scalar declarations and calls, are position-free, and export no statement sites or guards; coverage compiles counters into the AOT object of a single closed int/bool source (declarations, set, if, return, direct calls) and refuses imports, try, match, conditional returns, tuples, structs and actors with E_COVERAGE_UNSUPPORTED; no profiler, debugger or tracer probes are emitted",
  "flags": {{"index": "--index-facts-v1 SOURCE.atto UNIT", "coverage": "emit-coverage-object-v1 SOURCE.atto UNIT MAP.json"}},
  "tools": {{
    "index": {{"modes": ["aot"], "level": "L1"}},
    "coverage": {{"modes": ["aot"], "level": "L1"}},
    "profiler": {{"modes": [], "level": "L0"}},
    "debugger": {{"modes": [], "level": "L0"}},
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
