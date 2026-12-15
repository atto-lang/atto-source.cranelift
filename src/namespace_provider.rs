// Closed scalar trusted-host provider adapter; not a general namespace linker.
// Caller authenticates the complete inventory and explicitly selects a symbol.
fn ident(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .enumerate()
            .all(|(i, c)| c.is_ascii_alphabetic() || c == b'_' || (i > 0 && c.is_ascii_digit()))
}
fn deny(reason: &str) -> String {
    format!("E_NAMESPACE_PROFILE: {reason}")
}
#[cfg(test)]
fn compile(input: &str, namespace: &str, symbol: &str) -> Result<Vec<u8>, String> {
    compile_arity(input, namespace, symbol, 0)
}
pub fn compile_arity(
    input: &str,
    namespace: &str,
    symbol: &str,
    arity: usize,
) -> Result<Vec<u8>, String> {
    compile_selected(input, namespace, symbol, arity, None)
}

// Versioned ABI symbol, with reversible hex fields and separators outside
// the hex alphabet. Body digest intentionally absent for compatible updates.
// The caller must authenticate package provenance, target and artifact digest.
pub(crate) fn qualified_symbol(
    package: &str,
    version: &str,
    namespace: &str,
    symbol: &str,
    arity: usize,
) -> Result<String, String> {
    if !ident(package)
        || !ident(namespace)
        || !ident(symbol)
        || symbol == "main"
        || version.is_empty()
        || version.len() > 64
        || !version
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-+".contains(&c))
        || arity > 4
    {
        return Err(deny("invalid qualified provider identity"));
    }
    use std::fmt::Write;
    let mut out = String::from("atto_pkg_v1");
    for field in [package, version, namespace, symbol] {
        out.push('_');
        for byte in field.bytes() {
            write!(&mut out, "{byte:02x}").map_err(|e| e.to_string())?;
        }
    }
    write!(&mut out, "_i64a{arity}").map_err(|e| e.to_string())?;
    Ok(out)
}

// Separate versioned ABI tag; the admitted zero-argument signed scalar
// lowering already returns 0/1/2 and commits output only on success.
pub(crate) fn portable_symbol(package:&str,version:&str,namespace:&str,symbol:&str)->Result<String,String>{
    let name=qualified_symbol(package,version,namespace,symbol,0)?;
    let stem=name.strip_suffix("_i64a0").ok_or_else(||deny("unexpected symbol encoding"))?;
    Ok(format!("{stem}_portable_i64a0"))
}
pub fn compile_portable(input:&str,package:&str,version:&str,namespace:&str,symbol:&str)->Result<Vec<u8>,String>{
    let name=portable_symbol(package,version,namespace,symbol)?;
    compile_selected(input,namespace,symbol,0,Some(&name))
}

pub fn compile_qualified(
    input: &str,
    package: &str,
    version: &str,
    namespace: &str,
    symbol: &str,
    arity: usize,
) -> Result<Vec<u8>, String> {
    let export = qualified_symbol(package, version, namespace, symbol, arity)?;
    compile_selected(input, namespace, symbol, arity, Some(&export))
}

