// CLI JIT lane and its existing regression tests; not linked into the normal host AOT library.
use crate::backend::Compiled;
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{Linkage, default_libcall_names};
#[path = "linked_text_runtime.rs"]
mod text_runtime;

const TEXT_CONCAT: &str = "atto_link_text_concat";
const TEXT_REPLACE: &str = "atto_link_text_replace_literal";

/// Complete graph validation precedes IR emission, including *dormant*
/// helpers; rejected sources never allocate executable code or print CLIF.
pub fn validate(program: &[ScalarFn]) -> Result<(), String> {
    validate_direct_calls(program).map(|_| ())
}

struct Prepared {
    module: JITModule,
    contexts: Vec<(FuncId, cranelift_codegen::Context)>,
    entry: FuncId,
    clif: String,
    text_literals: Option<Vec<String>>,
}

fn prepare(program: &[ScalarFn]) -> Result<Prepared, String> {
    let (_, uses_text) =
        validate_linked_graph(program, false, crate::functional_pipelines::LINKED_MAX_ARITY)?;
    let mut jit = JITBuilder::new(default_libcall_names()).map_err(|e| e.to_string())?;
    if uses_text {
        jit.symbol(TEXT_CONCAT, text_runtime::concat as *const u8);
        jit.symbol(TEXT_REPLACE, text_runtime::replace as *const u8);
    }
    let mut module = JITModule::new(jit);
    let mut text_literals = TextLiterals::default();
    let text_imports = if uses_text {
        let mut declare = |name, arity| {
            let mut sig = module.make_signature();
            sig.params.resize(arity, AbiParam::new(types::I64));
            sig.returns.push(AbiParam::new(types::I64));
            module
                .declare_function(name, Linkage::Import, &sig)
                .map_err(|e| e.to_string())
        };
        Some(TextImports {
            concat: declare(TEXT_CONCAT, 2)?,
            replace: declare(TEXT_REPLACE, 3)?,
        })
    } else {
        None
    };
    let mut ids = HashMap::new();
    let mut signatures = HashMap::new();
    for (index, function) in program.iter().enumerate() {
        let is_entry = function.name == "main";
        let sig = signature(
            &module,
            if is_entry {
                None
            } else {
                Some(function.params.len() + if function.name == NAMED_STAGE { 1 } else { 0 })
            },
        );
        let symbol = if is_entry {
            "atto_link_entry".to_owned()
        } else {
            format!("atto_link_helper_{index}")
        };
        let id = module
            .declare_function(&symbol, Linkage::Local, &sig)
            .map_err(|e| format!("E_LINK_DECLARE {e}"))?;
        ids.insert(function.name.clone(), id);
        signatures.insert(function.name.clone(), sig);
    }
    let entry = *ids.get("main").ok_or("E_LINK_MAIN_REQUIRED")?;
    let mut contexts = Vec::with_capacity(program.len());
    let mut clif = String::new();

    for function in program {
        let id = ids[&function.name];
        let text = text_imports
            .as_ref()
            .map(|imports| (imports, &mut text_literals));
        let ctx = prepare_function(&mut module, program, function, &ids, &signatures, text)?;
        clif.push_str(&format!("; linked function {}\n", function.name));
        clif.push_str(&ctx.func.display().to_string());
        clif.push('\n');
        contexts.push((id, ctx));
    }
    Ok(Prepared {
        module,
        contexts,
        entry,
        clif,
        text_literals: uses_text.then_some(text_literals.values),
    })
}

/// IR-only inspection: never define or finalize executable JIT allocations.
pub fn render_ir(program: &[ScalarFn]) -> Result<String, String> {
    Ok(prepare(program)?.clif)
}

pub struct LinkedCompiled {
    executable: Compiled,
    text_literals: Option<Vec<String>>,
}

impl LinkedCompiled {
    pub fn run(&self, args: &[i64]) -> Result<i64, String> {
        match &self.text_literals {
            Some(literals) => text_runtime::run(literals, || self.executable.run(args)),
            None => self.executable.run(args),
        }
    }
}

