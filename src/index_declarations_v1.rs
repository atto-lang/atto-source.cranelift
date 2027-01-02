//! Host-side facts-v1 projection of the checked closed native scalar graph.
//! No source scanning for declaration metadata, no guest execution or codegen.
use crate::functional_pipelines::{
    Fn as ScalarFn, IndexBindingKind, Raw, ScalarType, parse_index_native, parse_linked_native,
};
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

pub(crate) fn logical_unit(s: &str) -> bool {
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
        ScalarType::Text => "String",
    }
}

// Project only closed positional scalar bodies. Unsupported expressions
// discard every provisional row; the independent call-set remains intact.
fn scalar_body(
    f: &ScalarFn,
    functions: &[ScalarFn],
    dependencies: &[String],
    id: &str,
    index_bindings: Option<&[(String, IndexBindingKind)]>,
) -> Option<String> {
    if !f.locals.is_empty() {
        return None;
    }
    fn reads(
        e: &Raw,
        scope: &BTreeSet<String>,
        id: &str,
        out: &mut String,
        nodes: &mut usize,
        depth: usize,
    ) -> Option<Vec<String>> {
        *nodes += 1;
        if depth > 32 || *nodes > 4096 || out.len() > 4 * 1024 * 1024 {
            return None;
        }
        match e {
            Raw::Literal(_) | Raw::Bool(_) => Some(Vec::new()),
            Raw::Name(name) if scope.contains(name) => {
                let key = format!("{id}#{name}@0");
                writeln!(out, r#"{{"kind":"ref","fn":"{id}","binding":"{key}","access":"read","line":0,"col":0,"guard":null}}"#).ok()?;
                Some(vec![key])
            }
            Raw::Add(a, b) | Raw::Sub(a, b) | Raw::Mul(a, b) | Raw::Div(a, b) => {
                let mut keys = reads(a, scope, id, out, nodes, depth + 1)?;
                for key in reads(b, scope, id, out, nodes, depth + 1)? {
                    if !keys.contains(&key) {
                        keys.push(key);
                    }
                }
                Some(keys)
            }
            _ => None,
        }
    }
    fn flow(out: &mut String, id: &str, dst: &str, src: &str, rel: &str) -> Option<()> {
        writeln!(out, r#"{{"kind":"flow","fn":"{id}","dst":"{dst}","src":"{src}","rel":"{rel}","line":0,"col":0,"guard":null}}"#).ok()
    }
    let mut out = String::new();
    let mut nodes = 0;
    let mut scope: BTreeSet<String> = f.params.iter().cloned().collect();
    let mut result = &f.result;
    let mut mutable_names = BTreeSet::new();
    for (name, kind) in index_bindings.unwrap_or(&[]) {
        let Raw::TuplePattern(values, bindings, body) = result else {
            return None;
        };
        if !identifier(name) || values.len() != 1 || bindings.as_slice() != [Some(name.clone())] {
            return None;
        }
        let key = format!("{id}#{name}@0");
        match kind {
            IndexBindingKind::Set => {
                if !mutable_names.contains(name) || !scope.contains(name) {
                    return None;
                }
            }
            IndexBindingKind::Immutable | IndexBindingKind::Mutable => {
                // Shadowing is outside this source identity profile.
                if scope.contains(name) {
                    return None;
                }
                let mutable = *kind == IndexBindingKind::Mutable;
                writeln!(out, r#"{{"kind":"binding","id":"{key}","fn":"{id}","name":"{name}","type":"int","mutable":{mutable},"role":"local","param_index":null,"line":0,"col":0}}"#).ok()?;
            }
        }
        let keys = reads(&values[0], &scope, id, &mut out, &mut nodes, 0)?;
        let rel = if matches!(&values[0], Raw::Name(_)) {
            "COPIED_FROM"
        } else {
            "DERIVED_FROM"
        };
        for src in keys {
            flow(&mut out, id, &key, &src, rel)?;
        }
        writeln!(out, r#"{{"kind":"ref","fn":"{id}","binding":"{key}","access":"write","line":0,"col":0,"guard":null}}"#).ok()?;
        scope.insert(name.clone());
        if *kind == IndexBindingKind::Mutable {
            mutable_names.insert(name.clone());
        }
        result = body;
    }
    let dst = format!("{id}#return");
    if let Raw::Call(target, args) = result {
        // Resolve only an edge present in the compiler's validated inventory.
        // Never infer a callee from a matching intrinsic or lexical spelling.
        if scope.contains(target) || !dependencies.contains(target) {
            return None;
        }
        let callee = functions.iter().find(|g| &g.name == target)?;
        if !identifier(target) || args.len() != callee.params.len() {
            return None;
        }
        let key = format!("{target}/{}", args.len());
        let mut metadata = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            let keys = reads(arg, &scope, id, &mut out, &mut nodes, 0)?;
            let direct = matches!(arg, Raw::Name(_));
            for src in &keys {
                flow(
                    &mut out,
                    id,
                    &format!("{key}#param{i}"),
                    src,
                    if direct {
                        "PASSED_AS"
                    } else {
                        "PASSED_DERIVED"
                    },
                )?;
            }
            let quoted = keys
                .iter()
                .map(|k| format!("\"{k}\""))
                .collect::<Vec<_>>()
                .join(",");
            metadata.push(format!(r#"{{"reads":[{quoted}],"direct":{direct}}}"#));
        }
        writeln!(out,r#"{{"kind":"call","fn":"{id}","callee":"{key}","call_kind":"call","certainty":"EXACT","args":[{}],"line":0,"col":0,"guard":null}}"#,metadata.join(",")).ok()?;
        flow(
            &mut out,
            id,
            &dst,
            &format!("{key}#return"),
            "RETURNED_FROM",
        )?;
    } else {
        let keys = reads(result, &scope, id, &mut out, &mut nodes, 0)?;
        let rel = if matches!(result, Raw::Name(_)) {
            "COPIED_FROM"
        } else {
            "DERIVED_FROM"
        };
        for src in keys {
            flow(&mut out, id, &dst, &src, rel)?;
        }
    }
    if out.len() > 4 * 1024 * 1024 {
        return None;
    }
    Some(out)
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
    let (functions, metadata) = parse_index_native(source)?;
    let dependencies = linked_native::validate_direct_calls(&functions)?;
    if functions.len() != dependencies.len() || functions.len() != metadata.len() {
        return Err("checked call graph inventory mismatch".into());
    }
    let mut out = String::new();
    let digest = orescranelift::sha256::hex_digest(source.as_bytes());
    // Path admission excludes backslash and all JSON control characters.
    // Escape the remaining JSON delimiter without changing Unicode identity.
    let unit = unit.replace('"', "\\\"");
    writeln!(out,
        r#"{{"kind":"unit","schema":"atto-index-facts-v1","unit":"{unit}","source_sha256":"{digest}","compiler":"atto-source.cranelift","compiler_version":"cranelift-declarations-v1","compiler_git_sha":null,"outcome":"accepted","diagnostic":null,"precision":"none","lines":{}}}"#,
        source.lines().count()).map_err(|e| e.to_string())?;
    let mut identities = BTreeSet::new();
    for ((f, targets), index_bindings) in functions.iter().zip(&dependencies).zip(&metadata) {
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
        let body = scalar_body(f, &functions, targets, &id, index_bindings.as_deref());
        let gap = if body.is_some() {
            "control-and-sites-not-exported"
        } else {
            "body-not-exported"
        };
        // All following interpolated strings are ASCII identifiers,
        // fixed scalar names, numeric counts, or a lowercase hexadecimal digest.
        writeln!(out,
            r#"{{"kind":"function","id":"{id}","qname":"{}","arity":{},"owner":"top","ret":"{}","suspends":false,"line":0,"col":0,"end_line":0,"coverage":"partial","gaps":["{gap}","spans-not-exported"],"rejected":null}}"#,
            f.name, f.params.len(), scalar(f.return_type)).map_err(|e| e.to_string())?;
        for (i, (name, ty)) in f.params.iter().zip(&f.param_types).enumerate() {
            writeln!(out,
                r#"{{"kind":"binding","id":"{id}#{name}@0","fn":"{id}","name":"{name}","type":"{}","mutable":false,"role":"param","param_index":{i},"line":0,"col":0}}"#,
                scalar(*ty)).map_err(|e| e.to_string())?;
        }
        if let Some(body) = body {
            out.push_str(&body);
        }
        if out.len() > 16 * 1024 * 1024 {
            return Err("index fact stream exceeds budget".into());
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

    #[test]
    fn checked_scalar_lineage_preserves_occurrences_and_rolls_back() {
        let source = "fnc subtract(int a, int b): int { return a - b; } fnc relay(int x, int y): int { return subtract(y, x + y + x); } fnc main(): int { return relay(3, 8); }";
        let out = emit(source, "body.atto").unwrap();
        let rows: Vec<_> = out
            .lines()
            .filter(|r| r.contains(r#""fn":"relay/2""#))
            .collect();
        assert_eq!(
            rows.iter()
                .filter(|r| r.contains(r#""kind":"ref""#))
                .count(),
            4
        );
        assert!(out.contains(r#""callee":"subtract/2","call_kind":"call","certainty":"EXACT","args":[{"reads":["relay/2#y@0"],"direct":true},{"reads":["relay/2#x@0","relay/2#y@0"],"direct":false}]"#));
        for (dst, src, rel) in [
            ("subtract/2#param0", "relay/2#y@0", "PASSED_AS"),
            ("subtract/2#param1", "relay/2#x@0", "PASSED_DERIVED"),
            ("subtract/2#param1", "relay/2#y@0", "PASSED_DERIVED"),
            ("relay/2#return", "subtract/2#return", "RETURNED_FROM"),
        ] {
            let edge = format!(r#""dst":"{dst}","src":"{src}","rel":"{rel}""#);
            assert_eq!(rows.iter().filter(|r| r.contains(&edge)).count(), 1);
        }
        assert_eq!(out, emit(source, "body.atto").unwrap());

        let nested = emit("fnc f(int a,int b):int{return a-b;} fnc g(int x):int{return f(x,f(x,1));} fnc main():int{return g(4);}", "body.atto").unwrap();
        assert!(
            nested
                .lines()
                .any(|r| r.contains(r#""id":"g/1""#) && r.contains("body-not-exported"))
        );
        assert!(
            nested
                .lines()
                .filter(|r| r.contains(r#""fn":"g/1""#))
                .all(|r| r.contains(r#""kind":"binding""#))
        );
    }

    #[test]
    fn checked_division_and_boolean_identity_lineage() {
        let source = "fnc divide(int a,int b):int{return Integer.div_trunc(a, b);} fnc identity(bool x):bool{return x;} fnc main():int{return divide(84,2);}";
        let out = emit(source, "body.atto").unwrap();
        for binding in ["divide/2#a@0", "divide/2#b@0"] {
            assert!(out.contains(&format!(
                r#""dst":"divide/2#return","src":"{binding}","rel":"DERIVED_FROM""#
            )));
        }
        assert!(
            out.contains(r#""dst":"identity/1#return","src":"identity/1#x@0","rel":"COPIED_FROM""#)
        );
        assert!(emit("fnc main():int{return missing(1);}", "body.atto").is_err());
    }

    #[test]
    fn immutable_local_provenance_and_atomic_denial() {
        let src = "fnc main(): int { val int x = 10; val int y = x + x; return y; }";
        let text = emit(src, "logical").unwrap();
        assert_eq!(text.lines().count(), 11);
        assert_eq!(
            text.lines()
                .filter(|r| r.contains(r#""binding":"main/0#x@0","access":"read""#))
                .count(),
            2
        );
        assert!(text.contains(r#""dst":"main/0#y@0","src":"main/0#x@0","rel":"DERIVED_FROM""#));
        assert!(text.contains(r#""dst":"main/0#return","src":"main/0#y@0","rel":"COPIED_FROM""#));
        // Unsupported source shadowing must not merge separate identities.
        let shadow = "fnc main(): int { let int x = 10; let int x = x + 1; return x; }";
        let text = emit(shadow, "logical").unwrap();
        assert!(text.contains("body-not-exported"), "{shadow}");
        assert_eq!(text.lines().count(), 2);
    }

    #[test]
    fn mutable_local_provenance_and_write_order() {
        let src = "fnc main(): int { let int x = 10; set x <- x + x; return x; }";
        let text = emit(src, "logical").unwrap();
        assert_eq!(text.lines().count(), 10);
        assert_eq!(
            text.lines()
                .filter(|r| r.contains(r#""kind":"binding""#))
                .count(),
            1
        );
        assert!(text.contains(r#""name":"x","type":"int","mutable":true"#));
        assert_eq!(
            text.lines()
                .filter(|r| r.contains(r#""binding":"main/0#x@0","access":"read""#))
                .count(),
            3
        );
        assert_eq!(
            text.lines()
                .filter(|r| r.contains(r#""binding":"main/0#x@0","access":"write""#))
                .count(),
            2
        );
        assert!(text.contains(r#""dst":"main/0#x@0","src":"main/0#x@0","rel":"DERIVED_FROM""#));
        assert!(text.contains(r#""dst":"main/0#return","src":"main/0#x@0","rel":"COPIED_FROM""#));
        assert_eq!(text, emit(src, "logical").unwrap());
        let copy = emit(
            "fnc main(): int { let int x = 10; val int y = x; set x <- y; return x; }",
            "logical",
        )
        .unwrap();
        assert_eq!(copy.lines().count(), 13);
        assert!(copy.contains(r#""name":"y","type":"int","mutable":false"#));
        assert!(copy.contains(r#""dst":"main/0#x@0","src":"main/0#y@0","rel":"COPIED_FROM""#));
        for src in [
            "fnc main(): int { val int x = 10; set x <- 1; return x; }",
            "fnc main(): int { set x <- 1; return x; }",
            "fnc main(): int { let int x = x; return x; }",
        ] {
            assert!(emit(src, "logical").is_err(), "{src}");
        }
    }

    const CHAIN: &str = "fnc increment(int input): int { return input + 1; }\nfnc twice(int input): int { return input + input; }\nfnc main(): int { return twice(increment(10)); }\n";

    #[test]
    fn portable_declaration_projection() {
        let text = emit(CHAIN, "src/scalar_chain.atto").unwrap();
        let rows: Vec<_> = text
            .lines()
            .filter(|r| {
                r.contains(r#""kind":"unit""#)
                    || r.contains(r#""kind":"function""#)
                    || r.contains(r#""kind":"binding""#)
            })
            .collect();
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
