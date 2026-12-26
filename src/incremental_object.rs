//! Opt-in, process-local whole-source AOT reuse for a trusted host.
//! No disk authority, package acquisition, JIT, or implicit CLI cache.
use crate::{backend, frontend};
use frontend::Program;

const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_SOURCE: usize = 65536;
const MAX_SEMANTIC_OBJECT: usize = 2 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct Build {
    pub bytes: Vec<u8>,
    pub reused: bool,
    pub retained: bool,
}

enum Key {
    Exact(String),
    Semantic(Program),
}

struct Generation {
    key: Key,
    bytes: Vec<u8>,
    accounted: usize,
}

pub struct ObjectSession {
    prior: Option<Generation>,
    budget: usize,
    semantic: bool,
}

impl Default for ObjectSession {
    fn default() -> Self {
        Self {
            prior: None,
            budget: MAX_BYTES,
            semantic: false,
        }
    }
}

impl ObjectSession {
    pub fn with_byte_budget(budget: usize) -> Result<Self, String> {
        if budget > MAX_BYTES {
            return Err("E_INCREMENTAL_BUDGET: maximum 4 MiB".into());
        }
        Ok(Self {
            budget,
            ..Self::default()
        })
    }

    pub(crate) fn semantic() -> Self {
        Self {
            semantic: true,
            ..Self::default()
        }
    }

    pub(crate) fn semantic_with_byte_budget(budget: usize) -> Result<Self, String> {
        Ok(Self {
            semantic: true,
            ..Self::with_byte_budget(budget)?
        })
    }

    /// Accounted source length plus object bytes, not resident heap size.
    /// The semantic AST is separately constrained by the frontend's limits.
    pub fn retained_bytes(&self) -> usize {
        self.prior.as_ref().map_or(0, |g| g.accounted)
    }

