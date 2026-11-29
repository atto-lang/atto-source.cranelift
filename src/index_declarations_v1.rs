//! Host-side facts-v1 projection of the checked closed native scalar graph.
//! No source scanning for declaration metadata, no guest execution or codegen.
use crate::functional_pipelines::{parse_linked_native, Fn as ScalarFn, Raw, ScalarType};
use crate::linked_native;
use std::collections::BTreeSet;
use std::fmt::Write;

fn identifier(s: &str) -> bool {
    let mut chars = s.bytes();
    s.len() <= 128
        && chars.next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && chars.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn logical_unit(s: &str) -> bool {
    // Logical identity is not a physical filename; bound the fact stream separately.
    !s.contains(':') && !s.contains('\\')
        && !s.chars().any(char::is_control)
        && s.split('/').all(|p| !p.is_empty() && p != "." && p != "..")
}

fn scalar(ty: ScalarType) -> &'static str {
    match ty {
        ScalarType::Int => "int",
        ScalarType::Bool => "bool",
    }
}

// Host-only projection from the already validated closed scalar graph.
// Restrict to no locals, positional calls and integer parameter expressions.
fn scalar_body(f: &ScalarFn, functions: &[ScalarFn], id: &str) -> Option<String> {
    if !f.locals.is_empty() || f.return_type != ScalarType::Int ||
        f.param_types.iter().any(|t| *t != ScalarType::Int) {
        return None;
    }
    fn reads(e: &Raw, f: &ScalarFn, id: &str, out: &mut String, depth: usize,
             visited: &mut usize) -> Option<Vec<String>> {
        *visited += 1;
        if depth > 32 || *visited > 4096 || out.len() > 4 * 1024 * 1024 {
            return None;
        }
        match e {
            Raw::Literal(_) => Some(Vec::new()),
            Raw::Name(name) if f.params.contains(name) => {
                let key = format!("{id}#{name}@0");
                writeln!(out, r#"{{"kind":"ref","fn":"{id}","binding":"{key}","access":"read","line":0,"col":0,"guard":null}}"#).ok()?;
                Some(vec![key])
            }
            Raw::Add(a,b) | Raw::Sub(a,b) | Raw::Mul(a,b) => {
                let mut keys = reads(a,f,id,out,depth+1,visited)?;
                for key in reads(b,f,id,out,depth+1,visited)? {
                    if !keys.contains(&key) { keys.push(key); }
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
    let mut visited = 0;
    let dst = format!("{id}#return");
    if let Raw::Call(target, args) = &f.result {
        if f.params.contains(target) || matches!(target.as_str(), "And" | "Or" | "Xor") {
            return None;
        }
        let callee = functions.iter().find(|g| &g.name == target)?;
        if !identifier(&callee.name) || callee.return_type != ScalarType::Int ||
            callee.param_types.iter().any(|t| *t != ScalarType::Int) ||
            args.len() != callee.params.len() { return None; }
        let key = format!("{}/{}", callee.name, args.len());
        let mut metadata = Vec::new();
        for (i,arg) in args.iter().enumerate() {
            let keys = reads(arg,f,id,&mut out,0,&mut visited)?;
            let direct = matches!(arg,Raw::Name(_));
            for src in &keys {
                flow(&mut out,id,&format!("{key}#param{i}"),src,if direct {"PASSED_AS"} else {"PASSED_DERIVED"})?;
            }
            let quoted = keys.iter().map(|k| format!("\"{k}\"")).collect::<Vec<_>>().join(",");
            metadata.push(format!(r#"{{"reads":[{quoted}],"direct":{direct}}}"#));
        }
        writeln!(out,r#"{{"kind":"call","fn":"{id}","callee":"{key}","call_kind":"call","certainty":"EXACT","args":[{}],"line":0,"col":0,"guard":null}}"#,metadata.join(",")).ok()?;
        flow(&mut out,id,&dst,&format!("{key}#return"),"RETURNED_FROM")?;
    } else {
        for src in reads(&f.result,f,id,&mut out,0,&mut visited)? {
            flow(&mut out,id,&dst,&src,if matches!(&f.result,Raw::Name(_)) {"COPIED_FROM"} else {"DERIVED_FROM"})?;
        }
    }
    if out.len() > 4 * 1024 * 1024 { return None; }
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
    let functions = parse_linked_native(source, &[])?;
    linked_native::validate(&functions)?;
    let mut out = String::new();
    let digest = orescranelift::sha256::hex_digest(source.as_bytes());
    // Path admission excludes backslash and all JSON control characters.
    // Escape the remaining JSON delimiter without changing Unicode identity.
    let unit = unit.replace('"', "\\\"");
    writeln!(out,
        r#"{{"kind":"unit","schema":"atto-index-facts-v1","unit":"{unit}","source_sha256":"{digest}","compiler":"atto-source.cranelift","compiler_version":"cranelift-scalar-body-v1","compiler_git_sha":null,"outcome":"accepted","diagnostic":null,"precision":"none","lines":{}}}"#,
        source.lines().count()).map_err(|e| e.to_string())?;
    let mut identities = BTreeSet::new();
    for f in &functions {
        // The checked graph should already satisfy these invariants.
        // Independently defend the sidecar boundary against zip truncation
        // or duplicate lexical keys if that graph contract ever regresses.
        if f.params.len() != f.param_types.len() || f.params.len() > 1024 ||
            f.params.iter().collect::<BTreeSet<_>>().len() != f.params.len() ||
            !identifier(&f.name) || f.params.iter().any(|p| !identifier(p)) {
            return Err("unsupported scalar declaration identity".into());
        }
        let id = format!("{}/{}", f.name, f.params.len());
        if !identities.insert(id.clone()) {
            return Err("duplicate declaration identity".into());
        }
        let body = scalar_body(f, &functions, &id);
        let gap = if body.as_ref().is_some_and(|s| !s.is_empty()) {"body-profile-limited"} else {"body-not-exported"};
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
        if let Some(body) = body { out.push_str(&body); }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAIN: &str = "fnc increment(int input): int { return input + 1; }\nfnc twice(int input): int { return input + input; }\nfnc main(): int { return twice(increment(10)); }\n";

    #[test]
    fn portable_declaration_projection() {
        let text = emit(CHAIN, "src/scalar_chain.atto").unwrap();
        let rows: Vec<_> = text.lines().filter(|line| !line.contains(r#""kind":"ref""#) && !line.contains(r#""kind":"call""#) && !line.contains(r#""kind":"flow""#)).collect();
        assert_eq!(rows.len(), 6);
        assert!(rows[0].contains(r#""source_sha256":"0f1e58f6498709a43f27e086211ab9cf9290ea8b01ec2c7678326669c1472ea6""#));
        assert!(rows[0].contains(r#""compiler":"atto-source.cranelift""#));
        for (row, id) in [(1, "increment/1"), (3, "twice/1"), (5, "main/0")] {
            assert!(rows[row].contains(&format!(r#""id":"{id}""#)));
            assert!(rows[row].contains(r#""coverage":"partial""#));
            assert!(rows[row].contains(r#""ret":"int""#));
        }
        for (row, id) in [(2, "increment/1#input@0"), (4, "twice/1#input@0")] {
            assert!(rows[row].contains(&format!(r#""id":"{id}""#)));
            assert!(rows[row].contains(r#""type":"int","mutable":false,"role":"param","param_index":0"#));
        }
        assert_eq!(text, emit(CHAIN, "src/scalar_chain.atto").unwrap());
    }

    #[test]
    fn exact_scalar_body_order() {
        let source = "fnc subtract(int a, int b): int { return a - b; }\nfnc relay(int x, int y): int { return subtract(y, x + y + x); }\nfnc main(): int { return relay(3, 8); }\n";
        let text = emit(source,"body.atto").unwrap();
        let body: Vec<_> = text.lines().filter(|s| s.contains(r#""kind":"ref""#)||s.contains(r#""kind":"call""#)||s.contains(r#""kind":"flow""#)).collect();
        assert_eq!(body.len(),15);
        assert!(body.iter().any(|s| s.contains(r#""fn":"relay/2","callee":"subtract/2","call_kind":"call","certainty":"EXACT","args":[{"reads":["relay/2#y@0"],"direct":true},{"reads":["relay/2#x@0","relay/2#y@0"],"direct":false}]"#)));
        assert_eq!(body.iter().filter(|s| s.contains(r#""kind":"ref","fn":"relay/2""#)).count(),4);
        assert!(body.iter().any(|s| s.contains(r#""dst":"relay/2#return","src":"subtract/2#return","rel":"RETURNED_FROM""#)));
        let nested=emit(CHAIN,"chain.atto").unwrap();
        assert!(!nested.lines().any(|s| s.contains(r#""fn":"main/0""#) && !s.contains(r#""kind":"binding""#)));
    }

    #[test]
    fn bool_and_ordered_parameters_and_rejected_body() {
        let source = "fnc identity(bool flag, int number): bool { return flag; } fnc main(): int { return 0; }";
        let text = emit(source, "main.atto").unwrap();
        assert!(text.contains(r#""qname":"identity","arity":2,"owner":"top","ret":"bool""#));
        assert!(text.contains(r#""name":"flag","type":"bool","mutable":false,"role":"param","param_index":0"#));
        assert!(text.contains(r#""name":"number","type":"int","mutable":false,"role":"param","param_index":1"#));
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
        for unit in ["src/é.atto", "src/模块.atto", "src/a b.atto", "src/a\"b.atto"] {
            let result = emit(CHAIN, unit).unwrap();
            assert!(result.lines().next().unwrap().contains(&format!("\"unit\":\"{}\"", unit.replace('"', "\\\""))));
        }
        assert!(logical_unit(&format!("{}.atto", "é".repeat(509))));
        assert!(logical_unit(&format!("{}.atto", "é".repeat(510))));
        assert!(logical_unit(&"x".repeat(4096)));
        assert!(logical_unit("src/日本語/😀 a\"b"));
        assert!(emit(CHAIN, "main.ores").is_ok());
        assert!(emit(CHAIN, "src/no_suffix").is_ok());
        for unit in ["../main.atto", "/main.atto", "src//main.atto", "src/a:b.atto", "a\\b.atto", "", "src/.", "src/..", "src/a\u{0085}b"] {
            assert!(emit(CHAIN, unit).is_err(), "{unit}");
        }
    }
}
