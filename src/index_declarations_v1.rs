//! Host-side facts-v1 projection of the checked closed native scalar graph.
//! No source scanning for declaration metadata, no guest execution or codegen.
use crate::functional_pipelines::{ScalarType, parse_linked_native};
use crate::linked_native;
use std::collections::BTreeSet;
use std::fmt::Write;

fn identifier(s: &str) -> bool {
    let mut chars = s.bytes();
    s.len() <= 128
        && chars
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && chars.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn logical_unit(s: &str) -> bool {
    // Logical identity is not a physical filename; bound the fact stream separately.
    !s.contains(':')
        && !s.contains('\\')
        && !s.chars().any(char::is_control)
        && s.split('/').all(|p| !p.is_empty() && p != "." && p != "..")
}

fn scalar(ty: ScalarType) -> &'static str {
    match ty {
        ScalarType::Int => "int",
        ScalarType::Bool => "bool",
    }
}

pub(crate) fn emit(source: &str, unit: &str) -> Result<String, String> {
    if !logical_unit(unit) {
        return Err("invalid logical unit path".into());
    }
    // Closed root parser: no imported units, named stage synthesis or alternate
    // source rewrites. The same linked-native validator checks every body.
    if source.starts_with('\u{feff}') || source.contains('\0') {
        return Err("BOM/NUL source not admitted".into());
    }
    let functions = parse_linked_native(source, &[])?;
    linked_native::validate(&functions)?;
    let mut out = String::new();
    let digest = orescranelift::sha256::hex_digest(source.as_bytes());
    // Path admission excludes backslash and all JSON control characters.
    // Escape the remaining JSON delimiter without changing Unicode identity.
    let unit = unit.replace('"', "\\\"");
    writeln!(out,
        r#"{{"kind":"unit","schema":"atto-index-facts-v1","unit":"{unit}","source_sha256":"{digest}","compiler":"atto-source.cranelift","compiler_version":"cranelift-declarations-v1","compiler_git_sha":null,"outcome":"accepted","diagnostic":null,"precision":"none","lines":{}}}"#,
        source.lines().count()).map_err(|e| e.to_string())?;
    let mut identities = BTreeSet::new();
    for f in &functions {
        // The checked graph should already satisfy these invariants.
        // Independently defend the sidecar boundary against zip truncation
        // or duplicate lexical keys if that graph contract ever regresses.
        if f.params.len() != f.param_types.len()
            || f.params.len() > 1024
            || f.params.iter().collect::<BTreeSet<_>>().len() != f.params.len()
            || !identifier(&f.name)
            || f.params.iter().any(|p| !identifier(p))
        {
            return Err("unsupported scalar declaration identity".into());
        }
        let id = format!("{}/{}", f.name, f.params.len());
        if !identities.insert(id.clone()) {
            return Err("duplicate declaration identity".into());
        }
        // All following interpolated strings are ASCII identifiers,
        // fixed scalar names, numeric counts, or a lowercase hexadecimal digest.
        writeln!(out,
            r#"{{"kind":"function","id":"{id}","qname":"{}","arity":{},"owner":"top","ret":"{}","suspends":false,"line":0,"col":0,"end_line":0,"coverage":"partial","gaps":["body-not-exported","spans-not-exported"],"rejected":null}}"#,
            f.name, f.params.len(), scalar(f.return_type)).map_err(|e| e.to_string())?;
        for (i, (name, ty)) in f.params.iter().zip(&f.param_types).enumerate() {
            writeln!(out,
                r#"{{"kind":"binding","id":"{id}#{name}@0","fn":"{id}","name":"{name}","type":"{}","mutable":false,"role":"param","param_index":{i},"line":0,"col":0}}"#,
                scalar(*ty)).map_err(|e| e.to_string())?;
        }
    }
    Ok(out)
}

/** Checked direct-call set for the closed scalar profile. This is a lower
 * bound on general semantic dependencies, not a complete manifest. */
