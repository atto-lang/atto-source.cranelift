//! Opt-in identity forwarding for the closed typed scalar AOT lane.
use super::*;
use std::collections::HashSet;

// Preserve the lexical order and original expression of every actual.
// Named actuals at this site are left alone: their labels belong to the
// wrapper declaration, not necessarily the target's formal names.
fn rewrite(expr: &mut Raw, targets: &HashMap<String, String>, count: &mut usize) {
    match expr {
        Raw::Call(name, args) => {
            for arg in args.iter_mut() {
                rewrite(arg, targets, count);
            }
            if !args.iter().any(|a| matches!(a, Raw::NamedActual(..)))
                && let Some(target) = targets.get(name)
            {
                *name = target.clone();
                *count += 1;
            }
        }
        Raw::Not(a) | Raw::NamedActual(_, a) | Raw::Typed(_, a) | Raw::Cover(_, a) => {
            rewrite(a, targets, count)
        }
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
            rewrite(a, targets, count);
            rewrite(b, targets, count);
        }
        Raw::If(c, y, n) | Raw::ReplaceLiteral(c, y, n) => {
            rewrite(c, targets, count);
            rewrite(y, targets, count);
            rewrite(n, targets, count);
        }
        Raw::Tuple(values) => {
            for v in values {
                rewrite(v, targets, count);
            }
        }
        Raw::TuplePattern(values, _, body) => {
            for v in values {
                rewrite(v, targets, count);
            }
            rewrite(body, targets, count);
        }
        Raw::Name(_) | Raw::Literal(_) | Raw::Bool(_) | Raw::Text(_) => {}
    }
}
fn elide(program: &mut [ScalarFn]) -> Result<usize, String> {
    let edges = validate_direct_calls(program)?;
    if program.iter().any(|f| f.name == NAMED_STAGE) {
        return Err("E_LINK_AOT_NAMED_STAGE_UNSUPPORTED".into());
    }
    let leaves: HashSet<&str> = program
        .iter()
        .zip(&edges)
        .filter(|(_, e)| e.is_empty())
        .map(|(f, _)| f.name.as_str())
        .collect();
    let mut targets = HashMap::new();
    for f in program.iter() {
        if f.public
            || f.name == "main"
            || !f.locals.is_empty()
            || f.return_type != ScalarType::Int
            || f.param_types.iter().any(|ty| *ty != ScalarType::Int)
        {
            continue;
        }
        let Raw::Call(name, args) = &f.result else {
            continue;
        };
        // Do not retarget to contextual Boolean intrinsic spellings: their
        // lexical shadow admission differs from an ordinary function name.
        if !leaves.contains(name.as_str()) || matches!(name.as_str(), "main" | "And" | "Or" | "Xor")
        {
            continue;
        }
        let Some(target) = program.iter().find(|t| t.name == *name) else {
            continue;
        };
        if target.param_types != f.param_types
            || target.return_type != f.return_type
            || args.len() != f.params.len()
        {
            continue;
        }
        if args
            .iter()
            .zip(&f.params)
            .all(|(a, p)| matches!(a,Raw::Name(n) if n==p))
        {
            targets.insert(f.name.clone(), name.clone());
        }
    }
    let mut count = 0;
    for f in program.iter_mut() {
        for (_, v) in &mut f.locals {
            rewrite(v, &targets, &mut count);
        }
        rewrite(&mut f.result, &targets, &mut count);
    }
    validate_direct_calls(program)?;
    Ok(count)
}