fn compile_selected(
    input: &str,
    namespace: &str,
    symbol: &str,
    arity: usize,
    export: Option<&str>,
) -> Result<Vec<u8>, String> {
    if input.len() > 4096
        || input.contains('\0')
        || !ident(namespace)
        || !ident(symbol)
        || symbol == "main"
    {
        return Err(deny("source or identifier budget"));
    }
    let header = format!("namespace {namespace};\npub fnc {symbol}(");
    let rest = input
        .strip_prefix(&header)
        .ok_or_else(|| deny("explicit public provider required"))?;
    let (params, tail) = rest.split_once(')').ok_or_else(|| deny("signature"))?;
    let count = if params.is_empty() {
        0
    } else {
        params.split(", ").count()
    };
    if count != arity || count > 4 {
        return Err("E_NAMESPACE_ARITY: incompatible selected call".into());
    }
    let mut names = std::collections::HashSet::new();
    if count > 0 {
        for p in params.split(", ") {
            let name = p
                .strip_prefix("int ")
                .ok_or_else(|| deny("exact integer parameters required"))?;
            if !ident(name) || !names.insert(name) {
                return Err(deny("invalid parameter"));
            }
        }
    }
    let expr = tail
        .strip_prefix(": int { return ")
        .and_then(|s| s.strip_suffix("; }\n"))
        .ok_or_else(|| deny("closed expression body required"))?;
    if expr.is_empty()
        || expr.len() > 1024
        || !expr
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_+*/() -".contains(&b))
        || expr.contains("//")
        || expr.contains("/*")
        || expr.contains("*/")
    {
        return Err(deny("closed integer expression required"));
    }
    let source =
        format!("use namespace {namespace};\npub fnc main({params}): int {{ return {expr}; }}\n");
    let program = crate::frontend::parse(&source)?;
    if program.parameters.len() != arity
        || !program.locals.is_empty()
        || !program.trace_steps.is_empty()
    {
        return Err(deny("unexpected scalar shape"));
    }
    fn closed(e: &crate::frontend::Expr, depth: usize, budget: &mut usize, arity: usize) -> bool {
        use crate::frontend::Expr::*;
        *budget += 1;
        if depth > 32 || *budget > 256 {
            return false;
        }
        match e {
            Literal(_) => true,
            Param(i) => *i < arity,
            Neg(x) => closed(x, depth + 1, budget, arity),
            Add(a, b) | Sub(a, b) | Mul(a, b) | Div(a, b) => {
                closed(a, depth + 1, budget, arity) && closed(b, depth + 1, budget, arity)
            }
            _ => false,
        }
    }
    if !closed(&program.result, 0, &mut 0, arity) {
        return Err(deny("closed integer expression required"));
    }
    match export {
        Some(name) => crate::backend::emit_qualified_provider(&program, name),
        None => crate::backend::emit_object(&program),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qualified_identity_and_object() {
        use std::collections::BTreeSet;
        let mut names = BTreeSet::new();
        for package in ["a", "a_b", "ab"] {
            for version in ["1.0.0", "2.0.0", "1.0.0+build"] {
                for ns in ["billing", "billing_x"] {
                    for symbol in ["value", "value_x"] {
                        for arity in 0..=4 {
                            assert!(names.insert(
                                qualified_symbol(package, version, ns, symbol, arity).unwrap()
                            ));
                        }
                    }
                }
            }
        }
        assert_eq!(names.len(), 180);
        for (p, v) in [("", "1"), ("a/b", "1"), ("a", ""), ("a", "1_2")] {
            assert!(qualified_symbol(p, v, "billing", "value", 0).is_err());
        }
        let src = "namespace billing;\npub fnc value(): int { return 42; }\n";
        let a = compile_qualified(src, "pkg", "1.0.0", "billing", "value", 0).unwrap();
        let b = compile_qualified(src, "pkg", "2.0.0", "billing", "value", 0).unwrap();
        assert_ne!(a, b);
        assert_eq!(
            a,
            compile_qualified(src, "pkg", "1.0.0", "billing", "value", 0).unwrap()
        );
        assert!(compile_qualified(src, "pkg", "1.0.0", "billing", "value", 1).is_err());
        assert!(
            compile_qualified(
                &src.replace("pub fnc", "fnc"),
                "pkg",
                "1.0.0",
                "billing",
                "value",
                0
            )
            .is_err()
        );
        println!("QUALIFIED_PROVIDER_IDENTITY_PASS names=180");
    }
    #[test]
    fn checked_division_provider_admission() {
        let source = "namespace billing;\npub fnc value(int x, int y): int { return x/y; }\n";
        let object = compile_qualified(source, "pkg", "1.0.0", "billing", "value", 2).unwrap();
        assert!(object.starts_with(b"\x7fELF"));
        assert_eq!(
            object,
            compile_qualified(source, "pkg", "1.0.0", "billing", "value", 2).unwrap()
        );
        for expression in ["x//y", "x/*y*/", "x*/y", "x/y; return 0", "x/z", "x/"] {
            let invalid = source.replace("x/y", expression);
            assert!(
                compile_qualified(&invalid, "pkg", "1.0.0", "billing", "value", 2).is_err(),
                "{expression}"
            );
        }
        println!("QUALIFIED_DIVISION_ADMISSION_PASS negatives=6");
    }
    #[test]
    fn portable_checked_division_admission() {
        let source = "namespace billing;\npub fnc value(): int { return 1/0; }\n";
        let bytes = compile_portable(source, "pkg", "2.0.0", "billing", "value").unwrap();
        assert!(bytes.starts_with(b"\x7fELF"));
        assert_eq!(bytes, compile_portable(source, "pkg", "2.0.0", "billing", "value").unwrap());
        for bad in ["1//0", "1/*0*/", "1*/0", "1/", "1/z", "1/0; return 0"] {
            assert!(compile_portable(&source.replace("1/0", bad), "pkg", "2.0.0", "billing", "value").is_err());
        }
        println!("PORTABLE_DIVISION_ADMISSION_PASS");
    }
    #[test]
    fn exact_admission_and_native_object() {
        let src = "namespace billing;\npub fnc function0(): int { return 42; }\n";
        let bytes = compile(src, "billing", "function0").unwrap();
        assert!(bytes.starts_with(b"\x7fELF"));
        assert_eq!(bytes, compile(src, "billing", "function0").unwrap());
        assert!(
            compile(src, "identity", "function0")
                .unwrap_err()
                .starts_with("E_NAMESPACE_PROFILE:")
        );
        assert!(compile(&src.replace("pub fnc", "fnc"), "billing", "function0").is_err());
        assert!(
            compile(
                &src.replace("()", "(int x)").replace("42", "x"),
                "billing",
                "function0"
            )
            .unwrap_err()
            .starts_with("E_NAMESPACE_ARITY:")
        );
        assert!(
            compile(
                &src.replace("42", "9999999999999999999"),
                "billing",
                "function0"
            )
            .is_err()
        );
        assert!(
            compile(
                &src.replace("42", "42; } fnc main(): int { return 0"),
                "billing",
                "function0"
            )
            .is_err()
        );
    }
}