pub(crate) fn emit_call_graph(source: &str, unit: &str) -> Result<String, String> {
    if !logical_unit(unit) || source.starts_with('\u{feff}') || source.contains('\0') {
        return Err("invalid source or logical unit identity".into());
    }
    let functions = parse_linked_native(source, &[])?;
    let dependencies = linked_native::validate_direct_calls(&functions)?;
    let mut names = std::collections::BTreeMap::new();
    for f in &functions {
        // Reject synthetic named-stage identities rather than claiming their
        // pruned recursion edge is an ordinary checked source dependency.
        if !identifier(&f.name)
            || f.params.len() != f.param_types.len()
            || f.params.len() > 1024
            || names
                .insert(f.name.clone(), format!("{}/{}", f.name, f.params.len()))
                .is_some()
        {
            return Err("unsupported checked call graph identity".into());
        }
    }
    if functions.len() != dependencies.len() {
        return Err("checked call graph inventory mismatch".into());
    }
    let mut edges = BTreeSet::new();
    for (f, targets) in functions.iter().zip(dependencies.iter()) {
        let owner = names.get(&f.name).ok_or("missing caller identity")?;
        for target in targets {
            let callee = names.get(target).ok_or("missing callee identity")?;
            edges.insert((owner.as_str(), callee.as_str()));
        }
    }
    let declarations = names
        .values()
        .map(|id| format!("\"{id}\""))
        .collect::<Vec<_>>()
        .join(",");
    let calls = edges
        .iter()
        .map(|(owner, target)| format!(r#"["{owner}","{target}"]"#))
        .collect::<Vec<_>>()
        .join(",");
    let digest = orescranelift::sha256::hex_digest(source.as_bytes());
    let unit = unit.replace('"', "\\\"");
    Ok(format!(
        r#"{{"schema":"atto-index-checked-direct-calls-v1","producer":"atto-source.cranelift","unit":"{unit}","source_sha256":"{digest}","declarations":[{declarations}],"direct_calls":[{calls}],"dependency_complete":false}}"#
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_call_graph_includes_dormant_and_deduplicates_calls() {
        let source = "fnc dormant(int x): int { return twice(x); } fnc twice(int x): int { return x + x; } fnc main(): int { return twice(3) + twice(4); }";
        let graph = emit_call_graph(source, "logical/日本語").unwrap();
        assert!(graph.contains(r#""declarations":["dormant/1","main/0","twice/1"]"#));
        assert!(graph.contains(r#""direct_calls":[["dormant/1","twice/1"],["main/0","twice/1"]]"#));
        assert!(graph.contains(r#""dependency_complete":false"#));
        assert_eq!(graph, emit_call_graph(source, "logical/日本語").unwrap());
        for bad in [
            "fnc main(): int { return missing(1); }",
            "fnc f(int x): int { return f(x); } fnc main(): int { return 0; }",
            "fnc unused(): int { return true; } fnc main(): int { return 0; }",
        ] {
            assert!(emit_call_graph(bad, "logical").is_err(), "{bad}");
        }
        assert!(emit_call_graph(source, "../bad").is_err());
    }

    const CHAIN: &str = "fnc increment(int input): int { return input + 1; }\nfnc twice(int input): int { return input + input; }\nfnc main(): int { return twice(increment(10)); }\n";

    #[test]
    fn portable_declaration_projection() {
        let text = emit(CHAIN, "src/scalar_chain.atto").unwrap();
        let rows: Vec<_> = text.lines().collect();
        assert_eq!(rows.len(), 6);
        assert!(rows[0].contains(
            r#""source_sha256":"0f1e58f6498709a43f27e086211ab9cf9290ea8b01ec2c7678326669c1472ea6""#
        ));
        assert!(rows[0].contains(r#""compiler":"atto-source.cranelift""#));
        for (row, id) in [(1, "increment/1"), (3, "twice/1"), (5, "main/0")] {
            assert!(rows[row].contains(&format!(r#""id":"{id}""#)));
            assert!(rows[row].contains(r#""coverage":"partial""#));
            assert!(rows[row].contains(r#""ret":"int""#));
        }
        for (row, id) in [(2, "increment/1#input@0"), (4, "twice/1#input@0")] {
            assert!(rows[row].contains(&format!(r#""id":"{id}""#)));
            assert!(
                rows[row]
                    .contains(r#""type":"int","mutable":false,"role":"param","param_index":0"#)
            );
        }
        assert_eq!(text, emit(CHAIN, "src/scalar_chain.atto").unwrap());
    }

    #[test]
    fn bool_and_ordered_parameters_and_rejected_body() {
        let source = "fnc identity(bool flag, int number): bool { return flag; } fnc main(): int { return 0; }";
        let text = emit(source, "main.atto").unwrap();
        assert!(text.contains(r#""qname":"identity","arity":2,"owner":"top","ret":"bool""#));
        assert!(text.contains(
            r#""name":"flag","type":"bool","mutable":false,"role":"param","param_index":0"#
        ));
        assert!(text.contains(
            r#""name":"number","type":"int","mutable":false,"role":"param","param_index":1"#
        ));
        for bad in [
            "fnc duplicate(int x, int x): int { return x; } fnc main(): int { return 0; }",
            "fnc hidden(): int { return missing; } fnc main(): int { return 0; }",
            "fnc main(): int { return true; }",
            "fnc f(int x): int { return x; } fnc f(int x): int { return x; } fnc main(): int { return 0; }",
            "fnc main(): int { return absent(1); }",
            "define module demo as fnc main(): int { return 0; } end",
        ] {
            assert!(emit(bad, "main.atto").is_err(), "{bad}");
        }
        for unit in [
            "src/é.atto",
            "src/模块.atto",
            "src/a b.atto",
            "src/a\"b.atto",
        ] {
            let result = emit(CHAIN, unit).unwrap();
            assert!(
                result
                    .lines()
                    .next()
                    .unwrap()
                    .contains(&format!("\"unit\":\"{}\"", unit.replace('"', "\\\"")))
            );
        }
        assert!(logical_unit(&format!("{}.atto", "é".repeat(509))));
        assert!(logical_unit(&format!("{}.atto", "é".repeat(510))));
        assert!(logical_unit(&"x".repeat(4096)));
        assert!(logical_unit("src/日本語/😀 a\"b"));
        assert!(emit(CHAIN, "main.ores").is_ok());
        assert!(emit(CHAIN, "src/no_suffix").is_ok());
        for unit in [
            "../main.atto",
            "/main.atto",
            "src//main.atto",
            "src/a:b.atto",
            "a\\b.atto",
            "",
            "src/.",
            "src/..",
            "src/a\u{0085}b",
        ] {
            assert!(emit(CHAIN, unit).is_err(), "{unit}");
        }
    }
}