    pub fn build(&mut self, source: &str, cold: bool) -> Result<Build, String> {
        if source.len() > MAX_SOURCE {
            return Err("E_CACHE_SOURCE: source budget".into());
        }
        // Match the existing standalone trusted-host cache profile.
        if source
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|s| {
                matches!(
                    s,
                    "import"
                        | "include"
                        | "package"
                        | "namespace"
                        | "extern"
                        | "external"
                        | "jvm"
                        | "dotnet"
                        | "use"
                )
            })
        {
            return Err("E_CACHE_SOURCE: standalone profile only".into());
        }
        let current = frontend::parse(source)?;
        if self.semantic && !current.trace_steps.is_empty() {
            return Err("E_CACHE_SOURCE: trace-free scalar profile only".into());
        }
        if !cold && let Some(prior) = &self.prior {
            let same = match &prior.key {
                Key::Exact(old) => old == source,
                Key::Semantic(old) => old == &current,
            };
            let accounted = source.len().saturating_add(prior.bytes.len());
            if same && accounted <= self.budget {
                let bytes = prior.bytes.clone();
                // Current source has been parsed even on a hit. Keep the
                // prior generation intact; its own accounting remains valid.
                return Ok(Build {
                    bytes,
                    reused: true,
                    retained: true,
                });
            }
        }
        // Compiler owns object generation; no caller-provided bytes.
        // Failure returns before any prior generation is replaced.
        let bytes = backend::emit_object(&current)?;
        let accounted = source.len().saturating_add(bytes.len());
        let retained =
            accounted <= self.budget && (!self.semantic || bytes.len() <= MAX_SEMANTIC_OBJECT);
        self.prior = if retained {
            Some(Generation {
                key: if self.semantic {
                    Key::Semantic(current)
                } else {
                    Key::Exact(source.to_owned())
                },
                bytes: bytes.clone(),
                accounted,
            })
        } else {
            None
        };
        Ok(Build {
            bytes,
            reused: false,
            retained,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    include!("shared_scalar_call_order_cases.rs");
    use crate::incremental_native::SemanticObjectSession;
    use std::{
        fs,
        os::unix::fs::DirBuilderExt,
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
    };

    const A: &str = "pub fnc main(): int { return 40+2; }";
    const B: &str = "pub fnc main(): int { return 40+3; }";
    const FORMAT: &str = "/* ordinary comment */\npub fnc main() : int { return 40 + 2; }";
    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn execute(bytes: &[u8], expected: i64) {
        let p = std::env::temp_dir().join(format!(
            "atto-clif-object-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&p).unwrap();
        let dir = Scratch(p);
        let object = dir.0.join("guest.o");
        let host = dir.0.join("host.c");
        let bin = dir.0.join("guest");
        fs::write(&object, bytes).unwrap();
        fs::write(&host, format!("#include <stdint.h>\nextern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);\nint main(void) {{ int64_t out=-1; int32_t s=oreslang_scalar_entry(0,0,0,0,&out); return s==0 && out=={expected} ? 0 : 1; }}\n")).unwrap();
        assert!(
            Command::new("cc")
                .arg(&host)
                .arg(&object)
                .arg("-o")
                .arg(&bin)
                .status()
                .unwrap()
                .success()
        );
        assert!(Command::new(&bin).status().unwrap().success());
    }

    #[test]
    fn exact_session_native_cold_warm_and_failure_atomicity() {
        let mut s = ObjectSession::default();
        for (source, expected) in [(A, 42), (B, 43)] {
            let cold = s.build(source, true).unwrap();
            assert!(!cold.reused && cold.retained);
            let warm = s.build(source, false).unwrap();
            assert!(warm.reused);
            assert_eq!(cold.bytes, warm.bytes);
            execute(&cold.bytes, expected);
            execute(&warm.bytes, expected);
            let bad = "pub fnc main(): int { return missing; }";
            assert!(s.build(bad, false).is_err());
            assert!(s.build(source, false).unwrap().reused);
        }
        assert!(!s.build(FORMAT, false).unwrap().reused);
    }

    #[test]
    fn byte_budget_does_not_change_native_result() {
        let expected = backend::emit_object(&frontend::parse(A).unwrap()).unwrap();
        let cost = A.len() + expected.len();
        for budget in [0, cost - 1, cost] {
            let mut s = ObjectSession::with_byte_budget(budget).unwrap();
            let first = s.build(A, false).unwrap();
            assert_eq!(first.bytes, expected);
            assert_eq!(first.retained, budget == cost);
            assert_eq!(s.build(A, false).unwrap().reused, budget == cost);
            assert!(s.retained_bytes() <= budget);
        }
        assert!(ObjectSession::with_byte_budget(MAX_BYTES + 1).is_err());
    }

    #[test]
    fn semantic_session_native_equivalence_and_negative_controls() {
        let mut s = SemanticObjectSession::default();
        let a = s.build(A, false).unwrap();
        let warm = s.build(FORMAT, false).unwrap();
        assert!(warm.reused);
        assert_eq!(a.bytes, warm.bytes);
        assert_eq!(warm.bytes, s.build(FORMAT, true).unwrap().bytes);
        execute(&warm.bytes, 42);
        assert!(
            s.build("import x; pub fnc main(): int { return 42; }", false)
                .is_err()
        );
        assert!(
            s.build("pub fnc main(): int { return missing; }", false)
                .is_err()
        );
        assert!(s.build(&" ".repeat(MAX_SOURCE + 1), false).is_err());
        assert!(s.build(A, false).unwrap().reused);
        let changed = s.build(B, false).unwrap();
        assert!(!changed.reused);
        execute(&changed.bytes, 43);
        assert_eq!(changed.bytes, s.build(B, true).unwrap().bytes);
    }

    #[test]
    fn actual_object_history_matches_clean_compiler() {
        // Same 512 three-step history shape as LLVM's IR-session census,
        // plus semantic formatting equivalence. The oracle is an independent
        // one-entry source-index model, not the cached Program comparison.
        const BAD: &str = "pub fnc main(): int { return missing; }";
        let sources = [A, B, FORMAT, BAD];
        let fresh: Vec<_> = sources
            .iter()
            .map(|src| frontend::parse(src).and_then(|p| backend::emit_object(&p)))
            .collect();
        assert!(fresh[0].is_ok() && fresh[1].is_ok() && fresh[2].is_ok() && fresh[3].is_err());
        assert_eq!(fresh[0], fresh[2]);
        for (index, expected) in [(0, 42), (1, 43), (2, 42)] {
            execute(fresh[index].as_ref().unwrap(), expected);
        }
        for semantic in [false, true] {
            let classes = if semantic { [0, 1, 0, 3] } else { [0, 1, 2, 3] };
            let (mut steps, mut hits, mut rejected) = (0, 0, 0);
            for mut sequence in 0..512 {
                let mut session = if semantic {
                    ObjectSession::semantic()
                } else {
                    ObjectSession::default()
                };
                let mut prior = None;
                for _ in 0..3 {
                    let request = sequence % 8;
                    sequence /= 8;
                    let index = request / 2;
                    let cold = request % 2 == 1;
                    let before = session.retained_bytes();
                    let result = session.build(sources[index], cold);
                    match &fresh[index] {
                        Ok(expected) => {
                            let build = result.unwrap();
                            assert_eq!(&build.bytes, expected);
                            assert_eq!(build.reused, !cold && prior == Some(classes[index]));
                            assert!(build.retained);
                            assert!(session.retained_bytes() <= MAX_BYTES);
                            hits += usize::from(build.reused);
                            prior = Some(classes[index]);
                        }
                        Err(expected) => {
                            assert_eq!(&result.unwrap_err(), expected);
                            assert_eq!(session.retained_bytes(), before);
                            rejected += 1;
                        }
                    }
                    steps += 1;
                }
            }
            assert_eq!((steps, rejected), (1536, 384));
            assert!(hits > 0);
            println!(
                "CLIF_OBJECT_HISTORY_PASS semantic={semantic} histories=512 steps={steps} hits={hits} rejected={rejected}"
            );
        }
    }

    #[test]
    fn semantic_budget_enforces_current_source_and_cold_equivalence() {
        let expected = backend::emit_object(&frontend::parse(A).unwrap()).unwrap();
        assert_eq!(
            expected,
            backend::emit_object(&frontend::parse(FORMAT).unwrap()).unwrap()
        );
        let cost = A.len() + expected.len();
        let formatted_cost = FORMAT.len() + expected.len();
        assert!(formatted_cost > cost);
        for budget in [0, cost - 1, cost, formatted_cost] {
            let mut s = SemanticObjectSession::with_byte_budget(budget).unwrap();
            let first = s.build(A, false).unwrap();
            assert_eq!(first.bytes, expected);
            assert_eq!(first.retained, budget >= cost);
            let before = s.retained_bytes();
            assert!(
                s.build("pub fnc main(): int { return missing; }", false)
                    .is_err()
            );
            assert_eq!(s.retained_bytes(), before);
            let formatted = s.build(FORMAT, false).unwrap();
            assert_eq!(formatted.bytes, expected);
            assert_eq!(formatted.reused, budget >= formatted_cost);
            assert_eq!(formatted.retained, budget >= formatted_cost);
            let cold = s.build(FORMAT, true).unwrap();
            assert!(!cold.reused);
            assert_eq!(cold.bytes, expected);
            assert!(s.retained_bytes() <= budget);
        }
        assert!(SemanticObjectSession::with_byte_budget(MAX_BYTES + 1).is_err());
        execute(&expected, 42);
        println!("CLIF_SEMANTIC_BUDGET_PASS lanes=4");
    }
}