pub fn compile(program: &[ScalarFn]) -> Result<LinkedCompiled, String> {
    let Prepared {
        mut module,
        contexts,
        entry,
        clif: _clif,
        text_literals,
    } = prepare(program)?;
    for (id, mut context) in contexts {
        module
            .define_function(id, &mut context)
            .map_err(|e| format!("E_LINK_NATIVE_DEFINE {e}"))?;
        module.clear_context(&mut context);
    }
    module
        .finalize_definitions()
        .map_err(|e| format!("E_LINK_NATIVE_FINALIZE {e}"))?;
    let executable = Compiled {
        module,
        id: entry,
        arity: 0,
        #[cfg(test)]
        clif: _clif,
    };
    Ok(LinkedCompiled {
        executable,
        text_literals,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functional_pipelines::{LinkedImportKind, LinkedUnit, parse_linked_native};

    fn two_unit(source: &str, helper: &str) -> Vec<ScalarFn> {
        parse_linked_native(source, &[LinkedUnit {
            kind: LinkedImportKind::Function,
            exported_name: "twice".into(),
            local_name: "twice".into(),
            expected_namespace: None,
            compiler_owned: false,
            imports: Vec::new(),
            source_identity: None,
            scope: None,
            importer_scope: None,
            package: None,
            importer_package: None,
            source: helper.into(),
        }])
            .expect("parse declared helper graph")
    }

    #[test]
    fn exhaustive_three_helper_graph_matches_independent_oracle() {
        fn value(edges: u16, node: usize, path: u8) -> Option<i64> {
            let bit = 1u8 << node;
            if path & bit != 0 {
                return None;
            }
            let mut total = (node + 1) as i64;
            for callee in 0..3 {
                if edges & (1 << (node * 3 + callee)) != 0 {
                    total += value(edges, callee, path | bit)?;
                }
            }
            Some(total)
        }

        let mut accepted = 0;
        let mut rejected = 0;
        for edges in 0u16..512 {
            let mut source = String::new();
            for node in 0..3 {
                let mut terms = vec![(node + 1).to_string()];
                for callee in 0..3 {
                    if edges & (1 << (node * 3 + callee)) != 0 {
                        terms.push(format!("f{callee}(x)"));
                    }
                }
                source.push_str(&format!(
                    "fnc f{node}(int x):int{{return {};}} ",
                    terms.join("+")
                ));
            }
            source.push_str("pub fnc main():int{return f0(0)+f1(0)+f2(0);}");
            let program = parse_linked_native(&source, &[]).expect("closed scalar declarations");
            let expected = (0..3).try_fold(0i64, |sum, node| {
                value(edges, node, 0).map(|v| sum + v)
            });
            let actual = validate(&program);
            match expected {
                Some(want) => {
                    actual.expect("acyclic graph");
                    assert_eq!(compile(&program).unwrap().run(&[]), Ok(want), "edges={edges}");
                    accepted += 1;
                }
                None => {
                    assert_eq!(actual, Err("E_LINK_CALL_CYCLE".into()), "edges={edges}");
                    rejected += 1;
                }
            }
        }
        assert_eq!((accepted, rejected), (25, 487));
    }

    #[test]
    fn named_actuals_run_through_real_linked_native_code() {
        let prefix = "fnc f(int a,int b):int{return a*10+b;} ";
        for (call, expected) in [
            ("f(b:2,a:4)", 42),
            ("f(b=2,a=4)", 42),
            ("f(b:2,a=4)", 42),
            ("f(b=2,a:4)", 42),
            ("f(4,b=2)", 42),
            ("f(b=4,a=2)", 24),
            ("f(b=2,a=f(b:3,a=1)-9)", 42),
        ] {
            let source = format!("{prefix}pub fnc main():int{{return {call};}}");
            let program = parse_linked_native(&source, &[]).unwrap();
            validate(&program).unwrap();
            assert_eq!(compile(&program).unwrap().run(&[]), Ok(expected), "{call}");
            assert!(render_ir(&program).unwrap().contains("call "));
        }
    }

    #[test]
    fn named_actuals_reject_invalid_slots_before_codegen() {
        let prefix = "fnc f(int a,int b):int{return a*10+b;} ";
        for (call, diagnostic) in [
            ("f(a=4,a:2)", "E_LINK_NAMED_DUP"),
            ("f(4,a=2)", "E_LINK_NAMED_DUP"),
            ("f(z=4,b:2)", "E_LINK_NAMED_UNKNOWN"),
            ("f(a=4,2)", "E_LINK_NAMED_ORDER"),
            ("f(b=true,a=4)", "E_LINK_ARGUMENT_TYPE"),
            ("f(a:=4,b=2)", "E_LINK_PAIR_UNSUPPORTED"),
        ] {
            let source = format!("{prefix}pub fnc main():int{{return {call};}}");
            let outcome = parse_linked_native(&source, &[]).and_then(|p| validate(&p));
            assert_eq!(outcome.unwrap_err(), diagnostic, "{call}");
        }
    }

    #[test]
    fn independent_native_helper_reuses_parameter_without_repeating_argument() {
        let funcs = two_unit(
            "pub fnc main(): int { return twice(21); }",
            "pub fnc twice(int x): int { return x + x; }",
        );
        validate(&funcs).expect("nonlinear parameter use now legal");
        assert_eq!(compile(&funcs).unwrap().run(&[]), Ok(42));
        let ir = render_ir(&funcs).unwrap();
        assert!(ir.contains("call "), "expected real CLIF call instruction");
    }

    #[test]
    fn text_handles_have_content_equality_on_each_native_invocation() {
        let entry = r#"
            pub fnc main(): int {
                val String value = twice("a\uD83D\uDE00", "\uD83D\uDE00");
                if value != "att" do return 1; fi
                return 42;
            }
        "#;
        let module = r#"
            pub fnc twice(String text, String needle): String {
                return text.replace_literal(needle, "t" + "t");
            }
        "#;
        let graph = parse_linked_native(
            entry,
            &[LinkedUnit {
                kind: LinkedImportKind::Function,
                exported_name: "twice".into(),
                local_name: "twice".into(),
                expected_namespace: None,
                compiler_owned: false,
                imports: Vec::new(),
                source_identity: None,
                scope: None,
                importer_scope: None,
                package: None,
                importer_package: None,
                source: module.into(),
            }],
        )
        .unwrap();
        let native = compile(&graph).unwrap();
        assert_eq!(native.run(&[]), Ok(42));
        assert_eq!(native.run(&[]), Ok(42));
    }

    #[test]
    fn reject_recursive_call_graph_even_if_dormant() {
        let funcs = two_unit(
            "pub fnc main(): int { return 42; }",
            "pub fnc twice(int x): int { return twice(x); }",
        );
        assert_eq!(validate(&funcs), Err("E_LINK_CALL_CYCLE".into()));
    }
}
