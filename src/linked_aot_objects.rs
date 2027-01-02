//! Trusted host experimental linked scalar AOT partitions. The existing
//! checker and CLIF verifier remain mandatory. Object bytes are never JIT
//! loaded here. A caller must link the complete returned generation.
use super::*;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_module::{Linkage, default_libcall_names};
use cranelift_object::{ObjectBuilder, ObjectModule};
use std::collections::BTreeMap;

const MAX_RETAINED: usize = 8 * 1024 * 1024;
const MAX_OBJECT: usize = 1024 * 1024;
pub(crate) type Abi = (String, Vec<String>, Vec<ScalarType>, ScalarType);

struct Generation {
    objects: BTreeMap<String, (ScalarFn, Vec<Abi>, Vec<u8>)>,
}
#[derive(Default)]
pub struct LinkedObjectSession {
    prior: Option<Generation>,
}
pub struct ObjectBuild {
    pub objects: Vec<Vec<u8>>,
    pub compiled: usize,
    pub reused: usize,
    pub retained: bool,
}

fn symbol(name: &str) -> String {
    if name == "main" {
        return "atto_link_entry".into();
    }
    use std::fmt::Write;
    let mut out = String::from("atto_link_decl_");
    for b in name.bytes() {
        let _ = write!(out, "{b:02x}");
    }
    out
}
pub(crate) fn emit(
    program: &[ScalarFn],
    function: &ScalarFn,
    dependencies: &[Abi],
) -> Result<Vec<u8>, String> {
    let mut flags = settings::builder();
    flags.set("is_pic", "true").map_err(|e| e.to_string())?;
    let isa = cranelift_native::builder()
        .map_err(|e| e.to_string())?
        .finish(settings::Flags::new(flags))
        .map_err(|e| e.to_string())?;
    let builder = ObjectBuilder::new(isa, "atto_link_partition", default_libcall_names())
        .map_err(|e| e.to_string())?;
    let mut module = ObjectModule::new(builder);
    let mut ids = HashMap::new();
    let mut signatures = HashMap::new();
    // Canonical declaration order fixes per-module FuncIds and import refs.
    // Other definitions are imports, not copied or inlined into this object.
    let selected: Vec<_> = program
        .iter()
        .filter(|target| {
            target.name == function.name || dependencies.iter().any(|abi| abi.0 == target.name)
        })
        .collect();
    for target in &selected {
        let sig = signature(
            &module,
            if target.name == "main" {
                None
            } else {
                Some(target.params.len() + usize::from(target.name == NAMED_STAGE))
            },
        );
        let linkage = if target.name == function.name {
            Linkage::Export
        } else {
            Linkage::Import
        };
        let id = module
            .declare_function(&symbol(&target.name), linkage, &sig)
            .map_err(|e| format!("E_LINK_AOT_DECLARE {e}"))?;
        ids.insert(target.name.clone(), id);
        signatures.insert(target.name.clone(), sig);
    }
    let mut ctx = prepare_function(&mut module, program, function, &ids, &signatures, None)?;
    module
        .define_function(ids[&function.name], &mut ctx)
        .map_err(|e| format!("E_LINK_AOT_DEFINE {e}"))?;
    let bytes = module.finish().emit().map_err(|e| e.to_string())?;
    if bytes.is_empty() || bytes.len() > MAX_OBJECT {
        return Err("E_LINK_AOT_OBJECT_BUDGET".into());
    }
    Ok(bytes)
}
pub(crate) fn plan(source: &str) -> Result<(Vec<ScalarFn>, Vec<Vec<Abi>>), String> {
    let mut program = crate::functional_pipelines::parse_linked_native(source, &[])?;
    if program.iter().any(|f| f.name.len() > 128) {
        return Err("E_LINK_AOT_NAME_BUDGET".into());
    }
    program.sort_by(|a, b| a.name.cmp(&b.name));
    let edges = validate_direct_calls(&program)?;
    let bindings = program
        .iter()
        .zip(&edges)
        .map(|(f, edges)| {
            program
                .iter()
                .filter(|target| target.name == f.name || edges.contains(&target.name))
                .map(|target| {
                    (
                        target.name.clone(),
                        target.params.clone(),
                        target.param_types.clone(),
                        target.return_type,
                    )
                })
                .collect()
        })
        .collect();
    Ok((program, bindings))
}
impl LinkedObjectSession {
    // Closed local declarations only. No external import authority or disk
    // cache. Assume immutable host ISA/toolchain for this session's lifetime.
    pub fn build(&mut self, source: &str, cold: bool) -> Result<ObjectBuild, String> {
        self.build_checked(source, cold, |_| Ok(()))
    }
    /// Trusted host validation of the complete native generation before
    /// publication or eviction. The callback must link all objects if link
    /// qualification is required; no executable persistence or guest authority.
    /// The exclusive mutable borrow prevents safe Rust reentry on this session.
    pub fn build_checked(
        &mut self,
        source: &str,
        cold: bool,
        validate: impl FnOnce(&ObjectBuild) -> Result<(), String>,
    ) -> Result<ObjectBuild, String> {
        let (program, bindings) = plan(source)?;
        let prior = self.prior.as_ref().filter(|_| !cold);
        let mut objects = Vec::new();
        let mut next = BTreeMap::new();
        let (mut compiled, mut reused, mut total) = (0, 0, 0usize);
        let mut retained = true;
        for (f, abi) in program.iter().zip(bindings) {
            let bytes = if let Some((_, _, bytes)) = prior
                .and_then(|p| p.objects.get(&f.name))
                .filter(|(old, old_abi, _)| old == f && old_abi == &abi)
            {
                reused += 1;
                bytes.clone()
            } else {
                compiled += 1;
                emit(&program, f, &abi)?
            };
            total = total.saturating_add(bytes.len());
            if total > MAX_RETAINED {
                retained = false;
                next.clear();
            }
            if retained {
                next.insert(f.name.clone(), (f.clone(), abi, bytes.clone()));
            }
            objects.push(bytes);
        }
        let candidate = ObjectBuild {
            objects,
            compiled,
            reused,
            retained,
        };
        validate(&candidate)?;
        // A rejected candidate must not publish or evict the old generation.
        self.prior = if retained {
            Some(Generation { objects: next })
        } else {
            None
        };
        Ok(candidate)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    const DECLS: [&str; 3] = [
        "fnc f(int x): int { return x + 39; }",
        "fnc g(): int { return f(1) + 1; }",
        "pub fnc main(): int { return g() + 1; }",
    ];
    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn run(build: &ObjectBuild, expected: i64, status: i32) {
        use std::os::unix::fs::DirBuilderExt;
        let path = std::env::temp_dir().join(format!(
            "atto-clif-linked-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        let scratch = Scratch(path);
        let host = scratch.0.join("host.c");
        let bin = scratch.0.join("guest");
        fs::write(&host,format!("#include <stdint.h>\nextern int32_t atto_link_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void) {{ int64_t out=-99; int32_t s=atto_link_entry(0,0,0,0,&out); return s=={status} && out=={expected} ? 0 : 1; }}\n")).unwrap();
        let mut cc = Command::new("cc");
        cc.arg(&host);
        for (i, bytes) in build.objects.iter().enumerate() {
            let p = scratch.0.join(format!("{i}.o"));
            fs::write(&p, bytes).unwrap();
            cc.arg(p);
        }
        assert!(cc.arg("-o").arg(&bin).status().unwrap().success());
        assert!(Command::new(bin).status().unwrap().success());
    }
    // Same positive source bytes as the executed Rust/JS AttoIndex pair.
    // No inlining or JIT substitution: require two independently emitted
    // object partitions and execute the complete linked generation.
    // The combined tree must project the same source admitted by the
    // native object producer, not a separate mock or source variant.
    #[test]
    fn braced_return_linked_aot_v1() {
        for (body, arg, expected, status) in [
            ("if a > 0 { return 42; } return 0;", 1, 42, 0),
            ("if a < 0 { return 0; } else { return 42; }", 1, 42, 0),
            ("if a > 0 { if a eq 1 { return 42; } } return 0;", 1, 42, 0),
            (
                "if a > 0 then if a eq 1 { return 42; } fi return 0;",
                1,
                42,
                0,
            ),
            (
                "if a < 0 then if a eq 1 { return 1; } else return 42; fi return 0;",
                1,
                42,
                0,
            ),
            (
                "if a > 0 { return Integer.div_trunc(1, a); } return 42;",
                0,
                42,
                0,
            ),
            (
                "if a > 0 { return 9223372036854775807 + a; } return 42;",
                1,
                -99,
                1,
            ),
        ] {
            let source = format!(
                "fnc choose(int a): int {{ {body} }} pub fnc main(): int {{ return choose({arg}); }}"
            );
            let mut session = LinkedObjectSession::default();
            let cold = session
                .build(&source, true)
                .unwrap_or_else(|e| panic!("{body}: {e}"));
            assert_eq!((cold.compiled, cold.reused, cold.objects.len()), (2, 0, 2));
            run(&cold, expected, status);
            let warm = session.build(&source, false).unwrap();
            assert_eq!((warm.compiled, warm.reused), (0, 2));
            assert_eq!(warm.objects, cold.objects);
            run(&warm, expected, status);
        }
        println!("BRACED_LINKED_AOT_PASS fixtures=7 native_executions=14");
    }
    #[test]
    fn gradual_combined_cfg_and_linked_aot() {
        for (name, expr, args, opcode, status, expected) in [
            ("add", "a + b", "40, 2", "CheckedAdd", 0, 42),
            ("subtract", "a - b", "44, 2", "CheckedSubtract", 0, 42),
            ("multiply", "a * b", "6, 7", "CheckedMultiply", 0, 42),
            (
                "intermediate",
                "(a + b) - b",
                "9223372036854775807, 1",
                "CheckedAdd",
                1,
                -99,
            ),
        ] {
            let source = format!(
                "fnc calculate(int a, int b): int {{ return {expr}; }}\npub fnc main(): int {{ return calculate({args}); }}\n"
            );
            let unit = format!("src/{name}.atto");
            let hash = orescranelift::sha256::hex_digest(source.as_bytes());
            let cfg = crate::index_scalar_cfg::emit(&source, &unit).unwrap();
            assert!(cfg.contains(&format!(r#""source_sha256":"{hash}""#)));
            assert!(cfg.contains(&format!(r#""op":"{opcode}","left":0,"right":1"#)));
            if status == 1 {
                assert!(cfg.contains(r#""op":"CheckedSubtract","left":2,"right":1"#));
            }
            assert_eq!(cfg, crate::index_scalar_cfg::emit(&source, &unit).unwrap());
            let mut session = LinkedObjectSession::default();
            let cold = session.build(&source, true).unwrap();
            assert_eq!((cold.compiled, cold.reused, cold.objects.len()), (2, 0, 2));
            assert!(cold.objects.iter().all(|o| o.starts_with(b"\x7fELF")));
            run(&cold, expected, status);
            let warm = session.build(&source, false).unwrap();
            assert_eq!((warm.compiled, warm.reused), (0, 2));
            assert_eq!(cold.objects, warm.objects);
            run(&warm, expected, status);
            println!(
                "GRADUAL_COMBINED_CFG_AOT fixture={name} source_sha256={hash} status={status} output={expected}"
            );
        }
        println!("GRADUAL_COMBINED_CFG_AOT_PASS fixtures=4 native_executions=8");
    }

    #[test]
    fn gradual_same_source_linked_aot_arithmetic() {
        let mut session = LinkedObjectSession::default();
        for (name, expr, args, status, expected) in [
            ("add", "a + b", "40, 2", 0, 42),
            ("subtract", "a - b", "44, 2", 0, 42),
            ("multiply", "a * b", "6, 7", 0, 42),
            (
                "intermediate",
                "(a + b) - b",
                "9223372036854775807, 1",
                1,
                -99,
            ),
        ] {
            let source = format!(
                "fnc calculate(int a, int b): int {{ return {expr}; }}\npub fnc main(): int {{ return calculate({args}); }}\n"
            );
            let cold = session
                .build(&source, true)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!((cold.compiled, cold.reused, cold.objects.len()), (2, 0, 2));
            assert!(cold.objects.iter().all(|o| o.starts_with(b"\x7fELF")));
            run(&cold, expected, status);
            let warm = session.build(&source, false).unwrap();
            assert_eq!((warm.compiled, warm.reused), (0, 2));
            assert_eq!(cold.objects, warm.objects);
            run(&warm, expected, status);
            println!(
                "GRADUAL_CLIF_LINKED_AOT fixture={name} source_sha256={} status={status} output={expected}",
                orescranelift::sha256::hex_digest(source.as_bytes())
            );
        }
        println!("GRADUAL_CLIF_LINKED_AOT_PASS fixtures=4 native_executions=8");
    }
    #[test]
    fn checked_in_memory_link_publication() {
        let source = DECLS.join(" ");
        let edit = source.replace("x + 39", "x + 40");
        let mut session = LinkedObjectSession::default();
        let initial = session
            .build_checked(&source, false, |candidate| {
                run(candidate, 42, 0);
                Ok(())
            })
            .unwrap();
        let mut link_attempted = false;
        let failure = session.build_checked(&edit, false, |candidate| {
            assert_eq!((candidate.compiled, candidate.reused), (1, 2));
            use std::os::unix::fs::DirBuilderExt;
            let path = std::env::temp_dir().join(format!(
                "atto-clif-link-failure-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
            let scratch = Scratch(path);
            let host = scratch.0.join("host.c");
            fs::write(
                &host,
                "extern int atto_link_entry(void);\nint main(void){return atto_link_entry();}\n",
            )
            .unwrap();
            let mut cc = Command::new("cc");
            cc.arg(&host);
            // Sorted functions f,g,main; deliberately omit the main object.
            for (i, bytes) in candidate.objects.iter().take(2).enumerate() {
                let p = scratch.0.join(format!("{i}.o"));
                fs::write(&p, bytes).unwrap();
                cc.arg(p);
            }
            let output = cc.arg("-o").arg(scratch.0.join("guest")).output().unwrap();
            assert!(!output.status.success());
            assert!(String::from_utf8_lossy(&output.stderr).contains("atto_link_entry"));
            link_attempted = true;
            Err("expected native link failure".into())
        });
        assert!(link_attempted && failure.is_err());
        let recovered = session.build(&source, false).unwrap();
        assert_eq!((recovered.compiled, recovered.reused), (0, 3));
        assert_eq!(recovered.objects, initial.objects);
        let committed = session
            .build_checked(&edit, false, |candidate| {
                run(candidate, 43, 0);
                Ok(())
            })
            .unwrap();
        assert_eq!((committed.compiled, committed.reused), (1, 2));
        let mut hit_checked = false;
        let hit = session
            .build_checked(&edit, false, |candidate| {
                hit_checked = true;
                assert_eq!((candidate.compiled, candidate.reused), (0, 3));
                run(candidate, 43, 0);
                Ok(())
            })
            .unwrap();
        assert!(hit_checked);
        assert_eq!(hit.objects, committed.objects);
        let cold = session.build(&edit, true).unwrap();
        assert_eq!(cold.objects, committed.objects);
        println!("CLIF_CHECKED_MEMORY|failed_link=preserved|hit_validated=pass|guest=42/43");
    }
    #[test]
    fn bounded_dsp_native_and_matrix() {
        let fixture = include_str!("../tests/vrtl-bounded-dsp/dsp-canonical.atto");
        let mut session = LinkedObjectSession::default();
        let mut guests = vec![format!(
            "{fixture}\npub fnc main(): int {{ return vrtl_dsp_fixture(); }}"
        )];
        let mut cases = 0;
        for count in [1_i64, 2, 3, 7, 256, 1023, 32768, 65535, 65536] {
            let mut body = String::new();
            for (i, sum) in [
                -32768 * count,
                -32768 * count + 1,
                -count,
                -1,
                0,
                1,
                count,
                32767 * count - 1,
                32767 * count,
            ]
            .into_iter()
            .enumerate()
            {
                let expected = sum / count;
                body.push_str(&format!(
                    "if vrtl_dsp_average({sum}, {count}) neq {expected} then return {}; fi\n",
                    i + 1
                ));
                cases += 1;
            }
            guests.push(format!(
                "{fixture}\npub fnc main(): int {{ {body} return 42; }}"
            ));
        }
        for source in &guests {
            let cold = session
                .build(source, true)
                .unwrap_or_else(|e| panic!("canonical DSP: {e}"));
            assert_eq!((cold.compiled, cold.reused, cold.objects.len()), (7, 0, 7));
            assert!(cold.objects.iter().all(|o| o.starts_with(b"\x7fELF")));
            run(&cold, 42, 0);
            let warm = session.build(source, false).unwrap();
            assert_eq!(warm.compiled, 0);
            assert_eq!(warm.objects, cold.objects);
            run(&warm, 42, 0);
        }
        assert_eq!(cases, 81);
        println!("BOUNDED_DSP_NATIVE_PASS fixture_checks=12 matrix_cases=81 native_executions=20");
    }

    #[test]
    fn bounded_dsp_admission_controls() {
        let mut session = LinkedObjectSession::default();
        let long = format!("pub fnc main(): int {{ return 0{}; }}", " + 1".repeat(260));
        let many_guards = format!(
            "pub fnc main(): int {{ {} return 42; }}",
            "if false then return 1; fi ".repeat(17)
        );
        let many_joins = format!(
            "pub fnc main(): int {{ let int x = 42; {} return x; }}",
            "if false then set x <- 0; fi ".repeat(17)
        );
        let inferred_bool = "pub fnc main(): int { const x = true; return 42; }";
        for (source, diagnostic) in [
            (long.as_str(), "E_PIPE_TOKEN_LIMIT"),
            (many_guards.as_str(), "E_LINK_GUARD_LIMIT"),
            (many_joins.as_str(), "E_LINK_SET_JOIN_LIMIT"),
            (inferred_bool, "E_LINK_PATTERN_ELEMENT_TYPE"),
        ] {
            let e = session
                .build(source, true)
                .err()
                .expect("unexpected admission");
            assert!(e.contains(diagnostic), "{e}");
        }
        println!("BOUNDED_DSP_LIMIT_PASS rejections=4");
    }

    #[test]
    fn conditional_int_set_native_and_rejections() {
        let mut session = LinkedObjectSession::default();
        for (source, expected, status) in [
            (
                "pub fnc main(): int { let int x = 40; if true then set x <- x + 2; fi return x; }",
                42,
                0,
            ),
            (
                "pub fnc main(): int { let int x = 42; if false then set x <- 0; fi return x; }",
                42,
                0,
            ),
            (
                "pub fnc main(): int { let int x = 40; if true then set x <- x + 2; else set x <- 9223372036854775807 + 1; fi return x; }",
                42,
                0,
            ),
            (
                "pub fnc main(): int { let int x = 40; if false then set x <- 9223372036854775807 + 1; else set x <- x + 2; fi return x; }",
                42,
                0,
            ),
            (
                "pub fnc main(): int { let int x = 40; if true then set x <- 9223372036854775807 + 1; fi return 42; }",
                -99,
                1,
            ),
            (
                "pub fnc main(): int { let int x = 40; if false then set x <- 42; else set x <- 9223372036854775807 + 1; fi return 42; }",
                -99,
                1,
            ),
            (
                "pub fnc main(): int { let int x = 40; if x eq 40 then set x <- x + 1; fi if x eq 41 then set x <- x + 1; fi return x; }",
                42,
                0,
            ),
            (
                "fnc f(int n): int { let int x = 40; if n eq 1 then set x <- x + 2; else set x <- x + 1; fi return x; } pub fnc main(): int { return f(1); }",
                42,
                0,
            ),
            (
                "pub fnc main(): int { let int x = 42; if (9223372036854775807 + 1) eq 0 then set x <- 0; fi return x; }",
                -99,
                1,
            ),
        ] {
            let cold = session
                .build(source, true)
                .unwrap_or_else(|e| panic!("{source}: {e}"));
            assert!(cold.objects.iter().all(|o| o.starts_with(b"\x7fELF")));
            run(&cold, expected, status);
            let warm = session.build(source, false).unwrap();
            assert_eq!(warm.compiled, 0);
            assert_eq!(warm.objects, cold.objects);
            run(&warm, expected, status);
        }
        for source in [
            "pub fnc main(): int { const int x = 1; if true then set x <- 42; fi return x; }",
            "pub fnc main(): int { if true then set x <- 42; fi return 42; }",
            "pub fnc main(): int { let int x = 1; if true then set x <- true; fi return x; }",
            "pub fnc main(): int { let int x = 1; if true then set x <- 42; else set x <- false; fi return x; }",
            "pub fnc main(): int { let int x = 1; if 1 then set x <- 42; fi return x; }",
            "pub fnc main(): int { let int x = 1; let int y = 2; if true then set x <- 42; else set y <- 42; fi return x; }",
            "pub fnc main(): int { let int x = 1; if true then set x <- 40; set x <- 42; fi return x; }",
            "pub fnc main(): int { let int x = 1; if true then set x <- 42; else return 42; fi return x; }",
            "pub fnc main(): int { let int x = 1; if true then set x <- 42; fi }",
        ] {
            assert!(
                session.build(source, true).is_err(),
                "unexpected admission: {source}"
            );
        }
        println!("CONDITIONAL_INT_SET_PASS native_executions=18 rejections=9");
    }

    #[test]
    fn linear_int_set_native_and_rejections() {
        let mut session = LinkedObjectSession::default();
        for (source, expected, status) in [
            (
                "pub fnc main(): int { let int x = 40; let int x = x + 2; ^ x; }",
                42,
                0,
            ),
            (
                "pub fnc main(): int { const int x = 1; let int x = x + 2; set x <- 42; return x; }",
                42,
                0,
            ),
            (
                "fnc f(int x): int { let int x = x + 2; ^ x; } pub fnc main(): int { ^ f(40); }",
                42,
                0,
            ),
            (
                "pub fnc main(): int { let int x = 9223372036854775807; let int x = x + 1; ^ 42; }",
                -99,
                1,
            ),
            (
                "pub fnc main(): int { let int x = 40; if true then ^ x + 2; fi ^ 0; }",
                42,
                0,
            ),
            (
                "pub fnc main(): int { let int x = 40; set x <- x + 2; return x; }",
                42,
                0,
            ),
            (
                "pub fnc main(): int { const int a = 19; int b = 2; let int x = a; set x <- x + b; set x <- x + x; return x; }",
                42,
                0,
            ),
            (
                "pub fnc main(): int { let int x = 40; if true then return x + 2; fi set x <- 9223372036854775807 + 1; return x; }",
                42,
                0,
            ),
            (
                "pub fnc main(): int { let int x = 40; if false then return x + 2; fi set x <- 9223372036854775807 + 1; return x; }",
                -99,
                1,
            ),
            (
                "pub fnc main(): int { let int x = 1; set x <- 9223372036854775807 + 1; return 42; }",
                -99,
                1,
            ),
            (
                "pub fnc main(): int { let int x = 40; set x <- x + 1; if x neq 41 then return 1; fi set x <- x + 1; return x; }",
                42,
                0,
            ),
        ] {
            let cold = session
                .build(source, true)
                .unwrap_or_else(|e| panic!("{source}: {e}"));
            assert!(cold.objects.iter().all(|o| o.starts_with(b"\x7fELF")));
            run(&cold, expected, status);
            let warm = session.build(source, false).unwrap();
            assert_eq!(warm.compiled, 0);
            assert_eq!(warm.objects, cold.objects);
            run(&warm, expected, status);
        }
        for (source, diagnostic) in [
            (
                "pub fnc main(): int { const int x = 1; set x <- 42; return x; }",
                "E_IMMUTABLE",
            ),
            (
                "pub fnc main(): int { int x = 1; set x <- 42; return x; }",
                "E_IMMUTABLE",
            ),
            (
                "pub fnc main(): int { val x = 1; set x <- 42; return x; }",
                "E_IMMUTABLE",
            ),
            (
                "fnc f(int x): int { set x <- 42; return x; } pub fnc main(): int { return f(1); }",
                "E_IMMUTABLE",
            ),
            (
                "pub fnc main(): int { set x <- 42; return 42; }",
                "E_UNBOUND",
            ),
            (
                "pub fnc main(): int { let int x = 1; set x <- true; return x; }",
                "E_LINK_PATTERN_ELEMENT_TYPE",
            ),
            (
                "pub fnc main(): int { let int x = true; return 42; }",
                "E_LINK_PATTERN_ELEMENT_TYPE",
            ),
            (
                "pub fnc main(): int { let int x = 1; x = 42; return x; }",
                "E_PIPE_PARSE",
            ),
            (
                "pub fnc main(): int { let int x = 1; if true then set x <- 42; return x; fi return x; }",
                "E_PIPE_PARSE",
            ),
            (
                "pub fnc main(): int { const int x = 1; const int x = 42; return x; }",
                "E_LINK_DUP_LOCAL",
            ),
        ] {
            let e = session
                .build(source, true)
                .err()
                .expect("unexpected admission");
            assert!(e.contains(diagnostic), "{source}: {e}");
        }
        println!("LINEAR_INT_SET_PASS native_executions=22 rejections=10");
    }

    #[test]
    fn ordered_int_bindings_compute_fixture() {
        let source = format!(
            "{}\npub fnc main(): int {{ return vrtl_compute_fixture(); }}\n",
            include_str!("../tests/vrtl-ordered-bindings/compute.atto")
        );
        let mut session = LinkedObjectSession::default();
        let cold = session.build(&source, true).expect("exact compute fixture");
        assert_eq!((cold.compiled, cold.reused, cold.objects.len()), (5, 0, 5));
        assert!(cold.objects.iter().all(|o| o.starts_with(b"\x7fELF")));
        run(&cold, 42, 0);
        let warm = session.build(&source, false).unwrap();
        assert_eq!((warm.compiled, warm.reused), (0, 5));
        assert_eq!(cold.objects, warm.objects);
        run(&warm, 42, 0);
        println!("ORDERED_INT_BINDINGS_COMPUTE_PASS checks=9 native_executions=2 objects=5");
    }

    #[test]
    fn ordered_int_bindings_checked_order_and_rejections() {
        let mut session = LinkedObjectSession::default();
        for (source, expected, status) in [
            (
                "pub fnc main(): int { if true then return 42; fi val x = 9223372036854775807 + 1; return x; }",
                42,
                0,
            ),
            (
                "pub fnc main(): int { if false then return 42; fi val x = 9223372036854775807 + 1; return x; }",
                -99,
                1,
            ),
            (
                "pub fnc main(): int { if false then return 1; fi val x = 20; if x neq 20 then return 2; fi val y = x + 1; return y + y; }",
                42,
                0,
            ),
            (
                "pub fnc main(): int { if false then return 1; fi val unused = 9223372036854775807 + 1; return 42; }",
                -99,
                1,
            ),
        ] {
            let build = session
                .build(source, true)
                .unwrap_or_else(|e| panic!("{source}: {e}"));
            run(&build, expected, status);
        }
        for source in [
            "pub fnc main(): int { val x = 1; if false then return 1; fi val x = 42; return x; }",
            "fnc f(int x): int { if false then return 1; fi val x = 42; return x; } pub fnc main(): int { return f(1); }",
            "pub fnc main(): int { if false then return 1; fi val x = x + 1; return x; }",
            "pub fnc main(): int { if false then return 1; fi val x = true; return 42; }",
            "pub fnc main(): int { if true then val x = 42; return x; fi return 1; }",
            "pub fnc main(): int { if false then return 1; fi val x = 1; set x <- 42; return x; }",
        ] {
            assert!(
                session.build(source, true).is_err(),
                "unexpected admission: {source}"
            );
        }
        // The linked function budget was intentionally expanded to 16 by #955.
        // Exercise the old five-local rejection as a real native positive.
        let formerly_rejected = "pub fnc main(): int { val a = 1; val b = 2; val c = 3; val d = 4; if false then return 1; fi val e = 42; return e; }";
        run(&session.build(formerly_rejected, true).unwrap(), 42, 0);
        // Pin the new boundary across a conditional return, not merely parsing.
        for count in [16usize, 17] {
            let mut source = String::from("pub fnc main(): int { ");
            for i in 0..count - 1 {
                source.push_str(&format!("val v{i} = 1; "));
            }
            source.push_str("if false then return 1; fi val last = 42; return last; }");
            if count == 16 {
                run(&session.build(&source, true).unwrap(), 42, 0);
            } else {
                let error = session
                    .build(&source, true)
                    .err()
                    .expect("17 locals must be rejected");
                assert!(error.contains("E_PIPE_LOCAL_LIMIT"), "{source}: {error}");
            }
        }
        println!("ORDERED_INT_BINDINGS_CHECKED_PASS native_executions=6 rejections=7");
    }

    #[test]
    fn canonical_vrtl_scalar_policy_native_cold_warm() {
        let fixtures = [
            (
                include_str!("../tests/fixtures/vrtl_admission.atto"),
                "vrtl_fixture",
                3,
            ),
            (
                include_str!("../tests/vrtl-policy/clock.atto"),
                "virtual_clock_fixture",
                5,
            ),
            (
                include_str!("../tests/vrtl-policy/restart.atto"),
                "restart_budget_fixture",
                3,
            ),
            (
                include_str!("../tests/vrtl-ordered-bindings/compute.atto"),
                "vrtl_compute_fixture",
                5,
            ),
            (
                include_str!("../tests/vrtl-bounded-dsp/dsp-canonical.atto"),
                "vrtl_dsp_fixture",
                7,
            ),
        ];
        for (fixture, entry, objects) in fixtures {
            let source = format!("{fixture}\npub fnc main(): int {{ return {entry}(); }}");
            let mut session = LinkedObjectSession::default();
            let cold = session
                .build(&source, true)
                .unwrap_or_else(|e| panic!("{entry}: {e}"));
            assert_eq!((cold.compiled, cold.reused), (objects, 0));
            assert!(cold.objects.iter().all(|o| o.starts_with(b"\x7fELF")));
            run(&cold, 42, 0);
            let warm = session.build(&source, false).unwrap();
            assert_eq!((warm.compiled, warm.reused), (0, objects));
            assert_eq!(cold.objects, warm.objects);
            run(&warm, 42, 0);
        }
        println!("VRTL_CANONICAL_NATIVE_PASS fixtures=5 native_executions=10");
    }

    #[test]
    fn historical_bare_assignment_dsp_is_not_canonical() {
        let source = format!(
            "{}\npub fnc main(): int {{ return vrtl_dsp_fixture(); }}",
            include_str!("../tests/vrtl-policy/dsp.atto")
        );
        assert!(LinkedObjectSession::default().build(&source, true).is_err());
    }

    #[test]
    fn linked_aot_objects_reorder_edit_and_cold() {
        let source = DECLS.join(" ");
        let mut s = LinkedObjectSession::default();
        let a = s.build(&source, false).unwrap();
        assert_eq!((a.compiled, a.reused, a.retained), (3, 0, true));
        run(&a, 42, 0);
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let input = order.map(|i| DECLS[i]).join(" ");
            let b = s.build(&input, false).unwrap();
            assert_eq!((b.compiled, b.reused), (0, 3));
            assert_eq!(a.objects, b.objects);
            run(&b, 42, 0);
        }
        let edited = source.replace("x + 39", "x + 40");
        let b = s.build(&edited, false).unwrap();
        assert_eq!((b.compiled, b.reused), (1, 2));
        run(&b, 43, 0);
        let invalid = edited.replace("f(1)", "missing(1)");
        assert!(s.build(&invalid, false).is_err());
        assert_eq!(s.build(&edited, false).unwrap().reused, 3);
        let cold = s.build(&edited, true).unwrap();
        assert_eq!((cold.compiled, cold.reused), (3, 0));
        assert_eq!(cold.objects, b.objects);
        println!("CLIF_LINKED_AOT|permutations=6|edit=1/2|guest=42/43");
    }
    #[test]
    fn linked_aot_checked_failure_preserves_output() {
        let mut s = LinkedObjectSession::default();
        let src = "fnc f(int x): int { return x + 1; } pub fnc main(): int { return f(9223372036854775807); }";
        let a = s.build(src, false).unwrap();
        run(&a, -99, 1);
        let b = s.build(src, false).unwrap();
        assert_eq!(b.reused, 2);
        run(&b, -99, 1);
        println!("CLIF_LINKED_AOT_FAILURE|status=1|output=unchanged");
    }

    #[test]
    fn selective_abi_insertion_removal_and_signature_changes() {
        let source = DECLS.join(" ");
        let mut session = LinkedObjectSession::default();
        session.build(&source, false).unwrap();
        let add = format!("fnc unused(int n): int {{ return n; }} {source}");
        let a = session.build(&add, false).unwrap();
        assert_eq!((a.compiled, a.reused), (1, 3));
        run(&a, 42, 0);
        let change = add.replace("unused(int n)", "unused(int n, int m)");
        let b = session.build(&change, false).unwrap();
        assert_eq!((b.compiled, b.reused), (1, 3));
        run(&b, 42, 0);
        let c = session.build(&source, false).unwrap();
        assert_eq!((c.compiled, c.reused), (0, 3));
        run(&c, 42, 0);
        let abi = source
            .replace("f(int x)", "f(int x, int y)")
            .replace("f(1)", "f(1, 2)");
        let d = session.build(&abi, false).unwrap();
        assert_eq!((d.compiled, d.reused), (2, 1));
        run(&d, 42, 0);
        assert_eq!(d.objects, session.build(&abi, true).unwrap().objects);
        println!("CLIF_SELECTIVE_ABI|add=1/3|change=1/3|remove=0/3|referenced=2/1");
    }
    #[test]
    fn ternary_native_incremental_and_lazy_branches() {
        let a = "fnc f(bool flag):int{return flag ? 39 : 40;} fnc g():int{return f(true)+2;} pub fnc main():int{return g()+1;}";
        let b = a.replace("39 : 40", "40 : 39");
        let mut session = LinkedObjectSession::default();
        let first = session.build(a, false).unwrap();
        assert_eq!((first.compiled, first.reused), (3, 0));
        run(&first, 42, 0);
        let warm = session.build(a, false).unwrap();
        assert_eq!((warm.compiled, warm.reused), (0, 3));
        assert_eq!(warm.objects, first.objects);
        let edit = session.build(&b, false).unwrap();
        assert_eq!((edit.compiled, edit.reused), (1, 2));
        run(&edit, 43, 0);
        assert_eq!(session.build(&b, true).unwrap().objects, edit.objects);
        for bad in [
            a.replace("f(true)", "f(1)"),
            a.replace("flag ? 39 : 40", "1 ? 39 : 40"),
            a.replace("flag ? 39 : 40", "flag ? 39 : false"),
            a.replace("flag ? 39 : 40", "flag ? 39"),
            a.replace("flag ? 39 : 40", "flag?"),
            a.replace("flag ? 39 : 40", "flag ? 39 : missing()"),
        ] {
            assert!(session.build(&bad, false).is_err(), "{bad}");
            let recovered = session.build(&b, false).unwrap();
            assert_eq!((recovered.compiled, recovered.reused), (0, 3));
            assert_eq!(recovered.objects, edit.objects);
            run(&recovered, 43, 0);
        }
        for (body, expected, status) in [
            ("true ? 42 : Integer.div_trunc(1, 0)", 42, 0),
            ("false ? 42 : Integer.div_trunc(1, 0)", -99, 2),
            ("true ? 42 : 9223372036854775807 + 1", 42, 0),
            ("false ? 42 : 9223372036854775807 + 1", -99, 1),
            ("false ? 1 : true ? 42 : 2", 42, 0),
            ("true ? false ? 1 : 42 : 2", 42, 0),
            ("1+2 eq 3 ? 40+2 : 1", 42, 0),
            ("(true ? 40 : 1) + 2", 42, 0),
            ("false ? Integer.div_trunc(1, 0) : 42", 42, 0),
            ("true ? Integer.div_trunc(1, 0) : 42", -99, 2),
            ("false ? 9223372036854775807 + 1 : 42", 42, 0),
            ("true ? 9223372036854775807 + 1 : 42", -99, 1),
        ] {
            let source = format!("pub fnc main():int{{return {body};}}");
            let result = session
                .build(&source, true)
                .unwrap_or_else(|e| panic!("{body}: {e}"));
            // Checked native failures preserve the caller output sentinel.
            println!("TERNARY_CASE {body} expected={expected} status={status}");
            run(&result, expected, status);
        }
        println!("CLIF_TERNARY_INCREMENTAL_PASS guests=42/43 lazy=12 negatives=6");
    }

    #[test]
    fn named_binding_changes_invalidate_unchanged_caller() {
        let source = "fnc f(int x, int y): int { return x - y; } pub fnc main(): int { return f(x = 44, y = 2); }";
        let mut session = LinkedObjectSession::default();
        let a = session.build(source, false).unwrap();
        run(&a, 42, 0);
        let changed = source.replace("f(int x, int y)", "f(int y, int x)");
        let b = session.build(&changed, false).unwrap();
        assert_eq!((b.compiled, b.reused), (2, 0));
        run(&b, 42, 0);
        assert_eq!(b.objects, session.build(&changed, true).unwrap().objects);
        let invalid = changed
            .replace("int x)", "int z)")
            .replace("return x - y", "return z - y");
        assert!(session.build(&invalid, false).is_err());
        assert_eq!(session.build(&changed, false).unwrap().reused, 2);
    }
}

#[cfg(test)]
mod vrtl_lifecycle_tests {
    use super::*;
    use std::os::unix::fs::DirBuilderExt;
    use std::{
        fs,
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
    };
    const SOURCE: &str = include_str!("../tests/vrtl-lifecycle/lifecycle.atto");
    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn run(name: &str, body: &str) {
        let source = format!("{SOURCE}\npub fnc main(): int {{\n{body}\n}}\n");
        let mut session = LinkedObjectSession::default();
        let build = session
            .build(&source, true)
            .unwrap_or_else(|e| panic!("{name}: exact lifecycle source rejected: {e}"));
        assert_eq!(build.compiled, 3);
        assert_eq!(build.reused, 0);
        let repeat = session
            .build(&source, true)
            .expect("repeat AOT compilation");
        assert_eq!(build.objects, repeat.objects);
        let path = std::env::temp_dir().join(format!(
            "atto-vrtl-clif-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        let scratch = Scratch(path);
        let host = scratch.0.join("host.c");
        let bin = scratch.0.join("guest");
        fs::write(&host, "#include <stdint.h>\n#include <stdio.h>\nextern int32_t atto_link_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void){int64_t out=-99;int32_t s=atto_link_entry(0,0,0,0,&out);if(s!=0||out!=42)return 1;puts(\"42\");return 0;}\n").unwrap();
        let mut cc = Command::new("cc");
        cc.arg(&host);
        for (i, bytes) in build.objects.iter().enumerate() {
            assert!(bytes.starts_with(b"\x7fELF"), "native object required");
            let obj = scratch.0.join(format!("{i}.o"));
            fs::write(&obj, bytes).unwrap();
            cc.arg(obj);
        }
        assert!(
            cc.arg("-o").arg(&bin).status().unwrap().success(),
            "{name}: link failed"
        );
        let out = Command::new("bash")
            .args(["-c", "ulimit -s 256; exec timeout 10s \"$1\"", "_"])
            .arg(&bin)
            .output()
            .expect("execute linked native guest");
        assert!(
            out.status.success(),
            "{name}: native exit {:?}, stderr {:?}",
            out.status,
            out.stderr
        );
        assert_eq!(out.stdout, b"42\n");
        assert!(out.stderr.is_empty());
        println!("VRTL_CRANELIFT_AOT name={name} result=42 objects=3 stack_kib=256");
    }
    #[test]
    fn exact_lifecycle_fixture() {
        run("fixture", "return lifecycle_fixture();");
    }
    #[test]
    fn exact_lifecycle_reference_matrix() {
        let table = [
            [0, 0, 0, 0, 0, 0],
            [0, 0, 0, 0, 0, 0],
            [0, 0, 2, 0, 3, 0],
            [0, 0, 0, 3, 3, 0],
            [0, 0, 0, 0, 0, 0],
            [0, 0, 0, 0, 0, 0],
        ];
        for (i, row) in table.iter().enumerate() {
            let state = i as i32 - 1;
            let mut body = String::new();
            for (j, expected) in row.iter().enumerate() {
                let event = j as i32 - 1;
                body.push_str(&format!(
                    "if lifecycle_transition({state}, {event}) neq {expected} then return {}; fi\n",
                    j + 1
                ));
            }
            body.push_str("return 42;");
            run(&format!("matrix-state-{state}"), &body);
        }
    }
    #[test]
    fn nested_else_fallthrough_and_rejection() {
        run(
            "nested-else",
            "if true then if false then return 1; fi else if true then return 2; fi fi return 42;",
        );
        for body in [
            "if true then if false then return 1; fi fi",
            "if !1 then return 1; fi return 42;",
            "if true then return 1; else return 2; fi return 42;",
        ] {
            let source = format!("pub fnc main(): int {{ {body} }}");
            assert!(
                LinkedObjectSession::default().build(&source, true).is_err(),
                "{body}"
            );
        }
    }
}