/// Compile the closed scalar source into the existing native object ABI.
/// When enabled, remove eligible identity wrapper call edges only.
/// No cache publication, frame/symbol removal, default CLI change or JIT.
pub fn compile_identity_wrappers(source: &str, enabled: bool) -> Result<(Vec<u8>, usize), String> {
    let mut program = crate::functional_pipelines::parse_linked_native(source, &[])?;
    let count = if enabled { elide(&mut program)? } else { 0 };
    Ok((super::closed_object::emit_closed_object(&program)?, count))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(source: &str) -> Vec<ScalarFn> {
        crate::functional_pipelines::parse_linked_native(source, &[]).unwrap()
    }
    const PREFIX: &str =
        "fnc target(int a,int b):int{return a-b;} fnc wrap(int x,int y):int{return target(x,y);}";
    #[test]
    fn rewrite_traverses_new_expression_children_without_touching_text() {
        let call = || Raw::Call("wrap".into(), vec![Raw::Literal(42)]);
        let mut expr = Raw::ReplaceLiteral(
            Box::new(Raw::Text("wrap".into())),
            Box::new(Raw::Typed(ScalarType::Int, Box::new(call()))),
            Box::new(call()),
        );
        let targets = HashMap::from([("wrap".to_owned(), "target".to_owned())]);
        let mut count = 0;
        rewrite(&mut expr, &targets, &mut count);
        assert_eq!(count, 2);
        let Raw::ReplaceLiteral(value, needle, replacement) = expr else {
            panic!("shape changed")
        };
        assert!(matches!(*value, Raw::Text(ref text) if text == "wrap"));
        assert!(
            matches!(*needle, Raw::Typed(ScalarType::Int, inner) if matches!(*inner, Raw::Call(ref name, _) if name == "target"))
        );
        assert!(matches!(*replacement, Raw::Call(ref name, _) if name == "target"));
    }
    #[test]
    fn identity_wrapper_edges_and_named_call_barrier() {
        let mut p = parse(&format!(
            "{PREFIX} pub fnc main():int{{return wrap(44,2)+wrap(y:2,x:44);}}"
        ));
        let before = validate_direct_calls(&p).unwrap();
        assert_eq!(before[2], vec!["wrap", "wrap"]);
        assert_eq!(elide(&mut p).unwrap(), 1);
        let after = validate_direct_calls(&p).unwrap();
        assert_eq!(after[2], vec!["target", "wrap"]);
        assert_eq!(elide(&mut p).unwrap(), 0);
        assert_eq!(p.len(), 3);
    }
    #[test]
    fn wrapper_exclusions_and_original_graph_validation() {
        for wrapper in [
            "fnc wrap(int x,int y):int{return target(y,x);}",
            "fnc wrap(int x,int y):int{return target(x,x);}",
            "fnc wrap(int x,int y):int{return target(x,0);}",
            "fnc wrap(int x,int y):int{val int z=1;return target(x,y);}",
            "pub fnc wrap(int x,int y):int{return target(x,y);}",
        ] {
            let mut p = parse(&format!(
                "fnc target(int a,int b):int{{return a-b;}} {wrapper} pub fnc main():int{{return wrap(44,2);}}"
            ));
            let before = p.clone();
            assert_eq!(elide(&mut p).unwrap(), 0);
            assert!(p == before);
        }
        let cyclic = "fnc target(int a,int b):int{return wrap(a,b);} fnc wrap(int x,int y):int{return target(x,y);} pub fnc main():int{return wrap(44,2);}";
        let mut p = parse(cyclic);
        let before = p.clone();
        assert!(elide(&mut p).is_err());
        assert!(p == before);
    }
    #[test]
    fn wrapper_native_differential() {
        for (body, count, expected) in [
            ("wrap(44,2)", 1, Some(42)),
            ("wrap(9223372036854775807,0)", 1, Some(i64::MAX)),
            ("wrap(9223372036854775807,-1)", 1, None),
            ("wrap(0,target(9223372036854775807,-1))", 1, None),
            ("wrap(y:2,x:44)", 0, Some(42)),
        ] {
            let source = format!("{PREFIX} pub fnc main():int{{return {body};}}");
            let baseline = parse(&source);
            let mut optimized = baseline.clone();
            assert_eq!(elide(&mut optimized).unwrap(), count);
            let a = super::super::compile(&baseline).unwrap().run(&[]);
            let b = super::super::compile(&optimized).unwrap().run(&[]);
            assert_eq!(a, b);
            match expected {
                Some(v) => assert_eq!(a, Ok(v)),
                None => assert!(a.is_err()),
            }
            for enabled in [false, true] {
                let (object, n) = compile_identity_wrappers(&source, enabled).unwrap();
                assert!(object.starts_with(b"\x7fELF"));
                assert_eq!(n, if enabled { count } else { 0 });
                // Independently link and run the actual AOT status/output ABI.
                let work = std::env::temp_dir().join(format!(
                    "atto-wrapper-aot-{}-{}-{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_nanos(),
                    enabled
                ));
                std::fs::create_dir(&work).unwrap();
                struct Cleanup(std::path::PathBuf);
                impl Drop for Cleanup {
                    fn drop(&mut self) {
                        let _ = std::fs::remove_dir_all(&self.0);
                    }
                }
                let _cleanup = Cleanup(work.clone());
                std::fs::write(work.join("guest.o"), object).unwrap();
                let check = match expected {
                    Some(v) => format!("assert(status==0); assert(out==({}LL));", v),
                    None => "assert(status==1); assert(out==123);".to_string(),
                };
                let driver = format!(
                    "#include <stdint.h>\n#include <assert.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void){{int64_t out=123; int32_t status=oreslang_scalar_entry(0,0,0,0,&out); {check} return 0;}}\n"
                );
                std::fs::write(work.join("driver.c"), driver).unwrap();
                assert!(
                    std::process::Command::new("cc")
                        .current_dir(&work)
                        .args([
                            "-Wall", "-Wextra", "-Werror", "driver.c", "guest.o", "-o", "guest"
                        ])
                        .status()
                        .unwrap()
                        .success()
                );
                assert!(
                    std::process::Command::new(work.join("guest"))
                        .status()
                        .unwrap()
                        .success()
                );
            }
        }
    }
}
