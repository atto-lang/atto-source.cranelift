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

// Portable v1 uses the same scalar status/out calling convention, but a
// distinct common ABI name. The zero-argument profile is deliberately narrow.
pub fn compile_portable(
    input: &str,
    package: &str,
    version: &str,
    namespace: &str,
    symbol: &str,
) -> Result<Vec<u8>, String> {
    let export = portable_symbol(package, version, namespace, symbol)?;
    compile_selected(input, namespace, symbol, 0, Some(&export))
}

// Shared provider and consumer symbol identity; retain the existing encoding.
pub(crate) fn portable_symbol(
    package: &str,
    version: &str,
    namespace: &str,
    symbol: &str,
) -> Result<String, String> {
    let legacy = qualified_symbol(package, version, namespace, symbol, 0)?;
    Ok(legacy
        .strip_suffix("_i64a0")
        .ok_or_else(|| deny("ABI suffix"))?
        .to_owned()
        + "_portable_i64a0")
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
    // The one call an integer expression needs. A comma is only its separator;
    // `closed` below still decides what the parsed expression may contain.
    let plain = expr.replace("Integer.div_trunc(", "(");
    let calls = plain.len() != expr.len();
    if expr.is_empty()
        || expr.len() > 1024
        || !plain
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_+*/() -".contains(&b) || (calls && b == b','))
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
/// First bytes of a relocatable object for the host the tests run on.
#[cfg(test)]
pub(crate) const NATIVE_OBJECT_MAGIC: &[u8] = if cfg!(target_os = "macos") {
    b"\xcf\xfa\xed\xfe" // 64-bit Mach-O
} else {
    b"\x7fELF"
};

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
    fn portable_provider_native_object() {
        let source =
            "namespace billing;\npub fnc value(): int { return Integer.div_trunc(42, 3); }\n";
        let portable = compile_portable(source, "pkg", "1.0.0", "billing", "value").unwrap();
        let legacy = compile_qualified(source, "pkg", "1.0.0", "billing", "value", 0).unwrap();
        assert_ne!(portable, legacy);
        assert!(portable.starts_with(NATIVE_OBJECT_MAGIC));
        assert_eq!(
            portable,
            compile_portable(source, "pkg", "1.0.0", "billing", "value").unwrap()
        );
        assert!(
            compile_portable(
                &source.replace("pub fnc", "fnc"),
                "pkg",
                "1.0.0",
                "billing",
                "value"
            )
            .is_err()
        );
        assert!(
            compile_portable(
                &source.replace("()", "(int x)"),
                "pkg",
                "1.0.0",
                "billing",
                "value"
            )
            .is_err()
        );
        println!("CLIF_PORTABLE_PROVIDER_OBJECT_PASS");
    }
    // Opt-in: cargo test portable_provider_native_status -- --ignored --nocapture
    // This links the production compiler's emitted object; no replacement code.
    #[test]
    #[ignore = "requires native Linux clang and executable host"]
    fn portable_provider_native_status() {
        use std::{
            fs,
            process::Command,
            time::{SystemTime, UNIX_EPOCH},
        };
        let dir = std::env::temp_dir().join(format!(
            "atto-provider-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let clang = std::env::var_os("CLANG").unwrap_or_else(|| "clang".into());
        // Vendored, byte-identical projection of conformance PR #1739.
        // No network dependency or new parser crate in the compiler tests.
        let fixture = include_str!("../verification/foreign-source/portable-checked-scalar-v1.tsv");
        let mut rows = fixture.lines();
        assert_eq!(rows.next(), Some("# atto.portable-checked-scalar.v1"));
        assert_eq!(
            rows.next(),
            Some("# source JSON git blob: 2cf341a159d9873ab48d032b6954038256b5ed90")
        );
        assert_eq!(rows.next(), Some("id\texpression\tstatus\tvalue"));
        let mut cases = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut counts = [0usize; 3];
        for (index, row) in rows.enumerate() {
            let fields: Vec<_> = row.split('\t').collect();
            assert_eq!(fields.len(), 4, "malformed fixture row {index}");
            assert_eq!(fields[0], format!("scalar-{:02}", index + 1));
            let expr = fields[1];
            assert!(
                !expr.is_empty()
                    && expr.len() <= 1024
                    && expr
                        .bytes()
                        .all(|b| b.is_ascii_digit() || b" +-*/()".contains(&b))
            );
            assert!(seen.insert(expr), "duplicate expression");
            let status: i32 = fields[2].parse().expect("canonical status");
            assert!((0..=2).contains(&status));
            let value: i64 = if status == 0 {
                fields[3].parse().expect("canonical signed value")
            } else {
                assert_eq!(fields[3], "-");
                0
            };
            counts[status as usize] += 1;
            cases.push((expr, status, value));
        }
        assert_eq!(counts, [6, 7, 3]);
        assert_eq!(cases.len(), 16);
        let name = qualified_symbol("pkg", "1.0.0", "billing", "value", 0)
            .unwrap()
            .strip_suffix("_i64a0")
            .unwrap()
            .to_owned()
            + "_portable_i64a0";
        let mut checks = 0;
        for (index, (expr, status, value)) in cases.iter().enumerate() {
            // The shared rows write truncating division as `/`. Atto spells it
            // `Integer.div_trunc`; `/` on two integers gives a double.
            let atto = match *expr {
                "(0-7)/3" => "Integer.div_trunc((0-7), 3)",
                "(0-9223372036854775807-1)/(0-1)" => {
                    "Integer.div_trunc((0-9223372036854775807-1), (0-1))"
                }
                "1/0" => "Integer.div_trunc(1, 0)",
                "0/0" => "Integer.div_trunc(0, 0)",
                "(9223372036854775807+1)/0" => "Integer.div_trunc((9223372036854775807+1), 0)",
                "(1/0)+(9223372036854775807+1)" => {
                    "(Integer.div_trunc(1, 0))+(9223372036854775807+1)"
                }
                "(9223372036854775807+1)+(1/0)" => {
                    "(9223372036854775807+1)+(Integer.div_trunc(1, 0))"
                }
                other => other,
            };
            let src = format!("namespace billing;\npub fnc value(): int {{ return {atto}; }}\n");
            let object = compile_portable(&src, "pkg", "1.0.0", "billing", "value").unwrap();
            let obj = dir.join("guest.o");
            let c = dir.join("observer.c");
            let exe = dir.join("observer");
            assert!(object.starts_with(NATIVE_OBJECT_MAGIC));
            fs::write(&obj, object).unwrap();
            // Vary every reserved ABI argument and the output pre-state.
            // A failed invocation must preserve output AND neighboring canaries.
            let observer = format!(
                r#"
#include <stdint.h>
#include <inttypes.h>
extern int32_t {name}(int64_t,int64_t,int64_t,int64_t,int64_t*);
int main(void) {{
    const int64_t initial[] = {{0, INT64_MIN, INT64_MAX}};
    for (int i=0;i<3;i++) {{
        int64_t slots[3] = {{INT64_C(123456789), initial[i], INT64_C(987654321)}};
        int32_t actual = {name}(i,-i,INT64_MIN,INT64_MAX,&slots[1]);
        if (actual != {status}) return 1;
        if (slots[0] != INT64_C(123456789) || slots[2] != INT64_C(987654321)) return 2;
        if (slots[1] != ({status} == 0 ? (int64_t)UINT64_C({bits}) : initial[i])) return 3;
    }}
    return 0;
}}
"#,
                bits = *value as u64
            );
            fs::write(&c, observer).unwrap();
            for opt in ["-O0", "-O2"] {
                let build = Command::new(&clang)
                    .arg(opt)
                    .arg(&obj)
                    .arg(&c)
                    .arg("-o")
                    .arg(&exe)
                    .output()
                    .expect("native clang invocation");
                assert!(
                    build.status.success(),
                    "case {index} {expr} {opt}: {}",
                    String::from_utf8_lossy(&build.stderr)
                );
                let run = Command::new(&exe)
                    .output()
                    .expect("native provider invocation");
                assert!(
                    run.status.success(),
                    "case {index} {expr} {opt}: {:?}",
                    run.status
                );
                checks += 3;
            }
        }
        assert_eq!(checks, 96);
        println!(
            "CLIF_PORTABLE_PROVIDER_NATIVE_STATUS_PASS cases=16 observer_configurations=2 checks={checks}"
        );
    }
    #[test]
    fn checked_division_provider_admission() {
        let source = "namespace billing;\npub fnc value(int x, int y): int { return Integer.div_trunc(x, y); }\n";
        let object = compile_qualified(source, "pkg", "1.0.0", "billing", "value", 2).unwrap();
        assert!(object.starts_with(NATIVE_OBJECT_MAGIC));
        assert_eq!(
            object,
            compile_qualified(source, "pkg", "1.0.0", "billing", "value", 2).unwrap()
        );
        for expression in [
            "x//y",
            "x/*y*/",
            "x*/y",
            "Integer.div_trunc(x, y); return 0",
            "x/y",
            "Integer.div_trunc(x, z)",
            "Integer.div_trunc(x, )",
            "Integer.div_trunc(x, y), 1",
            "Integer.rem(x, y)",
            "Integer.div_trunc(Integer.rem(x, y), y)",
        ] {
            let invalid = source.replace("Integer.div_trunc(x, y)", expression);
            assert_ne!(invalid, source, "{expression}");
            assert!(
                compile_qualified(&invalid, "pkg", "1.0.0", "billing", "value", 2).is_err(),
                "{expression}"
            );
        }
        println!("QUALIFIED_DIVISION_ADMISSION_PASS negatives=10");
    }
    #[test]
    fn exact_admission_and_native_object() {
        let src = "namespace billing;\npub fnc function0(): int { return 42; }\n";
        let bytes = compile(src, "billing", "function0").unwrap();
        assert!(bytes.starts_with(NATIVE_OBJECT_MAGIC));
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
